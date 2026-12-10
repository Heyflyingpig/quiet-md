//! After an update, a quiet card at the foot of the sidebar lists what this
//! version changed, once: each point of its notes in 设置 › 更新日志
//! (`releases`, compiled in from assets/releases, no network) by its bold
//! lead, and 查看完整更新日志 opening that page. A new library (first launch)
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

/// This version's points, in the reader's language: each by its bold lead (`**…**`), else whole.
fn notes() -> Option<Vec<&'static str>> {
    // a catch-all heading (其他 / Also) says nothing on its own: the page has its points
    crate::releases::current().map(|r| r.items.into_iter().map(|i| lead(i.text)).filter(|l| !matches!(*l, "其他" | "其它" | "Also" | "Other" | "Others")).collect()).filter(|v: &Vec<_>| !v.is_empty())
}

fn lead(text: &'static str) -> &'static str {
    text.strip_prefix("**").and_then(|t| t.split_once("**")).map(|(l, _)| l.trim_end_matches([':', '：'])).unwrap_or(text)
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
    for text in notes.unwrap_or_default() { list = list.child(line(crate::releases::rich(text))); }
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
    #[test]
    fn a_point_shows_by_its_bold_lead() {
        assert_eq!(super::lead("**A simpler Settings › Sync**:"), "A simpler Settings › Sync");
        assert_eq!(super::lead("**冲突能找到、能集中处理**：文件夹显示"), "冲突能找到、能集中处理");
        assert_eq!(super::lead("plain point"), "plain point");
    }
}
