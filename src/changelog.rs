//! After an update, a quiet card at the foot of the sidebar lists what this
//! version changed, once: the first points of its notes in 设置 › 更新日志
//! (`releases`, compiled in from assets/releases, no network), each its bold
//! lead and one line, and 查看完整更新日志 opening that page. A new library (first launch)
//! never sees it.
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::prelude::*;
use gpui::{div, linear_color_stop, linear_gradient, px, relative, AnyElement, ClickEvent, FontWeight, ScrollHandle, Window, App};

use crate::design::{Button, ButtonSize, Card};
use crate::theme::Theme;

const VERSION: &str = env!("CARGO_PKG_VERSION");

static PENDING: AtomicBool = AtomicBool::new(false);
/// The library just moved to real folders: (documents, folders), until the card is closed.
static MIGRATED: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);

/// The library was moved to real folders this launch: say so on the card.
pub fn migrated(r: &crate::store::MigrationReport) { *MIGRATED.lock().unwrap() = Some((r.docs, r.folders)); }

/// The card shows at most this many points, the first in the notes (they are written most
/// felt first: new features and the fixes most asked for); the rest wait on 查看完整更新日志.
const SHOWN: usize = 6;

/// This version's points, in the reader's language: each its bold lead and one line.
fn notes() -> Option<Vec<Point>> {
    crate::releases::current().map(|r| r.items.iter().filter_map(point).take(SHOWN).collect()).filter(|v: &Vec<_>| !v.is_empty())
}

/// A catch-all heading (其他 / Also) says nothing on its own: the page has its points.
pub(crate) fn catch_all(text: &str) -> bool {
    matches!(lead(text).map(|(l, _)| l), Some("其他" | "其它" | "Also" | "Other" | "Others"))
}

/// `**lead**：rest` → (lead, rest), the colon gone from either side.
fn lead(text: &str) -> Option<(&str, &str)> {
    let (l, rest) = text.strip_prefix("**")?.split_once("**")?;
    Some((l.trim_end_matches([':', '：']), rest.trim_start_matches([':', '：']).trim()))
}

