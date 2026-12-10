//! 模板 (#603): a top-level folder named 模板 / Templates (in any of the interface's languages,
//! `is_folder_name`) holds a folder's templates: documents, Markdown, 画板, 数据库, or a folder
//! of them (a project's pages at once). 从模板新建 copies one where it is asked for
//! (`Store::from_template`) and fills its placeholders (`fill_doc`):
//!
//! `{{date}}` 2026-12-11, `{{time}}` 09:30, `{{date:FORMAT}}` / `{{time:FORMAT}}` in 快速笔记's
//! date codes (YYYY YY MM DD HH mm ss, `[text]` as written), `{{weekday}}`, and `{{title}}`: the
//! new page's title, as its own title's placeholders made it. Chinese names work as well
//! (`{{日期}}` `{{时间}}` `{{星期}}` `{{标题}}`). Anything else in braces stays as written.

use crate::model::{Document, Marks, RichText};

/// What a top-level templates folder may be called: what Quiet names it in each interface
/// language, and the usual English and Chinese names, matched without case.
pub const FOLDER_NAMES: &[&str] = &["模板", "Templates", "Template", "範本", "範本庫", "テンプレート", "템플릿", "Modèles", "Plantillas", "Şablonlar", "Mẫu", "القوالب"];

pub fn is_folder_name(name: &str) -> bool {
    let n = name.trim();
    FOLDER_NAMES.iter().any(|f| f.eq_ignore_ascii_case(n) || f.to_lowercase() == n.to_lowercase())
}

// `time::weekday`'s order: Monday first
const WEEKDAYS_ZH: [&str; 7] = ["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"];
const WEEKDAYS_EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// What one placeholder's inside (between the braces) becomes, or None to leave it.
fn value(inner: &str, title: &str, now: u64, zh: bool) -> Option<String> {
    let inner = inner.trim();
    // a full-width colon too: a file name keeps `:` as `：`, and Chinese input types it
    let (name, format) = match inner.split_once([':', '：']) { Some((n, f)) => (n.trim(), Some(f.trim())), None => (inner, None) };
    let date = |f: &str| crate::time::expand_date(f, now);
    Some(match (name.to_lowercase().as_str(), format) {
        ("date" | "日期", None) => date("YYYY-MM-DD"),
        ("time" | "时间", None) => date("HH:mm"),
        ("date" | "time" | "日期" | "时间", Some(f)) if !f.is_empty() => date(f),
        ("weekday" | "星期", None) => {
            let (y, m, d, _, _) = crate::time::civil(now);
            let w = crate::time::weekday(y, m, d) as usize % 7;
            (if zh || name == "星期" { WEEKDAYS_ZH[w] } else { WEEKDAYS_EN[w] }).to_string()
        }
        ("title" | "标题", None) => title.to_string(),
        _ => return None,
    })
}

/// Each placeholder of `s`: its byte range and what it becomes.
fn placeholders(s: &str, title: &str, now: u64, zh: bool) -> Vec<(std::ops::Range<usize>, String)> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(i) = s[at..].find("{{").map(|i| at + i) {
        let Some(j) = s[i + 2..].find("}}").map(|j| i + 2 + j) else { break };
        let inner = &s[i + 2..j];
        if inner.contains('{') || inner.contains('\n') || inner.len() > 64 { at = i + 2; continue }
        if let Some(v) = value(inner, title, now, zh) { out.push((i..j + 2, v)); }
        at = j + 2;
    }
    out
}

/// `s` with its placeholders filled.
pub fn fill(s: &str, title: &str, now: u64, zh: bool) -> String {
    let mut out = s.to_string();
    for (r, v) in placeholders(s, title, now, zh).into_iter().rev() { out.replace_range(r, &v); }
    out
}

/// `fill` for styled text: each value takes the style its placeholder began with.
pub fn fill_rich(t: &mut RichText, title: &str, now: u64, zh: bool) -> bool {
    let found = placeholders(&t.text, title, now, zh);
    for (r, v) in found.iter().rev() {
        let marks: Marks = t.spans().find(|(s, _)| s.contains(&r.start)).map(|(_, m)| m.clone()).unwrap_or_default();
        let mut ins = RichText::default();
        ins.push(v, marks);
        t.replace(r.clone(), &ins);
    }
    !found.is_empty()
}

/// A page made from a template: its title's placeholders, then its text's (`{{title}}` the title
/// as filled), table cells and children included. `zh`: weekdays in Chinese.
pub fn fill_doc(doc: &mut Document, now: u64, zh: bool) {
    fill_rich(&mut doc.title, "", now, zh);
    let title = doc.title.plain_text();
    doc.for_each_block_mut(|b| { fill_rich(&mut b.text, &title, now, zh); });
}

/// A name (a folder's, a file's) with its placeholders filled.
pub fn fill_name(name: &str, now: u64, zh: bool) -> String { fill(name, "", now, zh) }

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-11 09:05:07 local
    fn at() -> u64 { (crate::time::local_to_unix(2026, 12, 11, 9, 5) + 7) as u64 }

    #[test]
    fn placeholders_are_filled_and_others_left() {
        let s = "{{date}} {{time}} {{date:YYYY/MM}} {{ title }} {{weekday}} {{星期}} {{unknown}} {{date}";
        assert_eq!(fill(s, "周报", at(), false), "2026-12-11 09:05 2026/12 周报 Friday 星期五 {{unknown}} {{date}");
        assert_eq!(fill("{{日期}}·{{时间：HH时mm分}}", "", at(), true), "2026-12-11·09时05分");
        assert_eq!(fill("{{weekday}}", "", at(), true), "星期五");
    }

    #[test]
    fn styled_text_keeps_the_placeholders_style() {
        let mut t = RichText::default();
        t.push("Week of ", Marks::default());
        t.push("{{date}}", Marks { bold: true, ..Default::default() });
        t.push(" done", Marks::default());
        assert!(fill_rich(&mut t, "", at(), false));
        assert_eq!(t.text, "Week of 2026-12-11 done");
        let bold: Vec<String> = t.spans().filter(|(_, m)| m.bold).map(|(r, _)| t.text[r].to_string()).collect();
        assert_eq!(bold, vec!["2026-12-11"]);
    }

    #[test]
    fn the_title_is_filled_first_and_given_to_the_text() {
        let mut d = Document { title: RichText::plain("Standup {{date}}"), ..Default::default() };
        d.blocks.push(crate::model::Block::text("# {{title}}"));
        fill_doc(&mut d, at(), false);
        assert_eq!(d.title.text, "Standup 2026-12-11");
        assert_eq!(d.blocks.last().unwrap().text.text, "# Standup 2026-12-11");
    }

    #[test]
    fn templates_folders_are_known_by_name_in_any_language() {
        for n in ["模板", "templates", " Templates ", "テンプレート", "modèles"] { assert!(is_folder_name(n), "{n}"); }
        assert!(!is_folder_name("Notes"));
    }
}
