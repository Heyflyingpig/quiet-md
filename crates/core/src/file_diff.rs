//! What changed in one file between two versions, for `quiet show` and `quiet
//! diff` (docs/design/history-and-sync.md §4): a page (DocxXML, Markdown) by
//! block (`changes::block_diff`), other text by line, anything else by size.

use crate::changes::{Hunk, block_diff};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status { Added, Removed, Changed }

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileDiff {
    pub path: String,
    pub status: Status,
    /// A page's blocks that changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<Hunk>,
    /// Other text's lines: `+line` / `-line`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<String>,
    /// Sizes for what isn't text (a picture, a board's or table's file).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sizes: Option<(u64, u64)>,
}

fn ext(path: &str) -> String { path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default() }

fn markdown(path: &str) -> bool { crate::shown::kind_of_name(path).is_some_and(|(_, md)| md) }

/// `bytes` read as a page, if it is one.
pub fn page(path: &str, bytes: &[u8]) -> Option<crate::model::Document> {
    let text = std::str::from_utf8(bytes).ok()?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let title = name.rsplit_once('.').map_or(name, |(t, _)| t);
    match ext(path).as_str() {
        "xml" => crate::docxml::parse(text).ok(),
        _ if markdown(path) => Some(crate::markdown::parse_file(text, title, None)),
        _ => None,
    }
}

fn text_file(path: &str) -> bool { matches!(ext(path).as_str(), "txt" | "json" | "csv" | "yaml" | "yml" | "html" | "css" | "js" | "ts" | "excalidraw" | "gitignore") || ext(path).is_empty() }

/// `before` → `after` of `path` (None: absent then).
pub fn file_diff(path: &str, before: Option<&[u8]>, after: Option<&[u8]>) -> FileDiff {
    let status = match (before, after) { (None, _) => Status::Added, (_, None) => Status::Removed, _ => Status::Changed };
    let mut d = FileDiff { path: path.to_string(), status, blocks: vec![], lines: vec![], sizes: None };
    let empty = crate::model::Document::default();
    let (pa, pb) = (before.map(|b| page(path, b)), after.map(|b| page(path, b)));
    if pa.as_ref().is_none_or(Option::is_some) && pb.as_ref().is_none_or(Option::is_some) && (pa.is_some() || pb.is_some()) {
        let (a, b) = (pa.flatten(), pb.flatten());
        d.blocks = block_diff(a.as_ref().unwrap_or(&empty), b.as_ref().unwrap_or(&empty));
        return d
    }
    let text = |b: Option<&[u8]>| b.map(|b| std::str::from_utf8(b).ok().map(str::to_string));
    match (text(before), text(after)) {
        (a, b) if text_file(path) && a.as_ref().is_none_or(Option::is_some) && b.as_ref().is_none_or(Option::is_some) => {
            let (a, b) = (a.flatten().unwrap_or_default(), b.flatten().unwrap_or_default());
            d.lines = crate::diff::diff(&a, &b, false).into_iter().filter_map(|l| match l.kind {
                crate::diff::Kind::Same => None,
                crate::diff::Kind::Added => Some(format!("+{}", l.text)),
                crate::diff::Kind::Removed => Some(format!("-{}", l.text)),
            }).collect();
        }
        _ => d.sizes = Some((before.map_or(0, |b| b.len() as u64), after.map_or(0, |b| b.len() as u64))),
    }
    d
}

/// Paths whose contents differ between two versions' files (path → blob id), sorted.
pub fn changed_paths(a: &std::collections::BTreeMap<String, String>, b: &std::collections::BTreeMap<String, String>) -> Vec<String> {
    let mut out: Vec<String> = a.iter().filter(|(p, s)| !p.ends_with('/') && b.get(*p) != Some(s)).map(|(p, _)| p.clone())
        .chain(b.keys().filter(|p| !p.ends_with('/') && !a.contains_key(*p)).cloned()).collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_by_block_text_by_line_the_rest_by_size() {
        let a = b"# Plan\n\nfirst\n\nsecond\n";
        let b = b"# Plan\n\nfirst, edited\n\nsecond\n\nthird\n";
        let d = file_diff("a/计划.md", Some(a), Some(b));
        assert_eq!(d.status, Status::Changed);
        assert_eq!(d.blocks, vec![
            Hunk::Changed { kind: "text".into(), before: "first".into(), after: "first, edited".into() },
            Hunk::Added { kind: "text".into(), text: "third".into() },
        ]);
        let gone = file_diff("计划.md", Some(a), None);
        assert_eq!((gone.status, gone.blocks.len()), (Status::Removed, 3));
        let t = file_diff("notes.txt", Some(b"a\nb\n"), Some(b"a\nc\n"));
        assert_eq!(t.lines, ["-b", "+c"]);
        let p = file_diff(".assets/x.png", Some(&[0x89, 0x50, 0xff]), Some(&[0x89]));
        assert_eq!(p.sizes, Some((3, 1)));
    }

    #[test]
    fn changed_paths_skip_folders_and_the_same() {
        let m = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        assert_eq!(changed_paths(&m(&[("a", "1"), ("b", "2"), ("d/", "")]), &m(&[("a", "1"), ("b", "3"), ("c", "4"), ("e/", "")])), ["b", "c"]);
    }
}
