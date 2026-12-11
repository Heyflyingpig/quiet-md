//! 设置 › 更新日志: every version's notes, newest first, and 回滚 to the two versions before this
//! one. The notes are compiled in (`assets/releases/<version>.md`, the 中文 and English halves of
//! the release's `dist/notes-<version>.md` with its date), so the page reads offline; a Chinese
//! interface reads the Chinese half, every other the English one.
//!
//! 回滚 stands first, a group of two rows. The look of the list follows a changelog's quiet form (shadcn's, Linear's): a version and its date as a
//! small heading, a muted outline badge on the current one, the points as a list. The newest
//! stands open (its notes are long: the two rollback rows stay in sight below it), the rest fold
//! to one line each and open on a click.

use std::collections::{HashMap, HashSet};

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::app::Workspace;
use crate::design::{color, Badge, Button, ButtonSize, Card, Pointer, Separator};
use crate::settings::tr;
use crate::theme;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One release: its version, date (yyyy-mm-dd, may be empty), the library layout it writes
/// (`store::FORMAT` at its tag; 0 when not given) and notes in the reader's language.
pub struct Release { pub version: &'static str, pub date: &'static str, pub format: u32, pub intro: Vec<&'static str>, pub items: Vec<Item> }

/// A point, the points under it, and the one line the update card shows for it (`card`, written
/// under the point as `<!-- card: … -->`: hidden on the page and on GitHub).
pub struct Item { pub text: &'static str, pub sub: Vec<&'static str>, pub card: Option<&'static str> }

/// `assets/releases/<version>.md`: front matter (`version`, `date`, `format`), then `## 中文` and `## English`.
/// Read line by line, so a checkout with CRLF endings reads the same.
fn parse(text: &'static str, zh: bool) -> Option<Release> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" { return None }
    let front: Vec<&str> = lines.by_ref().take_while(|l| l.trim_end() != "---").collect();
    let field = |k: &str| front.iter().find_map(|l| l.strip_prefix(k).and_then(|v| v.strip_prefix(':')).map(str::trim)).unwrap_or("");
    let version = field("version");
    if version.is_empty() { return None }
    let rest: Vec<&str> = lines.collect();
    let half = |head: &str| rest.iter().position(|l| l.trim_end() == head).map(|i| rest[i + 1..].iter().take_while(|l| !l.starts_with("## ")).copied().collect::<Vec<_>>());
    let section = if zh { half("## 中文").or_else(|| half("## English")) } else { half("## English").or_else(|| half("## 中文")) }?;
    let (mut intro, mut items) = (vec![], Vec::<Item>::new());
    for line in section {
        if let Some(c) = card_line(line) { if let Some(i) = items.last_mut() { i.card = Some(c) } }
        else if let Some(t) = line.strip_prefix("- ") { items.push(Item { text: t.trim(), sub: vec![], card: None }) }
        else if let Some(t) = line.trim_start().strip_prefix("- ").filter(|_| line.starts_with(' ')) {
            match items.last_mut() { Some(i) => i.sub.push(t.trim()), None => items.push(Item { text: t.trim(), sub: vec![], card: None }) }
        }
        else if !line.trim().is_empty() && items.is_empty() { intro.push(line.trim()) }
    }
    Some(Release { version, date: field("date"), format: field("format").parse().unwrap_or(0), intro, items })
}

/// `<!-- card: … -->`: a point's line on the update card.
fn card_line(line: &'static str) -> Option<&'static str> {
    line.trim().strip_prefix("<!--")?.strip_suffix("-->")?.trim().strip_prefix("card:").map(str::trim).filter(|c| !c.is_empty())
}

/// Every release up to this one, newest first: read once per language (the page drew every frame
/// it scrolled, and read all the notes again each time).
pub fn all() -> &'static [Release] {
    static READ: [std::sync::OnceLock<Vec<Release>>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let zh = matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw);
    READ[zh as usize].get_or_init(|| {
        let mut out: Vec<Release> = crate::assets::all()
            .filter(|(p, _)| p.starts_with("releases/") && p.ends_with(".md"))
            .filter_map(|(_, b)| std::str::from_utf8(b).ok().and_then(|t| parse(t, zh)))
            .filter(|r| !crate::update::newer(r.version, VERSION))
            .collect();
        out.sort_by(|a, b| if crate::update::newer(a.version, b.version) { std::cmp::Ordering::Less } else if crate::update::newer(b.version, a.version) { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal });
        out
    })
}

/// This version's notes, if they are there.
pub fn current() -> Option<&'static Release> { all().iter().find(|r| r.version == VERSION) }

/// Why `version` can't be gone back to, if it can't. A release opens a library only of its own
/// layout (`format` in its notes, `store::FORMAT` at its tag) or an older one: one in a newer
/// layout it would misread (an empty library, pins lost) or write over. A release whose layout
/// isn't known isn't offered either.
pub fn blocked(format: u32, library: u32) -> Option<&'static str> {
    if format == 0 { Some(tr("无法确认这个版本能否打开当前文档库", "Can't tell whether this version can open your library")) }
    else if format < library { Some(tr("这个版本无法打开当前文档库", "This version can't open your current library")) }
    else { None }
}

thread_local! {
    /// Releases opened by a click past the newest, and the newest if folded.
    static TOGGLED: std::cell::RefCell<HashSet<String>> = std::cell::RefCell::new(HashSet::new());
    /// Where each release's block was last laid out, by version: its top in the page's content and
    /// its height, with what the height depends on (open, language, text size, width).
    static PLACED: std::cell::RefCell<HashMap<&'static str, Placed>> = std::cell::RefCell::new(HashMap::new());
}

#[derive(Clone, Copy, PartialEq)]
struct Shape { open: bool, zh: bool, size: f32, width: f32 }

#[derive(Clone, Copy)]
struct Placed { shape: Shape, top: f32, height: f32 }

/// Space kept built above and below the page's view, so a fast flick doesn't show a gap.
const OVERDRAW: f32 = 800.;

/// Records where a release's block is laid out, in the page's content (`handle`, settings' scroll).
/// A stand-in (the block not built, its last height kept) checks it still may be: at another width
/// its height is stale, and moved into the view (what's above it changed) it would show as a gap.
/// Either way it's forgotten and the page drawn again, building the block.
fn place(version: &'static str, open: bool, zh: bool, size: f32, stand_in: bool, handle: &ScrollHandle) -> impl IntoElement {
    let handle = handle.clone();
    canvas(move |b, window, _| {
        let (area, offset) = (handle.bounds(), f32::from(handle.offset().y));
        let top = f32::from(b.top() - area.top()) - offset;
        let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
        if stand_in {
            let view = (-offset - OVERDRAW / 2., -offset + f32::from(area.size.height) + OVERDRAW / 2.);
            let stale = PLACED.with(|p| p.borrow().get(version).is_none_or(|p| p.shape.width != width));
            if stale || (top + height >= view.0 && top <= view.1) {
                PLACED.with(|p| p.borrow_mut().remove(version));
                window.refresh();
                return;
            }
            PLACED.with(|p| if let Some(p) = p.borrow_mut().get_mut(version) { p.top = top });
            return;
        }
        PLACED.with(|p| p.borrow_mut().insert(version, Placed { shape: Shape { open, zh, size, width }, top, height }));
    }, |_, _, _, _| {}).absolute().inset_0()
}

/// Words with `**bold**` and `` `code` `` marks, as one styled run.
pub(crate) fn rich(s: &str) -> StyledText {
    let (mut text, mut marks) = (String::new(), vec![]);
    let (mut bold, mut code) = (None::<usize>, None::<usize>);
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**") {
            match bold.take() { Some(at) => marks.push((at..text.len(), HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })), None => bold = Some(text.len()) }
            rest = r;
        } else if let Some(r) = rest.strip_prefix('`') {
            match code.take() { Some(at) => marks.push((at..text.len(), HighlightStyle { background_color: Some(color::muted()), ..Default::default() })), None => code = Some(text.len()) }
            rest = r;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    marks.sort_by_key(|(r, _)| r.start);
    StyledText::new(text).with_highlights(marks)
}

