//! `packaging/THIRD-PARTY-NOTICES.txt`: the licences of every crate linked
//! into the shipped executables, copied into the bundle next to `LICENSE`.
//!
//! The crates are the ones reachable from `bugle-app` and `bugle-cli` through
//! normal dependencies on either macOS architecture; the texts are the licence
//! files in each crate's own package. The result depends only on `Cargo.lock`,
//! so the file is committed and `cargo xtask check` fails when it is stale.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const FILE: &str = "THIRD-PARTY-NOTICES.txt";
const SHIPPED: [&str; 2] = ["bugle-app", "bugle-cli"];

/// The committed file.
pub fn path(root: &Path) -> PathBuf {
    root.join("packaging").join(FILE)
}

struct Crate {
    name: String,
    version: String,
    license: String,
    authors: String,
    url: String,
    dir: PathBuf,
}

/// Builds the notices from one `cargo metadata` document per architecture.
pub fn render(metadata: &[serde_json::Value]) -> Result<String> {
    let mut crates = BTreeMap::new();
    for doc in metadata {
        for c in shipped(doc)? {
            crates.insert((c.name.clone(), c.version.clone()), c);
        }
    }
    // Many crates carry the same file: each text is printed once. Copies that
    // differ only in line breaks and spacing count as the same.
    let mut texts: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    let mut add = |text: String, id: &str| {
        let key = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let users = &mut texts.entry(key).or_insert_with(|| (text, Vec::new())).1;
        if !users.iter().any(|u| u == id) {
            users.push(id.to_string());
        }
    };
    let mut out = String::from(
        "Bugle is distributed under the MIT License (see LICENSE). It includes the\n\
         third-party software listed below, unmodified, under the licences shown.\n\
         Written by `cargo xtask notices`; do not edit.\n\n",
    );
    for c in crates.values() {
        let id = format!("{} {}", c.name, c.version);
        out.push_str(&format!("{id}: {} ({})\n", c.license, c.url));
        let files = license_files(&c.dir)?;
        if files.is_empty() {
            add(fallback(c)?, &id);
            continue;
        }
        for f in files {
            let text = std::fs::read(&f).with_context(|| format!("reading {}", f.display()))?;
            let text = String::from_utf8_lossy(&text).replace("\r\n", "\n");
            let text: Vec<&str> = text.lines().map(str::trim_end).collect();
            add(text.join("\n").trim_matches('\n').to_string(), &id);
        }
    }
    out.push_str("Rust standard library: MIT OR Apache-2.0 (https://github.com/rust-lang/rust)\n");
    add(mit("Copyright (c) The Rust Project Contributors"), "Rust standard library");

    // In order of the first crate that uses each text.
    let mut texts: Vec<(String, Vec<String>)> = texts.into_values().collect();
    texts.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
    for (text, users) in texts {
        out.push_str(&format!("\n{}\n{}\n\n{text}\n", "=".repeat(78), wrap(&users.join(", "), 78)));
    }
    Ok(out)
}

/// The third-party crates linked into the shipped executables.
fn shipped(doc: &serde_json::Value) -> Result<Vec<Crate>> {
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    let packages: BTreeMap<String, serde_json::Value> =
        list(&doc["packages"]).into_iter().map(|p| (p["id"].as_str().unwrap_or("").to_string(), p)).collect();
    let nodes: BTreeMap<String, serde_json::Value> =
        list(&doc["resolve"]["nodes"]).into_iter().map(|n| (n["id"].as_str().unwrap_or("").to_string(), n)).collect();
    let mut todo: Vec<String> = packages
        .iter()
        .filter(|(_, p)| p["source"].is_null() && SHIPPED.iter().any(|s| p["name"] == *s))
        .map(|(id, _)| id.clone())
        .collect();
    if todo.len() != SHIPPED.len() {
        bail!("cargo metadata does not list {}", SHIPPED.join(" and "));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let node = nodes.get(&id).ok_or_else(|| anyhow!("cargo metadata: no node for {id}"))?;
        for dep in list(&node["deps"]) {
            // A null kind is a normal dependency (not dev, not build).
            if list(&dep["dep_kinds"]).iter().any(|k| k["kind"].is_null()) {
                todo.push(dep["pkg"].as_str().unwrap_or("").to_string());
            }
        }
        let p = &packages[&id];
        if p["source"].is_null() {
            continue; // Bugle's own crates.
        }
        let text = |key: &str| p[key].as_str().unwrap_or("").to_string();
        let (name, version) = (text("name"), text("version"));
        let license = text("license");
        if license.is_empty() {
            bail!("{name} {version} declares no licence; check it by hand");
        }
        out.push(Crate {
            authors: list(&p["authors"]).iter().filter_map(|a| a.as_str()).collect::<Vec<_>>().join(", "),
            url: format!("https://crates.io/crates/{name}/{version}"),
            dir: Path::new(&text("manifest_path")).parent().unwrap_or(Path::new("/")).to_path_buf(),
            name,
            version,
            license,
        });
    }
    Ok(out)
}

