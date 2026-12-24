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
    /// The new value; `None` removes the key.
    pub value: Option<Value>,
}

impl Edit {
    pub fn set(path: &[&str], value: impl Into<Value>) -> Self {
        Self { path: path.iter().map(|s| s.to_string()).collect(), value: Some(value.into()) }
    }

    pub fn remove(path: &[&str]) -> Self {
        Self { path: path.iter().map(|s| s.to_string()).collect(), value: None }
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

/// An error about the config in plain words, for a toast or an alert: the
/// TOML parser's, a drawing of the line with a caret below it, needs a
/// fixed-width font.
pub fn explain(error: &anyhow::Error) -> String {
    let cause = error.root_cause().to_string();
    if !cause.starts_with("TOML parse error") {
        return format!("{error:#}");
    }
    let mut out = Vec::new();
    for l in cause.lines().skip(1).map(str::trim).filter(|l| !l.is_empty()) {
        match l.split_once('|') {
            Some((n, text)) if n.trim().parse::<u32>().is_ok() => {
                // Without the comment that explains the key.
                let text = text.split(" #").next().unwrap_or(text).trim();
                out.push(format!("Line {}: {text}", n.trim()));
            }
            Some(("", _)) => {}
            _ => out.push(l.to_string()),
        }
    }
    out.join("\n")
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

fn apply(table: &mut dyn TableLike, tables: &[String], key: &str, value: Option<Value>) -> Result<()> {
    if let Some((first, rest)) = tables.split_first() {
        if value.is_none() && table.get(first).is_none() {
            return Ok(());
        }
        let next = table
            .entry(first)
            .or_insert(toml_edit::table())
            .as_table_like_mut()
            .with_context(|| format!("`{first}` is not a table"))?;
        return apply(next, rest, key, value);
    }
    match (value, table.get_mut(key).and_then(Item::as_value_mut)) {
        (None, _) => {
            table.remove(key);
        }
        // Keep what surrounds the old value: the comment after it, usually.
        (Some(new), Some(old)) => {
            let decor = old.decor().clone();
            *old = new;
            *old.decor_mut() = decor;
        }
        (Some(new), None) => {
            table.insert(key, Item::Value(new));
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
    fn nested_tables_and_removals_keep_the_rest() {
        let text = "# top\n[sync]\nenabled = true  # on\nfolder = \"/a\"\n\n[sync.s3]\nbucket = \"b\"  # mine\nendpoint = \"http://h\"\n";
        let edits = [Edit::remove(&["sync", "folder"]), Edit::set(&["sync", "s3", "region"], "auto"), Edit::remove(&["ocr", "engine"])];
        let (out, cfg) = edited(text, &edits).unwrap();
        assert_eq!(out, "# top\n[sync]\nenabled = true  # on\n\n[sync.s3]\nbucket = \"b\"  # mine\nendpoint = \"http://h\"\nregion = \"auto\"\n");
        assert_eq!(cfg.sync.s3.unwrap().region, "auto");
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
