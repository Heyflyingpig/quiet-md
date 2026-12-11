//! Find on canvas (⌘F), after Excalidraw `components/SearchMenu.tsx` and
//! `actions/actionToggleSearchMenu.ts` @ 3a317b5; the matching, previews,
//! highlight boxes and the viewport rule are core's (`board::search`), the
//! highlight is drawn by `overlay` (`interactiveScene`'s `searchMatches`).
//!
//! - ⌘F opens the panel with the last query selected (upstream's
//!   `searchQueryAtom` lives as long as the editor), or, open, puts the keys
//!   back in its field, all selected. Typing searches the texts and frame
//!   names; the focus goes to the first match in view, and a match that
//!   isn't wholly in view (or is too small to read) is brought into it.
//! - ↓ / ↩ the next match, ↑ / ⇧↩ the one before (⇧↩ is ours), around the
//!   ends; a click on a row focuses it. The count reads "2 / 5 个结果".
//!   Esc (in the field or on the canvas) closes it; so does its ✕.
//! - The results: 画框 then 文本, each row a few words around the match, the
//!   query in bold. The scene changing while it is open searches again.
//! - The window's library search, opening a board for a hit in its text,
//!   opens this with the query and the first match focused (`find_on_open`).
//!
//! Looks: upstream's is a tab of the default sidebar; ours is a panel on the
//! right (`chrome::panel`: the popover's face) headed by the sidebar's tabs
//! (this and the library, `library::tabs`: one open at a time), a `Field`
//! with the search icon, ghost buttons, `MenuLabel` headings and `MenuItem` rows.
//! Differs: no 350 ms debounce; Esc doesn't first clear the field (upstream
//! closes too).

use super::BoardView;
use fdl_core::board::search::{SearchMatch, focus_viewport, handle_search, next_index, prev_index};
use super::size_helpers::{ViewTransform, is_element_in_viewport};
use crate::design::{self, Button, ButtonSize, MenuItem, MenuLabel, MenuSeparator};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use gpui::*;

/// The panel's width (upstream's sidebar is 302 + its padding).
pub(crate) const PANEL_W: f32 = 320.;

pub struct Search {
    pub(crate) field: Entity<TextField>,
    _sub: Subscription,
    pub(crate) items: Vec<SearchMatch>,
    /// `searchItemInFocusAtom` (-1: none in view when searched).
    pub(crate) focus: Option<isize>,
    /// The query and the scene state the items are for.
    searched: Option<(String, i64)>,
    /// The field takes the keys at the next render.
    grab: bool,
    scroll: ScrollHandle,
}

impl Search {
    fn query(&self, cx: &App) -> String { self.field.read(cx).text.trim().to_string() }
    /// The focused match.
    pub(crate) fn focused(&self) -> Option<&SearchMatch> { self.focus.and_then(|f| usize::try_from(f).ok()).and_then(|f| self.items.get(f)) }
}

/// ⌘F (`actionToggleSearchMenu`): opens the panel, or puts the keys back in its field.
pub fn toggle(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if let Some(s) = &mut me.search {
        s.grab = true;
        s.field.update(cx, |f, cx| f.select_all_text(cx));
        cx.notify();
        return;
    }
    let q = me.search_query.clone();
    open(me, &q, cx);
}

fn open(me: &mut BoardView, q: &str, cx: &mut Context<BoardView>) {
    me.menu = None;
    super::chrome::set_pop(None, cx);
    // the sidebar's other tab
    me.library = None;
    let field = cx.new(|cx| {
        let mut t = TextField::new(tr("在画布上查找文本…", "Find text on canvas..."), cx);
        t.size = 14.;
        t.line_height = 16.;
        t.placeholder_color = design::color::placeholder();
        t.set_text(q, cx);
        t.select_all_text(cx);
        t
    });
    let sub = cx.subscribe(&field, |me: &mut BoardView, _, ev: &TextFieldEvent, cx| {
        let n = me.search.as_ref().map_or(0, |s| s.items.len());
        match ev {
            TextFieldEvent::Changed => changed(me, cx),
            TextFieldEvent::Submit | TextFieldEvent::Down if n > 0 => step(me, true, cx),
            TextFieldEvent::ShiftSubmit | TextFieldEvent::Up if n > 0 => step(me, false, cx),
            TextFieldEvent::Cancel => close(me, cx),
            _ => {}
        }
    });
    me.search = Some(Search { field, _sub: sub, items: vec![], focus: None, searched: None, grab: true, scroll: ScrollHandle::new() });
    changed(me, cx);
}

/// Closes the panel (the highlights go); the keys go back to the board.
pub fn close(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.search.take().is_none() { return; }
    me.refocus = true;
    cx.notify();
}

