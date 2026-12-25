//! Filename templates.
//!
//! Supported tokens: `{date}`, `{time}`, `{datetime}`, `{year}`, `{month}`,
//! `{day}`, `{hour}`, `{minute}`, `{second}`, `{id}`, plus whatever the
//! caller passes in `vars` (the engine supplies `{kind}`, `{label}`, `{app}`
//! (window owner) and `{title}` (window title) where they apply). Unknown
//! tokens are dropped. A `/` makes subfolders ([`render_relative`]). Name
//! clashes are numbered by [`reserve_path`] (and [`unique_path`], which only
//! looks), which append ` 2`, ` 3`, … to the stem.

use crate::BugleError;
use chrono::Local;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const DEFAULT_TEMPLATE: &str = "Bugle {date} at {time}";

pub fn render(template: &str, vars: &HashMap<&str, String>) -> String {
    let now = Local::now();
    let builtin = |k: &str| -> Option<String> {
        let fmt = match k {
            "date" => "%Y-%m-%d",
            "time" => "%H.%M.%S",
            "datetime" => "%Y-%m-%d_%H.%M.%S",
            "year" => "%Y",
            "month" => "%m",
            "day" => "%d",
            "hour" => "%H",
            "minute" => "%M",
            "second" => "%S",
            "id" => return Some(crate::media_item::short_id()),
            _ => return None,
        };
        Some(now.format(fmt).to_string())
    };
    // One pass over the template: tokens are resolved where they appear and
    // substituted values are never re-scanned, so braces inside a window
    // title or label survive. Unknown tokens and stray `{` are dropped.
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(['{', '}']) {
            Some(j) if after.as_bytes()[j] == b'}' => {
                let name = &after[..j];
                if let Some(v) = builtin(name) {
                    out.push_str(&v);
                } else if let Some(v) = vars.get(name) {
                    out.push_str(&sanitize(v));
                }
                rest = &after[j + 1..];
            }
            _ => rest = after,
        }
    }
    out.push_str(rest);
    let tidy = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if tidy.is_empty() {
        format!("Bugle {}", now.format("%Y-%m-%d_%H.%M.%S"))
    } else {
        tidy
    }
}

/// [`render`] for a file under a folder: the subfolder a `/` in the template
/// makes (empty without one) and the file's stem. Values never contain a `/`
/// (see [`sanitize`]). Folders that come out empty (a token with no value)
/// are left out, and a template that ends in `/` names the file itself.
///
/// The result stays inside the folder: a template that starts with `/` or
/// has a `..` folder is an error.
pub fn render_relative(template: &str, vars: &HashMap<&str, String>) -> Result<(PathBuf, String), BugleError> {
    let bad = |why: &str| BugleError::Invalid(format!("filename_template {template:?} {why}"));
    if template.trim_start().starts_with('/') {
        return Err(bad("must not start with '/': files go under save_dir"));
    }
    let rendered = render(template, vars);
    let mut parts: Vec<&str> = rendered.split('/').map(str::trim).collect();
    let stem = match parts.pop() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => render(DEFAULT_TEMPLATE, vars),
    };
    parts.retain(|p| !p.is_empty() && *p != ".");
    if parts.contains(&"..") {
        return Err(bad("must not contain a '..' folder"));
    }
    Ok((parts.iter().collect(), stem))
}

/// Make a string safe as a filename component.
pub fn sanitize(s: &str) -> String {
    // A value that is all dots would name this folder or the one above.
    if !s.trim().is_empty() && s.trim().chars().all(|c| c == '.') {
        return "-".into();
    }
    s.chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '\0' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(120)
        .collect()
}

/// `stem.ext`, then `stem 2.ext`, `stem 3.ext`, …; without the dot when `ext`
/// is empty. Ends with a name that is as good as unique.
fn candidates<'a>(dir: &'a Path, stem: &'a str, ext: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    let name = move |stem: &str| dir.join(if ext.is_empty() { stem.to_string() } else { format!("{stem}.{ext}") });
    std::iter::once(name(stem))
        .chain((2..10_000).map(move |n| name(&format!("{stem} {n}"))))
        .chain(std::iter::once_with(move || name(&format!("{stem} {}", crate::media_item::short_id()))))
}

/// The first name that does not exist yet, by appending ` 2`, ` 3`, … It is
/// still free for anyone to take: use [`reserve_path`] for a file to write.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut last = PathBuf::new();
    for p in candidates(dir, stem, ext) {
        if !p.exists() {
            return p;
        }
        last = p;
    }
    last
}

/// Like [`unique_path`], but the name is taken: an empty file is created
/// there in one step, so two captures in the same second (from any thread or
/// process) never get the same one. Write the real file over it.
pub fn reserve_path(dir: &Path, stem: &str, ext: &str) -> std::io::Result<Reserved> {
    let mut taken = None;
    for p in candidates(dir, stem, ext) {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(f) => return Ok(Reserved { file: file_id(&f.metadata()?), path: p }),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => taken = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(taken.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))
}

