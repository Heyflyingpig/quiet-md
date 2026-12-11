//! Real clipboards (`fixtures/paste/<source>/`), pasted as the editor pastes them
//! (`src/editor/view.rs` `paste`): the HTML when there is some and it kept what the text has,
//! else the text read as Markdown. Each capture is `<how>.html` / `<how>.txt` (`select`: the answer
//! selected and copied, ⌘C; `button`: the page's own 复制 button), as macOS's pasteboard held them
//! (`public.html`, `public.utf8-plain-text`; `.rtf` when the app wrote one, kept for reference).
//!
//! Every paste must come out clean — no empty paragraphs, no line breaks left inside a
//! paragraph, an ordered list numbered on, no code block empty — and match its outline
//! (`<how>.outline`): the blocks' kinds, their nesting and how each starts.
//! `PASTE_BLESS=1 cargo test -p fdl_core --test paste_fixtures` rewrites the outlines; read the
//! diff before committing it.

use fdl_core::model::*;
use fdl_core::paste;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/paste") }

/// What ⌘V into an empty paragraph makes of a clipboard.
fn pasted(html: Option<&str>, text: Option<&str>) -> Vec<Block> {
    let html = html.map(paste::html_to_blocks);
    paste::rich_paste(html, text, false).filter(|b| !b.is_empty()).unwrap_or_else(|| text.map(|t| {
        // as `Core::paste_markdown` reads it: line ends made `\n`, then what a terminal drew
        let t = t.replace("\r\n", "\n").replace('\r', "\n");
        paste::markdown_to_blocks(&paste::terminal_text(&t).unwrap_or(t), Default::default())
    }).unwrap_or_default())
}

fn kind(b: &Block) -> String {
    match &b.kind {
        BlockKind::Text if b.align == Align::Center && b.text.runs.iter().any(|r| r.marks.inline.as_ref().and_then(Inline::equation).is_some()) => "math".into(),
        BlockKind::Text => "p".into(),
        BlockKind::Heading { level, .. } => format!("h{level}"),
        BlockKind::Bullet => "ul".into(),
        BlockKind::Ordered { seq: Some(n) } => format!("ol{n}"),
        BlockKind::Ordered { .. } => "ol".into(),
        BlockKind::Todo { done } => if *done { "done" } else { "todo" }.into(),
        BlockKind::Quote => "quote".into(),
        BlockKind::Code { lang, .. } => format!("code({lang},{} lines)", b.text.text.lines().count()),
        BlockKind::Table(t) => format!("table({}x{})", t.rows.len(), t.rows.first().map_or(0, Vec::len)),
        BlockKind::Divider => "hr".into(),
        BlockKind::Image { .. } => "img".into(),
        BlockKind::Callout { .. } => "callout".into(),
        k => format!("{k:?}").split([' ', '{', '(']).next().unwrap_or("?").to_lowercase(),
    }
}

/// The text with formulas as `$tex$`, marks as Markdown-ish (bold `**`, code `` ` ``, link `[]`).
fn shown(t: &RichText) -> String {
    let mut s = String::new();
    for (r, m) in t.spans() {
        let mut w = match m.inline.as_ref().and_then(Inline::equation) {
            Some(tex) => format!("${tex}$"),
            None => t.text[r].to_string(),
        };
        if m.code { w = format!("`{w}`") }
        if m.bold { w = format!("**{w}**") }
        if m.link.is_some() { w = format!("[{w}]") }
        s.push_str(&w);
    }
    s
}

fn outline(blocks: &[Block], depth: usize, out: &mut String) {
    for b in blocks {
        let text: String = shown(&b.text).chars().take(28).collect();
        let text = text.replace('\n', "⏎");
        out.push_str(&format!("{}{}{}{}\n", "  ".repeat(depth), kind(b), if text.is_empty() { "" } else { " " }, text));
        outline(&b.children, depth + 1, out);
        if let BlockKind::Table(t) = &b.kind {
            for row in t.rows.iter().take(1) {
                let cells: Vec<String> = row.iter().map(|c| c.blocks.iter().map(|b| shown(&b.text)).collect::<Vec<_>>().join("⏎")).collect();
                out.push_str(&format!("{}| {} |\n", "  ".repeat(depth + 1), cells.join(" | ")));
            }
        }
    }
}

