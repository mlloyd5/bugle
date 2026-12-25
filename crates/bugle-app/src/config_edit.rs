//! The one writer of the config file: the Settings window, the *Audio
//! Levels* menu and the Agent API token go through [`set`].
//!
//! It changes only the keys it is given and leaves the rest of the file as
//! it is, comments included. A missing file starts as `config.example.toml`,
//! so every setting is there with its explanation. The result must load as a
//! [`Config`] before it replaces the file, so the app never writes one it
//! could not start with (and never touches one that has a mistake in it).

use anyhow::{anyhow, Context, Result};
use bugle_core::Config;
use std::io::Write;
use std::path::Path;
use toml_edit::{Document, Item, TableLike, Value};

/// What a missing config file starts as.
pub const EXAMPLE: &str = include_str!("../../../config.example.toml");

/// One key to change.
#[derive(Debug, Clone)]
pub struct Edit {
    /// The tables down to the key: `["recordings", "ducking"]`.
    pub path: Vec<String>,
    pub value: Value,
}

impl Edit {
    pub fn set(path: &[&str], value: impl Into<Value>) -> Self {
        Self { path: path.iter().map(|s| s.to_string()).collect(), value: value.into() }
    }
}

/// Who may read the file after a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// An existing file keeps its permissions; a new one is the owner's only.
    Keep,
    /// The owner only, whatever they were: the file now holds a secret.
    OwnerOnly,
}

/// Apply `edits` to the config file at `path`, creating it if missing, and
/// return the config it now holds.
pub fn set(path: &Path, edits: &[Edit], access: Access) -> Result<Config> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => EXAMPLE.to_string(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let (text, config) = edited(&text, edits).with_context(|| format!("changing {}", path.display()))?;
    write_atomically(path, text.as_bytes(), access).with_context(|| format!("writing {}", path.display()))?;
    Ok(config)
}

/// Create the file from the example if there is none.
pub fn ensure_exists(path: &Path) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    set(path, &[], Access::Keep).map(|_| ())
}

/// The TOML parser's error, a drawing of the line with a caret below it,
/// taken apart: `(line number, the line, what is wrong)`. A value that may be
/// a secret is left out of the line and of the reason.
fn mistake(cause: &str) -> Option<(String, String, String)> {
    if !cause.starts_with("TOML parse error") {
        return None;
    }
    let (mut number, mut line, mut why) = (String::new(), String::new(), Vec::new());
    for l in cause.lines().skip(1).map(str::trim).filter(|l| !l.is_empty()) {
        match l.split_once('|') {
            Some((n, text)) if n.trim().parse::<u32>().is_ok() => {
                // Without the comment that explains the key.
                line = text.split(" #").next().unwrap_or(text).trim().to_string();
                number = n.trim().to_string();
            }
            Some(("", _)) => {}
            _ => why.push(l),
        }
    }
    let mut why = why.join("\n");
    // `invalid type: string "<the value>", expected …`: the value may belong to
    // a key on another line, so what the line says does not matter here.
    if let Some((_, wanted)) = why.rsplit_once(", expected ").filter(|_| why.starts_with("invalid ")) {
        why = format!("expected {wanted}");
    }
    let lower = line.to_lowercase();
    if ["token", "key", "secret", "password", "auth", "cookie", "header"].iter().any(|s| lower.contains(s)) {
        if let Some((key, _)) = line.split_once('=') {
            line = format!("{} = …", key.trim());
        }
        if let Some((_, wanted)) = why.rsplit_once(", expected ") {
            why = format!("expected {wanted}");
        }
    }
    Some((number, line, why))
}

/// An error about the config in plain words, for a toast or an alert, where
/// the parser's drawing would need a fixed-width font.
pub fn explain(error: &anyhow::Error) -> String {
    match mistake(&error.root_cause().to_string()) {
        Some((number, line, why)) => format!("Line {number}: {line}\n{why}"),
        None => format!("{error:#}"),
    }
}

/// The same for the log, on one line and without quoting the file: the line
/// with the mistake may hold a key or a token, and logs get sent around.
pub fn for_log(error: &anyhow::Error) -> String {
    let part = |e: &dyn std::fmt::Display| {
        let text = e.to_string();
        mistake(&text).map_or(text, |(number, _, why)| format!("line {number}: {}", why.replace('\n', " ")))
    };
    error.chain().map(|e| part(&e)).collect::<Vec<_>>().join(": ")
}