/// A name taken by [`reserve_path`]. When it is dropped with that empty file
/// still there (nothing was saved) the file is removed; one that someone else
/// made there since (the saved file was moved on by a sync, which freed the
/// name) is not.
#[derive(Debug)]
pub struct Reserved {
    path: PathBuf,
    file: (u64, u64),
}

/// The device and inode of a file.
fn file_id(m: &std::fs::Metadata) -> (u64, u64) {
    (m.dev(), m.ino())
}

impl Reserved {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == 0 && file_id(&m) == self.file) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_names_are_never_shared() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let all: Vec<Reserved> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..8).map(|_| s.spawn(|| (0..10).map(|_| reserve_path(dir, "shot", "png").unwrap()).collect::<Vec<_>>())).collect();
            threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        let distinct: std::collections::HashSet<_> = all.iter().map(|r| r.path().to_path_buf()).collect();
        assert_eq!(distinct.len(), 80);
        assert!(distinct.contains(&dir.join("shot.png")) && distinct.contains(&dir.join("shot 80.png")));
        // What was written stays, the rest is given back.
        std::fs::write(all[0].path(), b"x").unwrap();
        let written = all[0].path().to_path_buf();
        drop(all);
        let left: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(left, [written]);

        // Saved and moved away: the name is someone else's when they take it.
        let first = reserve_path(dir, "moved", "png").unwrap();
        std::fs::write(first.path(), b"x").unwrap();
        std::fs::rename(first.path(), dir.join("elsewhere")).unwrap();
        let second = reserve_path(dir, "moved", "png").unwrap();
        assert_eq!(first.path(), second.path());
        drop(first);
        assert!(second.path().exists());

        // A name taken by a link to nothing is taken.
        std::os::unix::fs::symlink("nowhere", dir.join("link")).unwrap();
        assert_eq!(reserve_path(dir, "link", "").unwrap().path(), dir.join("link 2"));
        assert!(reserve_path(&dir.join("missing"), "a", "png").is_err());
    }

    #[test]
    fn renders_and_drops_unknown() {
        let mut vars = HashMap::new();
        vars.insert("app", "Safari".to_string());
        let s = render("{app} {nope} {year}", &vars);
        assert!(s.starts_with("Safari "));
        assert!(!s.contains("nope"));
    }

    #[test]
    fn braces_in_values_survive() {
        let mut vars = HashMap::new();
        vars.insert("title", "fn main() { loop".to_string());
        vars.insert("label", "a/b {x} }".to_string());
        let s = render("{title} - {label} {year}", &vars);
        let year = Local::now().format("%Y").to_string();
        assert_eq!(s, format!("fn main() {{ loop - a-b {{x}} }} {year}"));
    }

    #[test]
    fn stray_brace_in_template_does_not_swallow_the_rest() {
        let s = render("shot { {year} end", &HashMap::new());
        let year = Local::now().format("%Y").to_string();
        assert_eq!(s, format!("shot {year} end"));
    }

    #[test]
    fn vars_are_sanitised() {
        let mut vars = HashMap::new();
        vars.insert("kind", "screenshot".to_string());
        vars.insert("app", "a:b/c".to_string());
        assert_eq!(render("{kind}-{app}", &vars), "screenshot-a-b-c");
    }

    #[test]
    fn empty_result_falls_back() {
        let mut vars = HashMap::new();
        vars.insert("title", "   ".to_string());
        for t in ["", "{title}", "{nope} {}", "{", "   "] {
            let s = render(t, &vars);
            assert!(s.starts_with("Bugle ") && s.len() > "Bugle ".len(), "{t:?} -> {s:?}");
        }
    }

    #[test]
    fn a_slash_in_the_template_makes_subfolders() {
        let mut vars = HashMap::new();
        vars.insert("app", "Safari".to_string());
        vars.insert("title", "a/b".to_string());
        vars.insert("label", "..".to_string());
        let year = Local::now().format("%Y").to_string();
        let got = |t: &str| render_relative(t, &vars).unwrap();
        assert_eq!(got("shot"), (PathBuf::new(), "shot".into()));
        assert_eq!(got("{year}/{app}/{title}"), (PathBuf::from(&year).join("Safari"), "a-b".into()));
        // No value for a token: no folder for it, and never the root.
        assert_eq!(got("{nope}/shot"), (PathBuf::new(), "shot".into()));
        assert_eq!(got("a//./b / c"), (PathBuf::from("a/b"), "c".into()));
        let (dir, stem) = got("{year}/");
        assert!(dir.as_os_str() == year.as_str() && stem.starts_with("Bugle "), "{stem}");
        // A value cannot climb out; the template must not.
        assert_eq!(got("{label}/shot"), (PathBuf::from("-"), "shot".into()));
        for bad in ["/tmp/x", " /x", "../x", "a/../../x", "a/ .. /x"] {
            assert!(matches!(render_relative(bad, &vars), Err(BugleError::Invalid(_))), "{bad}");
        }
    }

    #[test]
    fn counter_is_not_a_token() {
        // Clashes are numbered by unique_path, not by a template token.
        assert_eq!(render("x {counter}", &HashMap::new()), "x");
    }
}
