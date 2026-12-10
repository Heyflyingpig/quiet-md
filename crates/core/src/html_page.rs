//! An `.html` file in a folder, shown as a page you read (#438): what `paste::html_to_blocks`
//! takes from it (headings, paragraphs, lists, tables, code, pictures, links), never run, never
//! written. Scripts, styles, frames and embeds are left out there; here a picture from the web
//! is a link to it, not loaded (a page opened must not reach out), and one beside the file is
//! found from the file's folder. The title is the page's `<title>`, else the file's name.

use crate::model::*;
use std::path::Path;

/// File names an HTML page has, in any case.
pub fn is_html_name(name: &str) -> bool {
    name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).is_some_and(|(_, e)| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// `text` (an HTML file named `name` in `dir`) as a page to read.
pub fn read(text: &str, name: &str, dir: Option<&Path>) -> Document {
    let mut doc = Document { blocks: crate::paste::html_to_blocks_in(text, dir), ..Default::default() };
    let title = title_of(text).unwrap_or_else(|| name.rsplit_once('.').map_or(name, |(s, _)| s).to_string());
    doc.title = RichText::plain(&title);
    doc.for_each_block_mut(|b| {
        let BlockKind::Image { src, caption, .. } = &mut b.kind else { return };
        let s = src.trim().to_string();
        if s.contains("://") || s.starts_with("//") {
            // from the web: a link to the picture, never fetched
            let words = caption.clone().filter(|c| !c.trim().is_empty()).unwrap_or_else(|| s.clone());
            let link = if s.starts_with("//") { format!("https:{s}") } else { s };
            let mut text = RichText::plain(&words);
            text.update_marks(0..words.len(), |m| m.link = Some(link.clone()));
            b.kind = BlockKind::Text;
            b.text = text;
        }
    });
    doc
}

/// The text of the page's `<title>`, if it has one with words in it.
fn title_of(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let end = start + lower[start..].find("</title")?;
    let t: String = crate::paste::html_to_blocks(&format!("<p>{}</p>", &text[start..end])).first().map(|b| b.text.text.clone()).unwrap_or_default();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_html_file_reads_as_a_page_that_reaches_nothing() {
        let d = std::env::temp_dir().join(format!("quiet-html-page-{}", std::process::id()));
        std::fs::create_dir_all(d.join("img")).unwrap();
        std::fs::write(d.join("img/a b.png"), b"png").unwrap();
        let src = "<!doctype html><html><head><title> 设计 &amp; 说明 </title><style>p{color:red}</style><script>alert(1)</script></head>\
            <body><h1>概览</h1><p>正文 <a href=\"https://quiet.md\">链接</a></p><img src=\"https://cdn.example.com/x.png\" alt=\"远程图\">\
            <img src=\"img/a%20b.png\"><iframe src=\"https://evil.example\"></iframe><ul><li>一</li></ul></body></html>";
        let doc = read(src, "spec.html", Some(&d));
        assert_eq!(doc.title.text, "设计 & 说明");
        let all: String = doc.blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>().join("|");
        assert!(!all.contains("alert") && !all.contains("color:red") && !all.contains("evil"), "{all}");
        assert!(doc.blocks.iter().any(|b| b.kind == BlockKind::Heading { level: 1, seq_auto: false } && b.text.text == "概览"));
        // the picture from the web is a link to it, not an image to load
        let remote = doc.blocks.iter().find(|b| b.text.text == "远程图").unwrap();
        assert_eq!((&remote.kind, remote.text.runs[0].marks.link.as_deref()), (&BlockKind::Text, Some("https://cdn.example.com/x.png")));
        assert!(doc.blocks.iter().any(|b| matches!(&b.kind, BlockKind::Image { src, .. } if src == &d.join("img/a b.png").to_string_lossy())));
        assert_eq!(read("<p>x</p>", "笔记.HTML", None).title.text, "笔记");
        assert!(is_html_name("a.HTM") && is_html_name("b.html") && !is_html_name(".html") && !is_html_name("c.xhtml"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