/// `what` went wrong because of the config: the text to show and the one to log.
pub fn report(what: &str, error: &anyhow::Error) -> (String, String) {
    (format!("{what}\n{}", explain(error)), format!("{what} {}", for_log(error)))
}

/// `text` with `edits` applied, and the config that gives.
fn edited(text: &str, edits: &[Edit]) -> Result<(String, Config)> {
    let mut doc: Document = text.parse()?;
    for e in edits {
        let (key, tables) = e.path.split_last().ok_or_else(|| anyhow!("no key given"))?;
        apply(doc.as_table_mut(), tables, key, e.value.clone())?;
    }
    let out = doc.to_string();
    let config = toml::from_str(&out)?;
    Ok((out, config))
}

fn apply(table: &mut dyn TableLike, tables: &[String], key: &str, value: Value) -> Result<()> {
    if let Some((first, rest)) = tables.split_first() {
        let next = table
            .entry(first)
            .or_insert(toml_edit::table())
            .as_table_like_mut()
            .with_context(|| format!("`{first}` is not a table"))?;
        return apply(next, rest, key, value);
    }
    match table.get_mut(key).and_then(Item::as_value_mut) {
        // Keep what surrounds the old value: the comment after it, usually.
        Some(old) => {
            let decor = old.decor().clone();
            *old = value;
            *old.decor_mut() = decor;
        }
        None => {
            table.insert(key, Item::Value(value));
        }
    }
    Ok(())
}

