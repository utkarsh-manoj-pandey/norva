// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/bookmarks_io.rs
// Description: The "Netscape bookmark file" format that browsers import and
//              export. Only http(s) addresses are accepted.
// ============================================================================

use crate::db::BookmarkEntry;
use crate::util::{esc, is_web_url};

const MAX_ITEMS: usize = 5000;

#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub url: String,
    pub title: String,
    /// Innermost folder name; empty at the top level.
    pub folder: String,
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The value of `href="…"` inside a tag.
fn href(tag: &str) -> Option<String> {
    // ASCII lowering keeps byte offsets identical.
    let at = tag.to_ascii_lowercase().find("href=\"")? + 6;
    let rest = &tag[at..];
    Some(unescape(&rest[..rest.find('"')?]))
}

/// Text from the start of `html` up to the next tag.
fn text_of(html: &str) -> String {
    unescape(html[..html.find('<').unwrap_or(html.len())].trim())
}

pub fn parse(html: &str) -> Vec<Imported> {
    let mut found = Vec::new();
    // One entry per open <DL>; `None` for lists without a heading of their own.
    let mut folders: Vec<Option<String>> = Vec::new();
    let mut heading: Option<String> = None;
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        let name = tag.split_ascii_whitespace().next().unwrap_or("").to_ascii_lowercase();
        match name.as_str() {
            "h3" => {
                // The browser's own toolbar folder maps to our bar.
                let toolbar = tag.to_ascii_lowercase().contains("personal_toolbar_folder=\"true\"");
                heading = (!toolbar).then(|| text_of(rest));
            }
            "dl" => folders.push(heading.take()),
            "/dl" => {
                folders.pop();
            }
            "a" => {
                if let Some(url) = href(tag).filter(|u| is_web_url(u)) {
                    let title = text_of(rest);
                    let title = if title.is_empty() { url.clone() } else { title };
                    let folder = folders.iter().rev().find_map(Clone::clone).unwrap_or_default();
                    found.push(Imported { url, title, folder });
                    if found.len() == MAX_ITEMS {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    found
}

pub fn export(entries: &[BookmarkEntry]) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    let link = |e: &BookmarkEntry| format!("<DT><A HREF=\"{}\">{}</A>\n", esc(&e.url), esc(&e.title));
    let mut folders: std::collections::BTreeMap<&str, Vec<&BookmarkEntry>> = Default::default();
    for entry in entries {
        folders.entry(entry.folder.as_str()).or_default().push(entry);
    }
    for (folder, items) in folders {
        let top = folder.is_empty() || folder == "Bookmarks";
        if !top {
            out.push_str(&format!("<DT><H3>{}</H3>\n<DL><p>\n", esc(folder)));
        }
        items.into_iter().for_each(|e| out.push_str(&link(e)));
        if !top {
            out.push_str("</DL><p>\n");
        }
    }
    out.push_str("</DL><p>\n");
    out
}
