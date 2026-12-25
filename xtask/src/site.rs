//! `cargo xtask site`: the public web site as plain files.
//!
//! `site/` is copied as it is (the front page, styles, script, pictures);
//! `docs/guide/*.md` becomes `guide/*.html` in the frame `site/guide.html`.
//! The guide's links are written for GitHub (`capture.md#windows`), so it
//! reads well there too, and are rewritten here. A link to a page, heading or
//! file that does not exist fails the build.

use anyhow::{bail, Context, Result};
use pulldown_cmark::{html, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The guide's pages in reading order, grouped as in the sidebar.
const GUIDE: &[(&str, &[&str])] = &[
    ("Start", &["install", "first-steps", "troubleshooting"]),
    ("Use", &["capture", "record", "annotate", "video-editor", "text-and-ai", "sync"]),
    ("Set up", &["settings", "config"]),
    ("Automate", &["cli", "agents"]),
    ("About", &["privacy"]),
];
const FRAME: &str = "guide.html";
const REPO: &str = "https://github.com/mlloyd5/bugle/blob/main/";

struct Page {
    slug: &'static str,
    title: String,
    /// The first paragraph as plain text, for search results.
    summary: String,
    body: String,
    /// (id, text) of the second-level headings.
    sections: Vec<(String, String)>,
    ids: HashSet<String>,
    /// Links to other pages: (slug, anchor).
    links: Vec<(String, Option<String>)>,
}

/// Builds the site into `out` and returns the number of pages.
pub fn build(root: &Path, out: &Path) -> Result<usize> {
    let guide = root.join("docs").join("guide");
    let slugs: Vec<&'static str> = GUIDE.iter().flat_map(|(_, s)| s.iter().copied()).collect();
    for entry in std::fs::read_dir(&guide).with_context(|| format!("reading {}", guide.display()))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.strip_suffix(".md").is_some_and(|s| !slugs.contains(&s)) {
            bail!("docs/guide/{name} is not in GUIDE (xtask/src/site.rs), so nothing links to it");
        }
    }
    let mut pages = Vec::new();
    for slug in &slugs {
        let file = guide.join(format!("{slug}.md"));
        let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
        pages.push(render(slug, &text, root).with_context(|| format!("docs/guide/{slug}.md"))?);
    }
    check_links(&pages)?;

    if out.exists() {
        std::fs::remove_dir_all(out).with_context(|| format!("removing {}", out.display()))?;
    }
    copy_dir(&root.join("site"), out)?;
    let frame = std::fs::read_to_string(root.join("site").join(FRAME))?;
    std::fs::remove_file(out.join(FRAME))?;
    std::fs::create_dir_all(out.join("guide"))?;
    for (i, page) in pages.iter().enumerate() {
        let html = frame
            .replace("{{title}}", &escape(&page.title))
            .replace("{{summary}}", &escape(&page.summary))
            .replace("{{slug}}", page.slug)
            .replace("{{nav}}", &nav(&pages, page.slug))
            .replace("{{sections}}", &sections(page))
            .replace("{{steps}}", &steps(i.checked_sub(1).map(|p| &pages[p]), pages.get(i + 1)))
            .replace("{{body}}", &page.body);
        std::fs::write(out.join("guide").join(format!("{}.html", page.slug)), html)?;
    }
    check_front_page(out)?;
    Ok(pages.len() + 1)
}