/// What every paste must be, whatever it came from.
fn clean(blocks: &[Block], at: &str, problems: &mut Vec<String>) {
    let mut prev_ordered = false;
    for (i, b) in blocks.iter().enumerate() {
        let here = format!("{at}/{i} {}", kind(b));
        match &b.kind {
            BlockKind::Text | BlockKind::Heading { .. } if b.text.text.trim().is_empty() && b.children.is_empty() => problems.push(format!("{here}: empty paragraph")),
            BlockKind::Code { .. } if b.text.text.trim().is_empty() => problems.push(format!("{here}: empty code block")),
            BlockKind::Ordered { seq: Some(n @ 1) } if prev_ordered => problems.push(format!("{here}: numbering restarts at {n} inside a list")),
            _ => {}
        }
        if b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }) && b.text.text.contains('\n') && !matches!(b.kind, BlockKind::Heading { .. }) {
            problems.push(format!("{here}: a line break inside: {:?}", b.text.text));
        }
        if b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }) && b.text.text.chars().any(|c| matches!(c, '\u{200b}' | '\u{feff}')) {
            problems.push(format!("{here}: zero-width characters: {:?}", b.text.text));
        }
        prev_ordered = matches!(b.kind, BlockKind::Ordered { .. });
        clean(&b.children, &here, problems);
        if let BlockKind::Table(t) = &b.kind {
            for (r, row) in t.rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    if cell.blocks.iter().filter(|b| b.text.text.trim().is_empty() && b.children.is_empty() && !matches!(b.kind, BlockKind::Image { .. })).count() > usize::from(cell.blocks.len() == 1) {
                        problems.push(format!("{here} cell {r},{c}: empty paragraph"));
                    }
                }
            }
        }
    }
}

/// Paragraphs a page draws empty: `<p>` with nothing but `<br>`, `&nbsp;` or spaces in it.
fn blank_paragraphs(html: &str) -> usize {
    let mut n = 0;
    let mut rest = html;
    while let Some(i) = rest.find("<p") {
        rest = &rest[i + 2..];
        if !rest.starts_with([' ', '>']) { continue }
        let Some(open) = rest.find('>') else { break };
        let Some(close) = rest.find("</p>") else { break };
        if close < open { continue }
        let inner = &rest[open + 1..close];
        let mut t = inner.to_string();
        while let (Some(a), Some(b)) = (t.find('<'), t.find('>')) { if b < a { break } let tag = t[a..=b].to_string(); if !(tag.starts_with("<br") || tag.starts_with("<span") || tag.starts_with("</span") || tag.starts_with("<a ") || tag.starts_with("</a")) { t.clear(); t.push('x'); break } t.replace_range(a..=b, ""); }
        if t.replace("&nbsp;", "").replace('\u{a0}', "").trim().is_empty() { n += 1 }
    }
    n
}

/// Every capture: `<how>.html` (with `<how>.txt` beside it, the fallback) or `<how>.txt` alone.
fn captures() -> Vec<(String, Option<String>, Option<String>, PathBuf)> {
    let mut out = vec![];
    let mut sources: Vec<_> = std::fs::read_dir(dir()).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    sources.sort();
    for src in sources {
        let mut hows: Vec<String> = std::fs::read_dir(&src).unwrap().flatten().filter_map(|e| {
            let p = e.path();
            matches!(p.extension()?.to_str()?, "html" | "txt").then(|| p.file_stem()?.to_str().map(str::to_string))?
        }).collect();
        hows.sort();
        hows.dedup();
        for how in hows {
            let read = |ext: &str| std::fs::read_to_string(src.join(format!("{how}.{ext}"))).ok();
            let name = format!("{}/{how}", src.file_name().unwrap().to_string_lossy());
            out.push((name, read("html"), read("txt"), src.join(format!("{how}.outline"))));
        }
    }
    out
}