impl Workspace {
    /// 设置 › 更新日志: 回滚 (the two versions before this one) over the notes of every version.
    pub(crate) fn changelog_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let releases = all();
        let library = self.store.library_format();
        let busy = crate::update::rollback_state(cx);
        let size = theme::ui_font();
        // 回滚: one row each, the version and its date, the button or why not; offered where
        // an update is (not the web, not iOS)
        let back: Vec<AnyElement> = if cfg!(any(target_family = "wasm", target_os = "ios")) { vec![] } else {
            releases.iter().filter(|r| crate::update::newer(VERSION, r.version)).take(2).map(|r| {
                let desc = match blocked(r.format, library) {
                    Some(why) => why.into(),
                    None => tr("文档、文件夹和设置都会保留。", "Your documents, folders and settings stay.").into(),
                };
                crate::settings::row(crate::localized_format!("Quiet {}（{}）", "Quiet {} ({})", r.version, r.date), Some(desc), self.rollback_control(r.version, r.format, library, &busy, cx)).into_any_element()
            }).collect()
        };
        let mut card = Card::new("changelog").w_full().overflow_hidden();
        let n = releases.len();
        // Only the releases in and near the view are built; the rest stand as their last measured
        // height (the page redraws every frame it scrolls, and laying out every version's notes made
        // it stutter). One not measured yet, or whose shape changed, is built and measured.
        let zh = matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw);
        let scroll = &self.settings_scroll;
        let (from, to) = { let top = -f32::from(scroll.offset().y); (top - OVERDRAW, top + f32::from(scroll.bounds().size.height) + OVERDRAW) };
        for (i, r) in releases.iter().enumerate() {
            let v = r.version.to_string();
            let open = (i == 0) != TOGGLED.with(|t| t.borrow().contains(&v));
            let away = PLACED.with(|p| p.borrow().get(r.version).copied()).filter(|p| p.shape.open == open && p.shape.zh == zh && p.shape.size == size && (p.top + p.height < from || p.top > to));
            if let Some(p) = away {
                card = card.child(div().w_full().h(px(p.height)).relative().child(place(r.version, open, zh, size, true, scroll)));
                if i + 1 < n { card = card.child(Separator::new()); }
                continue;
            }
            let toggle = { let v = v.clone(); cx.listener(move |_, _: &ClickEvent, _, cx| { TOGGLED.with(|t| { let mut t = t.borrow_mut(); if !t.remove(&v) { t.insert(v.clone()); } }); cx.notify() }) };
            let head = div().id(SharedString::from(format!("release-{v}"))).w_full().flex().items_center().gap(px(8.)).cursor_control().on_click(toggle)
                .child(crate::ui::icon(if open { "chevron-down" } else { "chevron-right" }, 14., color::muted_foreground()))
                .child(div().text_size(px(size + 1.)).line_height(px(size + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(v.clone()))
                .when(!r.date.is_empty(), |d| d.child(div().text_size(px(size)).text_color(color::muted_foreground()).child(r.date)))
                .when(r.version == VERSION, |d| d.child(Badge::outline(tr("当前版本", "Current")).text_color(color::muted_foreground())));
            let body = open.then(|| {
                div().pl(px(22.)).pt(px(8.)).flex().flex_col().gap(px(6.)).text_size(px(size)).line_height(px(size + 8.)).text_color(color::foreground())
                    .children(r.intro.iter().map(|p| div().text_color(color::muted_foreground()).child(rich(p))))
                    .children(r.items.iter().map(|it| div().flex().flex_col().gap(px(4.))
                        .child(div().flex().gap(px(8.)).child(div().flex_none().text_color(color::muted_foreground()).child("•")).child(div().flex_1().min_w_0().child(rich(it.text))))
                        .children(it.sub.iter().map(|s| div().pl(px(16.)).flex().gap(px(8.)).child(div().flex_none().text_color(color::muted_foreground()).child("–")).child(div().flex_1().min_w_0().text_color(color::muted_foreground()).child(rich(s)))))))
            });
            card = card.child(div().w_full().px(px(16.)).py(px(12.)).flex().flex_col().relative().child(head).children(body).child(place(r.version, open, zh, size, false, scroll)));
            if i + 1 < n { card = card.child(Separator::new()); }
        }
        let g = crate::design::geo();
        div().w_full().flex().flex_col().gap(px(g.section_gap))
            .when(!back.is_empty(), |d| d.child(crate::settings::group("group-rollback", Some(tr("回滚到旧版本", "Roll back")), back)
                .when_some(busy.error.clone(), |d, e| d.child(div().px(px(4.)).text_size(px(theme::ui_font_small())).text_color(color::destructive()).child(e)))))
            .child(div().w_full().flex().flex_col().gap(px(g.label_gap)).child(crate::settings::caption(tr("所有版本", "All versions"))).child(card))
            .into_any_element()
    }

    /// 回滚 for `version`: the button, its progress while the package comes down, off when the
    /// version can't open this library; a copy that can't replace itself gets the version's page.
    fn rollback_control(&self, version: &'static str, format: u32, library: u32, busy: &crate::update::RollbackState, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!("rollback-{version}"));
        if busy.version.as_deref() == Some(version) {
            return div().text_size(px(theme::ui_font_small())).text_color(color::muted_foreground())
                .child(crate::localized_format!("正在下载 {}…", "Downloading {}…", version)).into_any_element();
        }
        if !crate::update::can_replace_itself() {
            let url = format!("https://github.com/s1dashu/quiet-md/releases/tag/v{version}");
            return Button::outline(id).sized(ButtonSize::Sm).label(tr("下载此版本", "Download this version"))
                .on_click(move |_, _, cx| { crate::editor::open_link(cx, &url); }).into_any_element();
        }
        let off = blocked(format, library).is_some() || busy.version.is_some();
        Button::outline(id.clone()).sized(ButtonSize::Sm).label(tr("回滚", "Roll back")).disabled(off)
            .relative().children(crate::devtools::anchor_probe(id))
            .when(!off, |b| b.on_click(cx.listener(move |w, _, _, cx| { w.confirm = Some(crate::app::Confirm::Rollback(version.to_string())); cx.notify() })))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{blocked, parse, Release};

    #[test]
    fn every_release_note_reads_in_both_languages() {
        for zh in [true, false] {
            let rs = all_with(zh);
            assert!(rs.len() >= 10, "{}", rs.len());
            for r in &rs {
                assert!(!r.items.is_empty(), "{} has no points", r.version);
                assert!(r.date.len() == 10, "{} has no date", r.version);
                assert!(r.format > 0, "{} has no library format", r.version);
            }
        }
    }

    fn all_with(zh: bool) -> Vec<Release> {
        crate::assets::all().filter(|(p, _)| p.starts_with("releases/")).filter_map(|(_, b)| parse(std::str::from_utf8(b).unwrap(), zh)).collect()
    }

    #[test]
    fn notes_parse_points_and_sub_points() {
        let t: &'static str = "---\nversion: 9.9.9\ndate: 2026-12-10\n---\n\n## 中文\n\n引言\n\n- **甲**：一\n  <!-- card: 甲的一句 -->\n  - 子\n- 乙\n\n## English\n\nIntro\n\n- **A**: one\n";
        let r = parse(t, true).unwrap();
        assert_eq!((r.version, r.date, r.intro.len(), r.items.len(), r.items[0].sub.len()), ("9.9.9", "2026-12-10", 1, 2, 1));
        assert_eq!((r.items[0].card, r.items[1].card), (Some("甲的一句"), None));
        let r = parse(t, false).unwrap();
        assert_eq!((r.intro[0], r.items.len()), ("Intro", 1));
        // a Windows checkout with CRLF endings reads the same
        let crlf: &'static str = Box::leak(t.replace('\n', "\r\n").into_boxed_str());
        let w = parse(crlf, true).unwrap();
        assert_eq!((w.version, w.date, w.intro, w.items.len(), w.items[0].text, w.items[0].sub.clone()), ("9.9.9", "2026-12-10", vec!["引言"], 2, "**甲**：一", vec!["子"]));
    }

    #[test]
    fn a_library_newer_than_the_release_blocks_it() {
        assert!(blocked(6, 6).is_none());
        assert!(blocked(6, 5).is_none());
        assert!(blocked(6, 7).is_some());
        assert!(blocked(0, 6).is_some());
    }

    #[test]
    fn this_release_has_notes_in_its_own_format() {
        let here = all_with(false).into_iter().find(|r| r.version == env!("CARGO_PKG_VERSION"));
        let here = here.expect("assets/releases has no notes for this version (scripts/release-notes.py)");
        assert_eq!(here.format, crate::store::FORMAT);
        // the update card shows each point by its one line: written in both languages (dist/notes-<version>.md)
        for zh in [true, false] {
            let here = all_with(zh).into_iter().find(|r| r.version == env!("CARGO_PKG_VERSION")).unwrap();
            for i in here.items.iter().filter(|i| !crate::changelog::catch_all(i.text)) {
                assert!(i.card.is_some(), "{} ({}): `{}` has no `<!-- card: … -->` line for the update card", here.version, if zh { "中文" } else { "English" }, i.text);
            }
        }
    }
}