/// Replace the file at `path` with `bytes` through a temp file in the same
/// directory, so a crash or a full disk leaves the old file whole. A
/// symlinked config is written where the link points (the link stays). The
/// temp file is created readable by the owner only, and so is a new config.
fn write_atomically(path: &Path, bytes: &[u8], access: Access) -> Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if access == Access::Keep {
        if let Ok(meta) = std::fs::metadata(&target) {
            std::fs::set_permissions(tmp.path(), meta.permissions())?;
        }
    }
    tmp.persist(&target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_missing_file_starts_as_the_example_and_is_private() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bugle").join("config.toml");
        let cfg = set(&path, &[Edit::set(&["sync", "folder"], "/x/Bugle")], Access::Keep).unwrap();
        assert_eq!(cfg.sync.folder.as_deref(), Some("/x/Bugle"));
        assert_eq!(mode(&path), 0o600);
        let text = std::fs::read_to_string(&path).unwrap();
        // Every line of the example is still there, in order.
        let mut lines = text.lines();
        for l in EXAMPLE.lines() {
            assert!(lines.any(|t| t == l), "lost {l:?}");
        }
        let other = tmp.path().join("fresh.toml");
        ensure_exists(&other).unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), EXAMPLE);
        std::fs::write(&other, "# mine\n").unwrap();
        ensure_exists(&other).unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "# mine\n", "an existing file is left alone");
    }

    #[test]
    fn the_example_changes_no_setting() {
        // It is written out whole on the first change made in the app, which
        // must not move the save folder, say, along with it.
        let values = |c: &Config| {
            let mut v = serde_json::to_value(c).unwrap();
            // Its providers are examples.
            v.as_object_mut().unwrap().remove("ai");
            v
        };
        assert_eq!(values(&toml::from_str(EXAMPLE).unwrap()), values(&Config::default()));
    }

    #[test]
    fn nested_tables_keep_the_rest() {
        let text = "# top\n[sync]\nenabled = true  # on\nfolder = \"/a\"\n\n[sync.s3]\nbucket = \"b\"  # mine\nendpoint = \"http://h\"\n";
        let edits = [Edit::set(&["sync", "folder"], ""), Edit::set(&["sync", "s3", "region"], "auto")];
        let (out, cfg) = edited(text, &edits).unwrap();
        assert_eq!(out, "# top\n[sync]\nenabled = true  # on\nfolder = \"\"\n\n[sync.s3]\nbucket = \"b\"  # mine\nendpoint = \"http://h\"\nregion = \"auto\"\n");
        assert_eq!(cfg.sync.s3.unwrap().region, "auto");
        // A table that is there only through the one below it.
        let (out, cfg) = edited("[sync.s3]\nbucket = \"b\"\nendpoint = \"http://h\"\n", &[Edit::set(&["sync", "enabled"], true)]).unwrap();
        assert!(cfg.sync.enabled && cfg.sync.s3.is_some(), "{out}");
        let e = edited("sync = 3\n", &[Edit::set(&["sync", "enabled"], true)]).unwrap_err();
        assert!(format!("{e:#}").contains("`sync` is not a table"), "{e:#}");
    }

    #[test]
    fn a_config_that_would_not_load_is_never_written() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        // The file's own mistake, and one the edit would add.
        for (text, edit) in [
            ("[screenshots]\nformat = \"jpg\"\n", Edit::set(&["general", "shutter_sound"], true)),
            ("[screenshots]\nformat = \"png\"\n", Edit::set(&["screenshots", "format"], "jpg")),
        ] {
            std::fs::write(&path, text).unwrap();
            let e = set(&path, &[edit], Access::Keep).unwrap_err();
            assert!(format!("{e:#}").contains("jpg"), "{e:#}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1, "no temp files left");
    }

    #[test]
    fn errors_read_well_in_any_font() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "[screenshots]\nformat = \"jpg\"   # png | jpeg\n").unwrap();
        let e = Config::load_from(&path).unwrap_err();
        assert_eq!(explain(&e), "Line 2: format = \"jpg\"\nunknown variant `jpg`, expected one of `png`, `jpeg`, `webp`, `tiff`");
        std::fs::write(&path, "[screenshots\n").unwrap();
        let text = explain(&Config::load_from(&path).unwrap_err());
        assert!(text.starts_with("Line 1: [screenshots\n") && !text.contains('^'), "{text}");
        assert_eq!(explain(&anyhow!("disk full").context("writing")), "writing: disk full");
    }

    #[test]
    fn errors_never_show_or_log_a_secret() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        for text in [
            "[api]\ntoken = \"hunter22\n",
            "[api]\ntoken = 7220022\n",
            "[ai.providers.x]\nkind = \"openai\"\napi_key = \"hunter22\" oops\n",
            "[ai.providers.x]\nkind = \"openai\"\nheaders = { Authorization = \"hunter22\" oops }\n",
        ] {
            std::fs::write(&path, text).unwrap();
            for e in [Config::load_from(&path).unwrap_err(), set(&path, &[], Access::Keep).unwrap_err()] {
                for said in [explain(&e), for_log(&e)] {
                    assert!(!said.contains("hunter22") && !said.contains("7220022"), "{said}");
                    assert!(said.to_lowercase().contains("line "), "{said}");
                }
            }
        }
        // Nor anything else from the file in the log, but where to look.
        std::fs::write(&path, "[screenshots]\nformat = \"jpg\"\n").unwrap();
        let log = for_log(&Config::load_from(&path).unwrap_err());
        assert!(log.ends_with("line 2: unknown variant `jpg`, expected one of `png`, `jpeg`, `webp`, `tiff`"), "{log}");
        assert!(log.contains("config.toml") && !log.contains('\n'), "{log}");
        assert_eq!(for_log(&anyhow!("disk full").context("writing")), "writing: disk full");
        // A value on a line that does not say what it is.
        for text in ["[api]\ntoken = [\n  \"hunter22\" oops\n]\n", "[api]\ntoken = [\n  \"hunter22\",\n]\n", "[api]\ncors = \"hunter22\"\n"] {
            std::fs::write(&path, text).unwrap();
            let (_, log) = report("Not read.", &Config::load_from(&path).unwrap_err());
            assert!(log.starts_with("Not read. ") && log.contains("line ") && !log.contains("hunter22"), "{log}");
        }
    }

    #[test]
    fn a_secret_makes_the_file_private() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "[api]\ncors = false\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        set(&path, &[Edit::set(&["api", "cors"], true)], Access::Keep).unwrap();
        assert_eq!(mode(&path), 0o644);
        let cfg = set(&path, &[Edit::set(&["api", "token"], "t")], Access::OwnerOnly).unwrap();
        assert_eq!((cfg.api.token.as_deref(), cfg.api.cors), (Some("t"), true));
        assert_eq!(mode(&path), 0o600);
    }
}