/// The licence, copyright and notice files at the top of a crate, sorted.
fn license_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {} (run `cargo fetch --locked`)", dir.display()))?
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_uppercase();
            let known = ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"].iter().any(|p| name.starts_with(p));
            known && !name.ends_with(".RS") && e.path().is_file()
        })
        .map(|e| e.path())
        .collect();
    files.sort();
    Ok(files)
}

/// For the few crates that package no licence file: the MIT text when that
/// is one of the choices, else an error so a person looks at it.
fn fallback(c: &Crate) -> Result<String> {
    if !c.license.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')).any(|l| l == "MIT") {
        bail!("{} {} ({}) packages no licence file; add its text to notices.rs", c.name, c.version, c.license);
    }
    let who = if c.authors.is_empty() { format!("the {} contributors", c.name) } else { c.authors.clone() };
    Ok(mit(&format!("Copyright (c) {who}")))
}

fn mit(copyright: &str) -> String {
    // The project's own LICENSE holds the standard text; swap its first lines.
    let own = include_str!("../../LICENSE");
    let body = own.split_once("Permission is hereby granted").expect("LICENSE is the MIT text").1.trim_end();
    format!("MIT License\n\n{copyright}\n\nPermission is hereby granted{body}")
}

fn wrap(text: &str, width: usize) -> String {
    let (mut out, mut line) = (String::new(), 0);
    for word in text.split(' ') {
        if line > 0 && line + 1 + word.len() > width {
            out.push('\n');
            line = 0;
        } else if line > 0 {
            out.push(' ');
            line += 1;
        }
        out.push_str(word);
        line += word.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(dir: &Path, license: serde_json::Value) -> serde_json::Value {
        let pkg = |name: &str, source: serde_json::Value| {
            json!({"id": name, "name": name, "version": "1.0.0", "source": source, "license": license,
                   "authors": ["A. Author"], "manifest_path": dir.join("Cargo.toml")})
        };
        let dep = |name: &str, kind: serde_json::Value| json!({"pkg": name, "dep_kinds": [{"kind": kind}]});
        json!({
            "packages": [pkg("bugle-app", json!(null)), pkg("bugle-cli", json!(null)), pkg("linked", json!("registry")),
                         pkg("only-dev", json!("registry")), pkg("only-build", json!("registry"))],
            "resolve": {"nodes": [
                {"id": "bugle-app", "deps": [dep("linked", json!(null)), dep("only-dev", json!("dev"))]},
                {"id": "bugle-cli", "deps": [dep("linked", json!(null)), dep("only-build", json!("build"))]},
                {"id": "linked", "deps": []}, {"id": "only-dev", "deps": []}, {"id": "only-build", "deps": []},
            ]},
        })
    }

    #[test]
    fn lists_linked_crates_with_their_texts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("LICENSE-MIT"), "Some licence text  \r\nline two\n").unwrap();
        std::fs::write(dir.path().join("license.rs"), "not a licence").unwrap();
        let out = render(&[doc(dir.path(), json!("MIT"))]).unwrap();
        assert!(out.contains("linked 1.0.0: MIT (https://crates.io/crates/linked/1.0.0)"));
        assert!(out.contains("Some licence text\nline two\n"));
        assert!(!out.contains("only-dev") && !out.contains("only-build") && !out.contains("not a licence"));
    }

    #[test]
    fn a_crate_without_a_licence_file_gets_the_mit_text_or_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let out = render(&[doc(dir.path(), json!("Apache-2.0 OR MIT"))]).unwrap();
        assert!(out.contains("Copyright (c) A. Author\n\nPermission is hereby granted, free of charge"));
        assert!(render(&[doc(dir.path(), json!("MPL-2.0"))]).is_err());
        assert!(render(&[doc(dir.path(), json!(null))]).is_err());
    }
}