#[test]
fn every_capture_pastes_clean_and_as_outlined() {
    let bless = std::env::var_os("PASTE_BLESS").is_some();
    let mut problems = vec![];
    let caps = captures();
    assert!(caps.len() >= 20, "{} captures", caps.len());
    for (name, html, text, at) in caps {
        let blocks = pasted(html.as_deref(), text.as_deref());
        if blocks.is_empty() { problems.push(format!("{name}: nothing pasted")); continue }
        // An empty line the page shows (an editor's `<p><br></p>`, typed by the author) stays one;
        // no more of them than that.
        let shown_blank = html.as_deref().map_or(0, blank_paragraphs);
        let mut p = vec![];
        clean(&blocks, &name, &mut p);
        let blank = p.iter().filter(|p| p.ends_with("empty paragraph")).count();
        if blank > shown_blank { problems.push(format!("{name}: {blank} empty paragraphs, the page shows {shown_blank}")) }
        problems.extend(p.into_iter().filter(|p| !p.ends_with("empty paragraph")));
        let mut o = String::new();
        outline(&blocks, 0, &mut o);
        if bless {
            std::fs::write(&at, &o).unwrap();
        } else {
            match std::fs::read_to_string(&at) {
                Ok(want) if want == o => {}
                Ok(want) => problems.push(format!("{name}: outline differs\n--- want\n{want}--- got\n{o}")),
                Err(_) => problems.push(format!("{name}: no {} (PASTE_BLESS=1 writes it)\n{o}", at.display())),
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The text alone (the HTML lost or refused): still no empty paragraphs, numbering on.
#[test]
fn every_capture_text_alone_pastes_clean() {
    let mut problems = vec![];
    for (name, _, text, _) in captures() {
        let Some(text) = text else { continue };
        let blocks = paste::markdown_to_blocks(&text, Default::default());
        let mut p = vec![];
        clean(&blocks, &format!("{name}.txt"), &mut p);
        // a line break inside a paragraph can't come from text read line by line; numbering may
        // restart where the text itself numbers anew (a select-copy's lists lose their markers)
        problems.extend(p.into_iter().filter(|p| p.contains("empty")));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Windows hands the same HTML over as CF_HTML (`HTML Format`: a header of offsets, the page
/// with the copied part between `<!--StartFragment-->` and `<!--EndFragment-->`), and Linux as
/// `text/html`; both reach `html_to_blocks` through `clip_html::cf_html_page` and paste the same.
#[test]
fn windows_cf_html_pastes_the_same() {
    for (name, html, text, _) in captures() {
        let Some(html) = html else { continue };
        let frag = html.trim_start_matches("<meta charset='utf-8'>");
        let page = format!("<html><body>\r\n<!--StartFragment-->{frag}<!--EndFragment-->\r\n</body></html>");
        let head = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\nSourceURL:https://example.com/\r\n";
        let (sh, sf) = (head.len(), head.len() + page.find("<!--StartFragment-->").unwrap() + "<!--StartFragment-->".len());
        let (ef, eh) = (head.len() + page.find("<!--EndFragment-->").unwrap(), head.len() + page.len());
        let head = head
            .replacen("StartHTML:0000000000", &format!("StartHTML:{sh:010}"), 1)
            .replacen("EndHTML:0000000000", &format!("EndHTML:{eh:010}"), 1)
            .replacen("StartFragment:0000000000", &format!("StartFragment:{sf:010}"), 1)
            .replacen("EndFragment:0000000000", &format!("EndFragment:{ef:010}"), 1);
        let cf = format!("{head}{page}");
        let (mut a, mut b) = (String::new(), String::new());
        outline(&pasted(Some(&html), text.as_deref()), 0, &mut a);
        outline(&pasted(Some(&fdl_core::clip_html::cf_html_page(&cf)), text.as_deref()), 0, &mut b);
        assert_eq!(a, b, "{name}");
    }
}

/// Windows' clipboard ends its lines `\r\n`, in the text and in the HTML: every capture pastes
/// the same that way.
#[test]
fn windows_line_ends_paste_the_same() {
    for (name, html, text, _) in captures() {
        let crlf = |s: &str| s.replace("\r\n", "\n").replace('\n', "\r\n");
        let (mut a, mut b) = (String::new(), String::new());
        outline(&pasted(html.as_deref(), text.as_deref()), 0, &mut a);
        outline(&pasted(html.as_deref().map(crlf).as_deref(), text.as_deref().map(crlf).as_deref()), 0, &mut b);
        assert_eq!(a, b, "{name}");
    }
}

/// `PASTE_REPORT=<dir> cargo test -p fdl_core --test paste_fixtures report -- --ignored`: each
/// capture's outline into `<dir>/<source>-<how>.quiet` (`PASTE_OLD_GATE=1`: as 0.2.9 chose, the
/// text whenever it held a formula), for comparing with other apps' pastes.
#[test]
#[ignore]
fn report() {
    let dir = PathBuf::from(std::env::var("PASTE_REPORT").expect("PASTE_REPORT"));
    let old = std::env::var_os("PASTE_OLD_GATE").is_some();
    for (name, html, text, _) in captures() {
        let html = html.filter(|_| !(old && text.as_deref().is_some_and(|t| paste::has_math(t) && paste::tsv_table(t).is_none())));
        let blocks = pasted(html.as_deref(), text.as_deref());
        let mut o = String::new();
        outline(&blocks, 0, &mut o);
        std::fs::write(dir.join(format!("{}.quiet", name.replace('/', "-"))), o).unwrap();
    }
}