/// The query typed (`onChange`): searched, the focus on the first match in view.
fn changed(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some(q) = me.search.as_ref().map(|s| s.query(cx)) else { return };
    me.search_query = me.search.as_ref().map(|s| s.field.read(cx).text.clone()).unwrap_or_default();
    let (items, focus) = run(me, &q);
    if let Some(s) = &mut me.search { s.items = items; s.focus = focus; s.searched = Some((q, me.scene.content_nonce())); }
    show_focused(me, cx);
    cx.notify();
}

/// The matches of `q` on the board, and the first one in view.
fn run(me: &BoardView, q: &str) -> (Vec<SearchMatch>, Option<isize>) {
    let c = me.canvas();
    let v = me.viewport();
    let t = ViewTransform { zoom: v.zoom, offset_left: 0., offset_top: 0., scroll_x: v.scroll_x, scroll_y: v.scroll_y };
    handle_search(me.scene.non_deleted_elements(), q, v.zoom, &*me.m, |e| is_element_in_viewport(e, c.width, c.height, &t, &me.scene))
}

/// The scene changed while open (`lastSceneNonceRef`): searched again, the focus kept.
pub(crate) fn follow_scene(me: &mut BoardView) {
    let Some(s) = &me.search else { return };
    let Some((q, nonce)) = s.searched.clone() else { return };
    if nonce == me.scene.content_nonce() { return; }
    let (items, _) = run(me, &q);
    let s = me.search.as_mut().unwrap();
    s.items = items;
    s.searched = Some((q, me.scene.content_nonce()));
}

/// ↓ / ↑: the next match or the one before, shown.
pub(crate) fn step(me: &mut BoardView, forward: bool, cx: &mut Context<BoardView>) {
    let Some(s) = &mut me.search else { return };
    s.focus = if forward { next_index(s.focus, s.items.len()) } else { prev_index(s.focus, s.items.len()) };
    show_focused(me, cx);
    cx.notify();
}

fn pick(me: &mut BoardView, i: usize, cx: &mut Context<BoardView>) {
    let Some(s) = &mut me.search else { return };
    s.focus = Some(i as isize);
    s.grab = true;
    show_focused(me, cx);
    cx.notify();
}

/// The room the chrome and the panel take from the canvas (upstream's `offsets: { ui: true }`).
fn offsets() -> super::viewport::Offsets {
    let mut o = super::FIT_OFFSETS;
    o.right += (PANEL_W + super::chrome::style::PADDING) as f64;
    o
}

/// The focused match brought into view (`SearchMenu`'s focus effect), and its row.
fn show_focused(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some(s) = &me.search else { return };
    let Some(m) = s.focused().cloned() else { return };
    let row = row_index(&s.items, s.focus.unwrap_or(0) as usize);
    s.scroll.scroll_to_item(row);
    let Some(e) = me.scene.get_non_deleted_element(&m.id) else { return };
    if let Some(v) = focus_viewport(e, &m, me.viewport(), me.canvas(), offsets()) { me.set_viewport(v, cx); }
}

/// A match's row among the list's children (the headings and the rule count).
fn row_index(items: &[SearchMatch], i: usize) -> usize {
    let frames = items.iter().filter(|m| m.frame).count();
    let texts = items.len() - frames;
    if i < frames { 1 + i } else { (if frames > 0 { frames + 1 + usize::from(texts > 0) } else { 0 }) + 1 + (i - frames) }
}

/// The library search opened this board for a hit in its text: the panel
/// with that query, its first match focused (once the canvas has its size).
pub fn find_on_open(me: &mut BoardView, q: &str, cx: &mut Context<BoardView>) {
    if !me.fitted { me.search_pending = Some(q.to_string()); return; }
    me.search = None;
    open(me, q.trim(), cx);
    if me.search.as_ref().is_some_and(|s| !s.items.is_empty()) {
        me.search.as_mut().unwrap().focus = Some(0);
        show_focused(me, cx);
    }
}

/// At each render: the field takes the keys when asked.
pub(crate) fn grab(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(s) = &mut me.search else { return };
    if !std::mem::take(&mut s.grab) { return; }
    let fh = s.field.read(cx).focus_handle(cx);
    window.focus(&fh, cx);
}