fn render(slug: &'static str, text: &str, root: &Path) -> Result<Page> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_GFM;
    let mut page = Page {
        slug,
        title: String::new(),
        summary: String::new(),
        body: String::new(),
        sections: Vec::new(),
        ids: HashSet::new(),
        links: Vec::new(),
    };
    let mut events: Vec<Event> = Parser::new_ext(text, options).collect();
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            Event::Start(Tag::Heading { level, .. }) => {
                let level = *level;
                let words = text_until(&events[i + 1..], |e| matches!(e, TagEnd::Heading(_)));
                let id = unique_id(&mut page.ids, &anchor(&words));
                if level == HeadingLevel::H1 {
                    page.title = words.clone();
                } else if level == HeadingLevel::H2 {
                    page.sections.push((id.clone(), words.clone()));
                }
                if let Event::Start(Tag::Heading { id: slot, .. }) = &mut events[i] {
                    *slot = Some(CowStr::from(id));
                }
            }
            Event::Start(Tag::Paragraph) if page.summary.is_empty() => {
                page.summary = text_until(&events[i + 1..], |e| *e == TagEnd::Paragraph);
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let new = link(dest_url, &mut page, root)?;
                if let Event::Start(Tag::Link { dest_url, .. }) = &mut events[i] {
                    *dest_url = new.into();
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                // The pictures live with the site; GitHub shows them from there.
                let Some(file) = dest_url.strip_prefix("../../site/") else {
                    bail!("picture {dest_url}: put it in site/ and link it as ../../site/…");
                };
                if !root.join("site").join(file).is_file() {
                    bail!("picture {dest_url} does not exist");
                }
                let new = format!("../{file}");
                if let Event::Start(Tag::Image { dest_url, .. }) = &mut events[i] {
                    *dest_url = new.into();
                }
            }
            _ => {}
        }
        i += 1;
    }
    if page.title.is_empty() || page.summary.is_empty() {
        bail!("needs a `# Title` and an opening paragraph");
    }
    html::push_html(&mut page.body, events.into_iter());
    // Wide tables scroll inside their own box on a phone.
    page.body = page.body.replace("<table>", "<div class=\"table\" tabindex=\"0\"><table>").replace("</table>", "</table></div>");
    Ok(page)
}

/// Rewrites one link of the guide, and notes it for [`check_links`].
fn link(url: &str, page: &mut Page, root: &Path) -> Result<String> {
    if url.contains("://") || url.starts_with("mailto:") {
        return Ok(url.to_string());
    }
    let (file, fragment) = match url.split_once('#') {
        Some((f, a)) => (f, Some(a.to_string())),
        None => (url, None),
    };
    let tail = fragment.as_ref().map(|a| format!("#{a}")).unwrap_or_default();
    if file.is_empty() {
        page.links.push((page.slug.to_string(), fragment));
        return Ok(tail);
    }
    if let Some(slug) = file.strip_suffix(".md").filter(|s| !s.contains('/')) {
        page.links.push((slug.to_string(), fragment));
        return Ok(format!("{slug}.html{tail}"));
    }
    // Anything else is a file of the repository, seen from docs/guide/.
    let inside = match file.strip_prefix("../../") {
        Some(f) => f.to_string(),
        None => match file.strip_prefix("../") {
            Some(f) => format!("docs/{f}"),
            None => bail!("link {url}: not a page of the guide"),
        },
    };
    if !root.join(&inside).exists() {
        bail!("link {url}: {inside} does not exist");
    }
    Ok(format!("{REPO}{inside}{tail}"))
}

fn check_links(pages: &[Page]) -> Result<()> {
    let ids: HashMap<&str, &HashSet<String>> = pages.iter().map(|p| (p.slug, &p.ids)).collect();
    let mut broken = Vec::new();
    for page in pages {
        for (slug, fragment) in &page.links {
            let found = ids.get(slug.as_str()).is_some_and(|ids| fragment.as_ref().is_none_or(|f| ids.contains(f)));
            if !found {
                let tail = fragment.as_ref().map(|f| format!("#{f}")).unwrap_or_default();
                broken.push(format!("docs/guide/{}.md links to {slug}.md{tail}", page.slug));
            }
        }
    }
    if !broken.is_empty() {
        bail!("broken links:\n  {}", broken.join("\n  "));
    }
    Ok(())
}

