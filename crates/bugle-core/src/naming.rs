//! Filename templates.
//!
//! Supported tokens: `{date}`, `{time}`, `{datetime}`, `{year}`, `{month}`,
//! `{day}`, `{hour}`, `{minute}`, `{second}`, `{id}`, plus whatever the
//! caller passes in `vars` (the engine supplies `{kind}`, `{label}`, `{app}`
//! (window owner) and `{title}` (window title) where they apply). Unknown
//! tokens are dropped. A `/` makes subfolders ([`render_relative`]). Name
//! clashes are numbered by [`unique_path`], which appends ` 2`, ` 3`, … to the
//! stem.

use crate::BugleError;
use chrono::Local;
use std::collections::HashMap;
use std::path::PathBuf;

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

/// Pick a path that does not exist yet by appending ` 2`, ` 3`, …
pub fn unique_path(dir: &std::path::Path, stem: &str, ext: &str) -> std::path::PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..10_000 {
        let p = dir.join(format!("{stem} {n}.{ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem} {}.{ext}", crate::media_item::short_id()))
}

#[cfg(test)]
mod tests {
    use super::*;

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