/// Upstream's `ListItem` text: "..." either side when there is more, the
/// query in bold; runs of spaces read as one (as HTML shows them).
fn preview(m: &SearchMatch, qlen: usize) -> (String, std::ops::Range<usize>) {
    let p = &m.preview;
    let c: Vec<char> = p.preview_text.chars().collect();
    let i = p.index_in_search_query.min(c.len());
    let j = (i + qlen).min(c.len());
    let squash = |s: String| { let mut o = String::new(); for ch in s.chars() { if !(ch.is_whitespace() && o.ends_with(' ')) { o.push(if ch.is_whitespace() { ' ' } else { ch }); } } o };
    let mut before = squash(format!("{}{}", if p.more_before { "..." } else { "" }, c[..i].iter().collect::<String>()));
    let hit = squash(c[i..j].iter().collect());
    let after = squash(format!("{}{}", c[j..].iter().collect::<String>(), if p.more_after { "..." } else { "" }));
    if before.ends_with(' ') && hit.starts_with(' ') { before.pop(); }
    let after = if (hit.ends_with(' ') || hit.is_empty() && before.ends_with(' ')) && after.starts_with(' ') { after[1..].to_string() } else { after };
    let r = before.len()..before.len() + hit.len();
    (format!("{before}{hit}{after}"), r)
}

/// The panel on the right: the title and ✕, the field, the count and its
/// arrows (or 无匹配项), the results.
pub(crate) fn panel(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let s = me.search.as_ref()?;
    let g = design::geo();
    let q = s.query(cx);
    let qlen = q.chars().count();
    let focused = s.field.read(cx).focus_handle(cx).is_focused(window);
    let muted = design::color::muted_foreground();
    let head = super::library::tabs(super::library::Tab::Search, cx);
    let field = design::Field::new("board-search-field").focused(focused).relative().children(crate::devtools::anchor_probe("board-search-field"))
        .child(design::icon("search", 16., muted)).child(div().flex_1().min_w_0().child(s.field.clone()));
    let n = s.items.len();
    let count = if n > 0 {
        let results = if n == 1 && crate::settings::lang() == crate::settings::Lang::En { "result" } else { tr("个结果", "results") };
        let text = match s.focus { Some(f) if f > -1 => format!("{} / {n} {results}", f + 1), _ => format!("{n} {results}") };
        let nav = |id: &'static str, icon: &'static str, fwd: bool| Button::ghost(id).sized(ButtonSize::Xs).icon(icon).on_click(cx.listener(move |me, _, _, cx| step(me, fwd, cx)));
        Some(div().flex().items_center().justify_between().text_size(px(g.text_xs)).text_color(muted).child(text)
            .child(div().flex().gap(px(2.)).child(nav("board-search-next", "excalidraw/collapse-down", true)).child(nav("board-search-prev", "excalidraw/collapse-up", false))).into_any_element())
    } else if !q.is_empty() && s.searched.is_some() {
        Some(div().py(px(16.)).flex().justify_center().text_color(muted).child(tr("无匹配项…", "No matches found...")).into_any_element())
    } else { None };
    // the results: frames, then texts (`MatchList`)
    let mut list = div().id("board-search-results").flex_1().min_h_0().overflow_y_scroll().track_scroll(&s.scroll).flex().flex_col().mx(px(-design::menu::PAD));
    let frames = s.items.iter().filter(|m| m.frame).count();
    let group = |list: Stateful<Div>, title: &'static str, icon: &'static str, from: usize, to: usize, cx: &mut Context<BoardView>| {
        let mut list = list.child(div().flex().items_center().gap(px(6.)).child(MenuLabel::new(title)).child(design::icon(icon, 14., muted)));
        for i in from..to {
            let (text, hit) = preview(&s.items[i], qlen);
            let styled = StyledText::new(text).with_highlights([(hit, HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() })]);
            list = list.child(MenuItem::new(("board-search-row", i)).selected(s.focus == Some(i as isize))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(styled))
                .on_click(cx.listener(move |me, _, _, cx| pick(me, i, cx))));
        }
        list
    };
    if frames > 0 {
        list = group(list, tr("画框", "Frames"), "excalidraw/frame", 0, frames, cx);
        if frames < n { list = list.child(MenuSeparator::new()); }
    }
    if frames < n { list = group(list, tr("文本", "Texts"), "excalidraw/text", frames, n, cx); }
    let top = super::chrome::style::TOP_PADDING + design::toolbar::TOOLBAR_H + 12.;
    let bottom = super::chrome::style::PADDING + design::toolbar::TOOLBAR_H + 12.;
    let body = super::chrome::panel("board-search").padded().w(px(PANEL_W)).h_full().flex().flex_col().gap(px(12.))
        .child(head).child(field).children(count).child(list);
    Some(div().absolute().top(px(top)).bottom(px(bottom)).right(px(super::chrome::style::PADDING)).child(body).into_any_element())
}

/// For `board-state`: open, the query, the matches, the focus.
#[cfg(feature = "devtools")]
pub(crate) fn state(me: &BoardView, cx: &App) -> String {
    match &me.search {
        None => "search=- matches=0 focus=-".into(),
        Some(s) => format!("search=[{}] matches={} focus={}", s.field.read(cx).text.replace(' ', "_"), s.items.len(), s.focus.map_or("-".into(), |f| f.to_string())),
    }
}