/// Every relative `href` and `src` of the front page names a file of the site.
fn check_front_page(out: &Path) -> Result<()> {
    let html = std::fs::read_to_string(out.join("index.html"))?;
    for attr in ["href=\"", "src=\"", "srcset=\""] {
        for part in html.split(attr).skip(1) {
            let url = part.split('"').next().unwrap_or("");
            let file = url.split('#').next().unwrap_or("");
            if file.is_empty() || url.contains("://") || url.starts_with("data:") {
                continue;
            }
            if !out.join(file).exists() {
                bail!("site/index.html: {url} does not exist");
            }
        }
    }
    Ok(())
}

fn nav(pages: &[Page], current: &str) -> String {
    let title = |slug: &str| pages.iter().find(|p| p.slug == slug).map(|p| escape(&p.title)).unwrap_or_default();
    let mut out = String::new();
    for (group, slugs) in GUIDE {
        out.push_str(&format!("<li><span>{group}</span><ul>"));
        for slug in *slugs {
            let here = if *slug == current { " aria-current=\"page\"" } else { "" };
            out.push_str(&format!("<li><a href=\"{slug}.html\"{here}>{}</a></li>", title(slug)));
        }
        out.push_str("</ul></li>");
    }
    out
}

fn sections(page: &Page) -> String {
    page.sections.iter().map(|(id, text)| format!("<li><a href=\"#{id}\">{}</a></li>", escape(text))).collect()
}

fn steps(previous: Option<&Page>, next: Option<&Page>) -> String {
    let one = |p: &Page, rel: &str, word: &str| {
        format!("<a rel=\"{rel}\" href=\"{}.html\"><span>{word}</span> {}</a>", p.slug, escape(&p.title))
    };
    let previous = previous.map(|p| one(p, "prev", "Previous")).unwrap_or_default();
    previous + &next.map(|p| one(p, "next", "Next")).unwrap_or_default()
}

fn text_until(events: &[Event], end: impl Fn(&TagEnd) -> bool) -> String {
    let mut out = String::new();
    for e in events {
        match e {
            Event::End(t) if end(t) => break,
            Event::Text(t) | Event::Code(t) => out.push_str(t),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => {}
        }
    }
    out
}

/// GitHub's heading anchors: lower case, spaces to hyphens, no punctuation.
fn anchor(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .collect()
}

fn unique_id(ids: &mut HashSet<String>, id: &str) -> String {
    let mut out = id.to_string();
    let mut n = 1;
    while !ids.insert(out.clone()) {
        out = format!("{id}-{n}");
        n += 1;
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        if entry.file_name() == ".DS_Store" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(slug: &'static str, text: &str) -> Result<Page> {
        render(slug, text, &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".."))
    }

    #[test]
    fn headings_links_and_summary() {
        let p = page("capture", "# Take `area` shots\n\nFirst *words*.\n\n## A window, please!\n\n[x](sync.md#s3) [y](#a-window-please) [z](../AGENTS.md)\n").unwrap();
        assert_eq!((p.title.as_str(), p.summary.as_str()), ("Take area shots", "First words."));
        assert_eq!(p.sections, [("a-window-please".to_string(), "A window, please!".to_string())]);
        assert!(p.body.contains("href=\"sync.html#s3\"") && p.body.contains("href=\"#a-window-please\""));
        assert!(p.body.contains("blob/main/docs/AGENTS.md"));
        // The heading exists, the other page does not.
        assert!(check_links(&[p]).unwrap_err().to_string().contains("sync.md#s3"));
    }

    #[test]
    fn missing_files_and_pictures_fail() {
        assert!(page("capture", "# T\n\n[x](../NOPE.md)\n").is_err());
        assert!(page("capture", "# T\n\n![x](nope.png)\n").is_err());
        assert!(page("capture", "No title\n").is_err());
    }

    #[test]
    fn repeated_headings_get_their_own_ids() {
        let p = page("capture", "# T\n\nWords.\n\n## Same\n\n## Same\n").unwrap();
        assert_eq!(p.sections.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["same", "same-1"]);
    }
}