/// A point on the card: its bold lead with its colon (none for a point without one) and one line.
#[derive(Debug, PartialEq)]
struct Point { lead: String, line: &'static str }

/// The line is the one written for the card (`<!-- card: … -->`) or, in older notes, the first
/// clause of what the point says (or of its first sub-point).
fn point(i: &crate::releases::Item) -> Option<Point> {
    if catch_all(i.text) { return None }
    let Some((l, rest)) = lead(i.text) else { return Some(Point { lead: String::new(), line: clause(i.text) }) };
    let line = i.card.unwrap_or_else(|| clause(if rest.is_empty() { i.sub.first().copied().unwrap_or("") } else { rest }));
    let zh = i.text.contains('：') || l.chars().any(|c| c > '\u{2e80}');
    Some(Point { lead: if line.is_empty() { l.into() } else if zh { format!("{l}：") } else { format!("{l}:") }, line })
}

/// What a point says up to its first pause: a comma, semicolon, colon or full stop.
fn clause(s: &'static str) -> &'static str {
    let end = s.char_indices().find(|&(i, c)| matches!(c, '，' | '；' | '：' | '。' | ',' | ';') || (matches!(c, ':' | '.') && s[i + 1..].starts_with(' '))).map_or(s.len(), |(i, _)| i);
    s[..end].trim_end_matches(['.', '。']).trim()
}

/// At launch, once preferences and themes are loaded: a library that existed
/// before this launch and was last opened by an older version gets the card.
/// Records this version either way, so it shows only once.
pub fn startup(existed: bool) {
    let mut p = crate::settings::prefs();
    if p.seen_version == VERSION { return }
    let upgraded = existed && (p.seen_version.is_empty() || crate::update::newer(VERSION, &p.seen_version));
    PENDING.store(upgraded && notes().is_some(), Ordering::Relaxed);
    p.seen_version = VERSION.into();
    if let Err(e) = crate::settings::save(&p) { log::warn!("changelog: {e:#}"); }
}

/// The card, while it has not been closed: this version's notes, and the
/// move to real folders when it happened this launch.
pub fn card(on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, on_more: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Option<AnyElement> {
    // the site's live demo is not an update anyone installed
    if cfg!(target_family = "wasm") { return None }
    let notes = notes().filter(|_| PENDING.load(Ordering::Relaxed));
    let moved = *MIGRATED.lock().unwrap();
    if notes.is_none() && moved.is_none() { return None }
    let title: String = if notes.is_some() { crate::localized_format!("已更新到 {}", "Updated to {}", VERSION) } else { crate::settings::tr("文档库已改为真实文件夹", "Your library now uses real folders").into() };
    // the notes are the card's body: in the dark `muted-foreground` (#a3a3a3, about 6:1 on the card)
    // rather than the caption grey, which sank to 3.7:1 there
    let body = if crate::theme::dark() { crate::design::color::muted_foreground() } else { Theme::text_caption() };
    let line = |text: gpui::StyledText| div().w_full().min_w_0().flex().gap(px(6.)).text_size(px(12.)).line_height(px(18.)).text_color(body)
        .child(div().flex_none().child("·")).child(div().flex_1().min_w_0().child(text));
    // A note is one line: its lead whole, then its line cut with an ellipsis rather than wrapped. Apart,
    // as the cut is measured in one face: with the bold lead in the same run it came out short and
    // the line was clipped mid-character instead.
    let note = |p: Point| div().w_full().min_w_0().flex().gap(px(6.)).text_size(px(12.)).line_height(px(18.)).text_color(body)
        .child(div().flex_none().child("·"))
        .child(div().flex_1().min_w_0().flex()
            // a word space's worth after the colon (the UI face draws ：narrow, without its own)
            .when(!p.lead.is_empty(), |d| d.child(div().flex_none().font_weight(FontWeight::SEMIBOLD).mr(px(3.5)).child(p.lead)))
            .child(div().flex_1().min_w_0().truncate().child(crate::releases::rich(p.line))));
    // Padding, not margin: the scroll area's extent leaves a child's margin
    // out, so scrolled to the end the last line lost its bottom 6pt.
    let mut list = div().pt(px(6.)).w_full().min_w_0().flex().flex_col().gap(px(4.));
    if let Some((docs, folders)) = moved {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let lang = crate::settings::lang();
        let text = if cfg!(target_os = "macos") {
            crate::settings::localized(lang, "文档库改为真实文件夹：访达里看到的就是侧栏，文件以标题命名（{docs} 篇文档、{folders} 个文件夹）",
                || format!("文档库改为真实文件夹：访达里看到的就是侧栏，文件以标题命名（{docs} 篇文档、{folders} 个文件夹）"),
                || format!("The library now uses real folders: Finder shows what the sidebar shows, files named by title ({docs} document{}, {folders} folder{})", s(docs), s(folders)))
        } else if cfg!(target_os = "windows") {
            crate::settings::localized(lang, "文档库改为真实文件夹：文件资源管理器里看到的就是侧栏，文件以标题命名（{docs} 篇文档、{folders} 个文件夹）",
                || format!("文档库改为真实文件夹：文件资源管理器里看到的就是侧栏，文件以标题命名（{docs} 篇文档、{folders} 个文件夹）"),
                || format!("The library now uses real folders: File Explorer shows what the sidebar shows, files named by title ({docs} document{}, {folders} folder{})", s(docs), s(folders)))
        } else {
            crate::settings::localized(lang, "文档库改为真实文件夹：文件管理器里看到的就是侧栏，文件以标题命名（{docs} 篇文档、{folders} 个文件夹）",
                || format!("文档库改为真实文件夹：文件管理器里看到的就是侧栏，文件以标题命名（{docs} 篇文档、{folders} 个文件夹）"),
                || format!("The library now uses real folders: your file manager shows what the sidebar shows, files named by title ({docs} document{}, {folders} folder{})", s(docs), s(folders)))
        };
        list = list.child(line(gpui::StyledText::new(text)));
    }
    let more_link = notes.is_some();
    for p in notes.unwrap_or_default() { list = list.child(note(p)); }
    // The list's scroll position, kept between frames: the fade below shows while more is under it.
    thread_local! { static SCROLL: ScrollHandle = ScrollHandle::new(); }
    let scroll = SCROLL.with(|h| h.clone());
    let more = scroll.max_offset().y > px(0.5) && scroll.offset().y > -scroll.max_offset().y + px(0.5);
    let face = crate::design::color::card();
    // A card; at most half the sidebar, a longer list scrolls inside it.
    Some(Card::new("changelog").flex_none().max_h(relative(0.5)).min_w_0().overflow_hidden().mx(px(crate::sidebar::SB_X - 4.)).mb(px(2.)).pl(px(12.)).pr(px(6.)).pt(px(8.)).pb(px(10.))
        .child(div().flex_none().w_full().min_w_0().flex().items_center().justify_between()
            .child(div().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(Button::ghost("changelog-close").icon("x").sized(ButtonSize::Xs)
                .on_click(move |e, w, cx| { PENDING.store(false, Ordering::Relaxed); *MIGRATED.lock().unwrap() = None; on_close(e, w, cx); })))
        .child(div().relative().flex_1().min_h_0().flex().flex_col()
            .child(crate::design::scroll::make_room(div().id("changelog-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll), "changelog-list", 0.).child(list).child(crate::design::scroll::bar("changelog-list", &scroll, 0.)))
            // A line cut by the card's bottom edge fades out instead; gone once the list is at its end.
            .when(more, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(px(24.))
                .bg(linear_gradient(180., linear_color_stop(face.opacity(0.), 0.), linear_color_stop(face, 1.))))))
        .when(more_link, |c| c.child(div().flex_none().pt(px(6.)).child(Button::link("changelog-more").label(crate::settings::tr("查看完整更新日志", "See the full changelog")).sized(ButtonSize::Xs)
            .relative().children(crate::devtools::anchor_probe("changelog-more"))
            .on_click(move |e, w, cx| { PENDING.store(false, Ordering::Relaxed); on_more(e, w, cx); }))))
        .into_any_element())
}

#[cfg(test)]
mod tests {
    use crate::releases::Item;
    fn shown(text: &'static str, sub: Vec<&'static str>, card: Option<&'static str>) -> Option<String> {
        super::point(&Item { text, sub, card }).map(|p| format!("{}|{}", p.lead, p.line))
    }

    #[test]
    fn a_point_shows_its_lead_and_one_line() {
        // the line written for the card first
        assert_eq!(shown("**云同步**：", vec!["大的文档库开启加密不再显示「连不上云端」，也不会从头再来"], Some("大库开启加密不再断开重来")).unwrap(), "云同步：|大库开启加密不再断开重来");
        // older notes: the first clause of the point, or of its first sub-point
        assert_eq!(shown("**画板**：图形的尺寸异常时，不再卡住。", vec![], None).unwrap(), "画板：|图形的尺寸异常时");
        assert_eq!(shown("**云同步**：", vec!["大的文档库开启加密不再显示「连不上云端」，也不会从头再来"], None).unwrap(), "云同步：|大的文档库开启加密不再显示「连不上云端」");
        assert_eq!(shown("**Cloud sync**:", vec!["Turning on encryption no longer starts over, as it did."], None).unwrap(), "Cloud sync:|Turning on encryption no longer starts over");
        assert_eq!(shown("**Tables**: the blue \"+\" shows only on the edge. Then more.", vec![], None).unwrap(), "Tables:|the blue \"+\" shows only on the edge");
        assert_eq!(shown("plain point, more", vec![], None).unwrap(), "|plain point");
        assert!(shown("**其他**：", vec!["一"], None).is_none());
        assert!(shown("**Also**:", vec!["one"], None).is_none());
    }
}
