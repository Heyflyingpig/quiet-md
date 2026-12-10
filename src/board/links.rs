//! Element links, after Excalidraw `components/hyperlink/Hyperlink.tsx`,
//! `actions/actionLink.tsx`, `actions/actionElementLink.ts`,
//! `components/ElementLinkDialog.tsx`, `renderer/staticScene.ts`'s
//! `renderLinkIcon` and `App.tsx`'s link hover and click
//! (`getElementLinkAtPosition`, `handleElementLinkClick`,
//! `applyElementLinkHoverAffordance`) @ 3a317b5; the geometry and the link
//! format are core's (`hyperlink`, `element_link`).
//!
//! - The icon: drawn at an unselected linked element's top right corner, on
//!   the canvas color, `#1971c2` (dark: through the canvas filter); an arrow
//!   for a link to an element, else the external-link glyph. Upstream draws it
//!   after each element (a later element may cover it); ours are drawn over
//!   the scene, so they always show. Thumbnails and exports leave them out, as
//!   upstream's exports do.
//! - Hovering it: the pointer, and after a moment a tooltip with the link
//!   (`前往目标元素` for a link to an element). Clicking it (press and release
//!   on it, not dragged): the link opens. A link to an element of this board
//!   goes there (fits it in view, no closer than 100%, and selects it); one to
//!   another board or document, or another `quietmd://` link, goes to the
//!   window (`BoardEvent::OpenLink`); a relative one too (the document's file
//!   is what it is relative to); anything else opens in the browser picked in
//!   设置 (web pages and mail only, as the editor's links).
//! - The popup (`showHyperlinkPopup`): over a lone selected element with a
//!   link, when it gets selected or hovered; it hides 500 ms after the pointer
//!   leaves the element and the room up to the popup. Viewing: the link (a
//!   link button opening it), 编辑, 链接到对象, 删除; editing (⌘K, 编辑): a
//!   field, ↩ or Esc saves (normalized, empty removes it), as does the popup
//!   going away. Looks: a `design::Toolbar` 380 wide, a `Field`, ghost buttons.
//! - 链接到对象 (`ElementLinkDialog`): a panel over the top of the canvas;
//!   clicking an element (or a group) puts its link in the field, 确定 sets
//!   it on the element the dialog was opened for, 取消 / Esc leaves it.
//! - 复制此对象的链接: the selection's link (an element, or the group it
//!   all is in) on the clipboard.
//!
//! - An embed's link (`handleSubmit`'s embeddable branch, core
//!   `embeddable::action_set_embed_link`): one that can't embed is set with a
//!   toast, one that can sizes a video to its aspect ratio; no 删除.
//!
//! Not here: view mode (we have none: `view_mode` is false throughout), touch.

use super::actions::action_set_link;
use super::bounds::{get_common_bounds, get_element_absolute_coords};
use super::element_link::*;
use super::hyperlink::*;
use super::types::Element;
use super::utils::normalize_link;
use super::viewport::{Fit, FitOpts, zoom_to_fit_bounds};
use super::{BoardEvent, BoardView};
use crate::design::{self, Button, ButtonSize};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use gpui::*;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

/// Where the open board is in the library, asked when a link is made or followed
/// (the editor knows: `editor::board`).
pub type PlaceFn = Rc<dyn Fn(&App) -> Option<BoardPlace>>;

/// The board's link state (upstream's `showHyperlinkPopup`, `hitLinkElement`,
/// the `elementLinkSelector` dialog).
#[derive(Default)]
pub struct Links {
    /// The popup and the element it is for.
    pub(crate) popup: Option<(String, LinkPopup)>,
    /// The popup's field while editing, and the element it edits.
    field: Option<(String, Entity<TextField>, Subscription)>,
    /// `hitLinkElement`: the element whose icon the pointer is over.
    pub(crate) hover: Option<String>,
    /// A press on an icon: the element, where (window px).
    press: Option<(String, Point<Pixels>)>,
    /// The popup hiding once the pointer has been away a while.
    hide: Option<Task<()>>,
    pub(crate) place: Option<PlaceFn>,
    pub(crate) dialog: Option<LinkDialog>,
    /// An element to show once the canvas has its size (a link followed into a board being opened).
    pub(crate) pending: Option<String>,
    /// The selection the popup last followed.
    sel: BTreeSet<String>,
    /// The ids of the elements with a link, for the scene state they were found in.
    linked: RefCell<Option<((Option<i64>, usize), Rc<Vec<String>>)>>,
    /// The last link opened (scripted checks: `board-state`).
    pub(crate) opened: Option<String>,
}

/// `ElementLinkDialog`: the element whose link it sets, the field, whether it was typed in.
pub struct LinkDialog {
    pub(crate) source: String,
    field: Entity<TextField>,
    original: Option<String>,
    edited: bool,
    _sub: Subscription,
}

fn has_link(e: &Element) -> bool { e.link.as_deref().is_some_and(|l| !l.is_empty()) }

/// The elements with links (cached by scene state: scans are per change, not per frame).
fn linked(me: &BoardView) -> Rc<Vec<String>> {
    let key = (me.scene.scene_nonce(), me.scene.elements_including_deleted().len());
    let mut c = me.links.linked.borrow_mut();
    if let Some((k, v)) = c.as_ref() && *k == key { return v.clone(); }
    let v = Rc::new(me.scene.non_deleted_elements().filter(|e| has_link(e)).map(|e| e.id.clone()).collect::<Vec<_>>());
    *c = Some((key, v.clone()));
    v
}

/// Whether `url` leads to an element here: one of ours (its id is here), or
/// a web `?element=` link whose element is here.
fn element_target(me: &BoardView, url: &str) -> Option<ElementLink> {
    let l = parse_element_link(url)?;
    match &l {
        ElementLink::Board { .. } => Some(l),
        ElementLink::Web(id) => (!get_elements_from_id(me.scene.elements_including_deleted(), id).is_empty()).then_some(l),
    }
}

// ---- the icons

pub(crate) struct Icon { rect: Bounds<Pixels>, angle: f32, element: bool, opacity: f32 }

/// `renderLinkIcon` for each unselected element with a link that shows (`dim`: the faded ones).
pub(crate) fn icons(me: &BoardView, dim: &rustc_hash::FxHashMap<String, f32>) -> Vec<Icon> {
    let ids = linked(me);
    if ids.is_empty() { return vec![]; }
    let (view, clip) = (me.view(), me.bounds.get());
    ids.iter().filter_map(|id| {
        let e = me.scene.get_non_deleted_element(id)?;
        if me.app.selected_element_ids.contains(id) { return None; }
        let fade = dim.get(id).copied().unwrap_or(1.);
        if fade <= 0. { return None; }
        let [x1, y1, x2, y2, ..] = get_element_absolute_coords(e, &me.scene, false);
        let [x, y, w, h] = get_link_handle_from_coords([x1, y1, x2, y2], e.angle, me.app.zoom);
        let rect = view.rect([x, y, x + w, y + h]);
        if !rect.intersects(&clip) { return None; }
        let element = e.link.as_deref().is_some_and(|l| element_target(me, l).is_some());
        Some(Icon { rect, angle: e.angle as f32, element, opacity: (e.opacity / 100.) as f32 * fade })
    }).collect()
}

/// Paints the icons: the canvas color under the glyph, both turned with the element.
pub(crate) fn paint_icons(icons: &[Icon], canvas: Hsla, window: &mut Window, cx: &mut App) {
    let blue = super::render::color(super::color::color_or_black("#1971c2"), 1.);
    let s = window.scale_factor();
    for i in icons {
        let c = i.rect.center();
        let (sin, cos) = i.angle.sin_cos();
        let (hw, hh) = (i.rect.size.width / 2., i.rect.size.height / 2.);
        let corner = |dx: Pixels, dy: Pixels| point(c.x + dx * cos - dy * sin, c.y + dx * sin + dy * cos);
        let mut pb = PathBuilder::fill();
        pb.move_to(corner(-hw, -hh));
        for p in [corner(hw, -hh), corner(hw, hh), corner(-hw, hh)] { pb.line_to(p); }
        pb.close();
        if let Ok(path) = pb.build() { window.paint_path(path, canvas.opacity(i.opacity)); }
        let m = TransformationMatrix::unit().translate(c.scale(s)).rotate(radians(i.angle)).translate(point(-c.x, -c.y).scale(s));
        let svg = if i.element { "icons/excalidraw/link-element.svg" } else { "icons/excalidraw/link-external.svg" };
        let _ = window.paint_svg(i.rect, svg.into(), None, m, blue.opacity(i.opacity), cx);
    }
}

// ---- hover, press, release

/// The top-most link whose icon `p` hits, not under the element hit there.
fn link_at(me: &BoardView, p: [f64; 2], hit: Option<&Element>) -> Option<String> {
    let ids = linked(me);
    let mut els: Vec<&Element> = ids.iter().filter_map(|id| me.scene.get_non_deleted_element(id)).collect();
    if let Some(h) = hit && !els.iter().any(|e| e.id == h.id) { els.push(h); }
    els.sort_by_key(|e| me.scene.get_element_index(&e.id));
    get_element_link_at_position(&els, &me.scene, &me.app, p, hit, false).map(|e| e.id.clone())
}

/// The selection tool's hover (`handleCanvasPointerMove`, before the move
/// cursors): over an icon, the pointer (and its tooltip); over a selected
/// element with a link, its popup; the popup hides once the pointer is away.
pub(crate) fn hover(me: &mut BoardView, p: [f64; 2], cx: &mut Context<BoardView>) -> Option<CursorStyle> {
    auto_hide(me, cx);
    if linked(me).is_empty() {
        if me.links.hover.take().is_some() { cx.notify(); }
        return None;
    }
    let hit = me.element_at(p, false, true).cloned();
    let found = link_at(me, p, hit.as_ref());
    if found != me.links.hover { me.links.hover = found.clone(); cx.notify(); }
    if found.is_some() { return Some(CursorStyle::PointingHand); }
    if let Some(h) = hit.filter(|h| !h.locked && has_link(h) && me.app.selected_element_ids.contains(&h.id))
        && me.menu.is_none() && me.links.popup.is_none() && me.app.selected_element_ids.len() == 1 {
        set_popup(me, Some((h.id.clone(), LinkPopup::Info)), cx);
    }
    None
}

/// The popup's auto-hide (`Hyperlink`'s pointer-move listener): away from the
/// element and the popup for `AUTO_HIDE_TIMEOUT`.
fn auto_hide(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let away = |me: &BoardView| {
        let Some((id, LinkPopup::Info)) = &me.links.popup else { return false };
        let Some(e) = me.scene.get_non_deleted_element(id) else { return true };
        should_hide_link_popup(e, &me.scene, me.viewport(), me.canvas(), [f32::from(me.pointer.x) as f64, f32::from(me.pointer.y) as f64])
    };
    if !away(me) { me.links.hide = None; return; }
    if me.links.hide.is_some() { return; }
    me.links.hide = Some(cx.spawn(async move |board, cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(AUTO_HIDE_TIMEOUT)).await;
        let _ = board.update(cx, |me, cx| {
            me.links.hide = None;
            if away(me) { set_popup(me, None, cx); }
        });
    }));
}

/// A press with the selection tool on an icon (`handleSelectionOnPointerDown`
/// returns there): no selection starts; the release may open the link.
pub(crate) fn press(me: &mut BoardView, p: [f64; 2]) -> bool {
    if linked(me).is_empty() { return false; }
    let hit = me.element_at(p, false, true).cloned();
    let Some(id) = link_at(me, p, hit.as_ref()) else { return false };
    me.links.press = Some((id, me.pointer));
    true
}

/// The release after `press` (`handleElementLinkClick`): pressed and
/// released on the icon, not dragged: the link opens.
pub(crate) fn release(me: &mut BoardView, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<BoardView>) -> bool {
    let Some((id, from)) = me.links.press.take() else { return false };
    let d = pos - from;
    if (f32::from(d.x).hypot(f32::from(d.y)) as f64) > super::consts::DRAGGING_THRESHOLD { return true; }
    let Some(e) = me.scene.get_non_deleted_element(&id).cloned() else { return true };
    let on = |q: Point<Pixels>| is_point_hitting_link(&e, &me.scene, &me.app, me.scene_point(q), false, false);
    if on(from) && on(pos) {
        me.links.hover = None;
        if let Some(l) = e.link.clone() { open(me, &l, window, cx); }
    }
    cx.notify();
    true
}

// ---- opening and going to elements

/// Opens a link of the board (`handleElementLinkClick` with excalidraw.com's
/// `onLinkOpen`): see the module's notes.
pub(crate) fn open(me: &mut BoardView, raw: &str, _: &mut Window, cx: &mut Context<BoardView>) {
    let url = normalize_link(raw);
    if url.is_empty() || url == "about:blank" { return; }
    me.links.opened = Some(url.clone());
    match element_target(me, &url) {
        Some(ElementLink::Web(id)) => { go_to(me, &id, cx); return; }
        Some(ElementLink::Board { place, element }) => {
            let here = me.links.place.as_ref().and_then(|f| f(cx));
            if here.is_some_and(|h| h.doc == place.doc) && !get_elements_from_id(me.scene.elements_including_deleted(), &element).is_empty() {
                go_to(me, &element, cx);
            } else {
                cx.emit(BoardEvent::OpenLink(url));
            }
            return;
        }
        None => {}
    }
    let scheme = url.split_once(':').map(|s| s.0.to_ascii_lowercase());
    if scheme.as_deref() == Some(fdl_core::app_url::SCHEME) || fdl_core::paste::relative_link(&url) && !url.starts_with("www.") {
        cx.emit(BoardEvent::OpenLink(url));
    } else if !crate::editor::open_link(cx, &crate::editor::link_url(&url)) {
        super::run::toast(crate::design::ToastTone::Info, crate::editor::link_not_opened(), cx);
    }
}

/// `setViewport({ target: link, fit: "scale-down" })`, and the target
/// selected: the element (or group) fit in view, no closer than 100%. A
/// toast when it isn't here.
pub(crate) fn go_to(me: &mut BoardView, id: &str, cx: &mut Context<BoardView>) -> bool {
    let targets: Vec<Element> = get_elements_from_id(me.scene.elements_including_deleted(), id).into_iter().cloned().collect();
    if targets.is_empty() {
        super::run::toast(crate::design::ToastTone::Info, tr("在画布上找不到链接的对象。", "Linked object wasn't found on canvas."), cx);
        return false;
    }
    let b = get_common_bounds(targets.iter(), &me.scene);
    let v = zoom_to_fit_bounds(b, me.viewport(), me.canvas(), FitOpts { fit: Fit::ScaleDown, offsets: Some(super::FIT_OFFSETS), ..Default::default() });
    me.set_linear(None);
    let ids: Vec<String> = targets.iter().map(|e| e.id.clone()).collect();
    super::tools::selection::select_only(me, &ids, false);
    me.set_viewport(v, cx);
    me.commit(None, cx);
    true
}

// ---- the popup

/// The popup a selection change leaves (`withFollowingState`); with the
/// element link dialog open, the clicked element's link goes into its field.
pub(crate) fn follow_selection(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.links.sel == me.app.selected_element_ids { return; }
    let prev_sel = std::mem::replace(&mut me.links.sel, me.app.selected_element_ids.clone());
    if let Some(d) = &me.links.dialog {
        let sel = me.selected_elements();
        if let Some(id) = get_link_id_and_type_from_selection(&sel, &me.app) && let Some(place) = me.links.place.as_ref().and_then(|f| f(cx)) {
            let link = normalize_link(&element_link(&place, id.id()));
            d.field.update(cx, |f, cx| { f.set_text(&link, cx); f.select_all_text(cx); });
        }
    }
    let prev = me.links.popup.as_ref().map(|p| p.1);
    let next = link_popup_for_selection(prev, &prev_sel, &me.app.selected_element_ids, |id| me.scene.get_element(id));
    let id = me.app.selected_element_ids.iter().next().cloned();
    set_popup(me, next.zip(id).map(|(m, i)| (i, m)), cx);
}

/// Shows, changes or hides the popup; leaving the editor saves what's in its field.
fn set_popup(me: &mut BoardView, next: Option<(String, LinkPopup)>, cx: &mut Context<BoardView>) {
    if me.links.popup == next { return; }
    let editing = matches!(&next, Some((_, LinkPopup::Editor)));
    if !editing && me.links.field.is_some() { submit(me, cx); }
    me.links.popup = next;
    me.links.hide = None;
    cx.notify();
}

/// `handleSubmit`: the field's link on its element (normalized; empty removes it).
fn submit(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some((id, field, _)) = me.links.field.take() else { return };
    let text = field.read(cx).text.clone();
    let Some(e) = me.scene.get_non_deleted_element(&id) else { return };
    let next = Some(normalize_link(&text)).filter(|l| !l.is_empty());
    if next == e.link.clone().filter(|l| !l.is_empty()) { return; }
    if e.is_embeddable() {
        let (r, t) = super::embeddable::action_set_embed_link(me.scene.elements_including_deleted(), &me.app, &id, &text);
        me.apply(r, cx);
        if let Some(t) = t { embed_toast(t, cx); }
        return;
    }
    let r = action_set_link(me.scene.elements_including_deleted(), &me.app, &id, &text);
    me.apply(r, cx);
}

/// `actionLink` (⌘K, the panel's and the menu's 链接, the popup's 编辑): the
/// popup's editor for the one selected element, its field focused, the link selected.
pub(crate) fn edit(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    if matches!(me.links.popup, Some((_, LinkPopup::Editor))) { return; }
    let sel = me.selected_elements();
    if !can_edit_link(&sel) { return; }
    let (id, link) = (sel[0].id.clone(), sel[0].link.clone().unwrap_or_default());
    me.menu = None;
    super::chrome::set_pop(None, cx);
    set_popup(me, Some((id.clone(), LinkPopup::Editor)), cx);
    let field = cx.new(|cx| {
        let mut t = TextField::new(tr("在此处输入或粘贴您的链接", "Type or paste your link here"), cx);
        t.size = 14.;
        t.line_height = 16.;
        t.placeholder_color = design::color::placeholder();
        t.set_text(&link, cx);
        t.select_all_text(cx);
        t
    });
    let sub = cx.subscribe_in(&field, window, |me, _, ev: &TextFieldEvent, window, cx| if matches!(ev, TextFieldEvent::Submit | TextFieldEvent::Cancel) {
        // ↩ / Esc: saved, back to viewing
        submit(me, cx);
        if let Some((id, _)) = me.links.popup.clone() { me.links.popup = Some((id, LinkPopup::Info)); }
        me.focus(window, cx);
        cx.notify();
    });
    let fh = field.read(cx).focus_handle(cx);
    window.focus(&fh, cx);
    window.defer(cx, move |window, cx| window.focus(&fh, cx));
    me.links.field = Some((id, field, sub));
}

/// `toast.unableToEmbed` / `toast.unrecognizedLinkFormat`.
pub(crate) fn embed_toast(t: super::embeddable::EmbedToast, cx: &mut Context<BoardView>) {
    use super::embeddable::EmbedToast;
    let msg = match t {
        EmbedToast::UnableToEmbed => tr("目前不允许嵌入此网址。", "Embedding this url is currently not allowed."),
        EmbedToast::UnrecognizedLinkFormat => tr("您嵌入的链接不符合格式要求。请尝试粘贴源网站提供的“嵌入 (embed)”字符串", "The link you embedded does not match the expected format. Please try to paste the 'embed' string provided by the source site"),
    };
    super::run::toast(crate::design::ToastTone::Info, msg, cx);
}

/// `handleRemove`.
fn remove(me: &mut BoardView, id: &str, cx: &mut Context<BoardView>) {
    me.links.field = None;
    let r = action_set_link(me.scene.elements_including_deleted(), &me.app, id, "");
    me.apply(r, cx);
    set_popup(me, None, cx);
}

/// What the popup shows a link as: at most 60 characters.
fn shown(url: &str) -> String {
    let n = url.chars().count();
    if n <= 60 { url.to_string() } else { format!("{}…", url.chars().take(59).collect::<String>()) }
}

/// The popup (`Hyperlink`), floating over the element: not while the menu,
/// a chrome popup or the dialog is open, nor while the selection is dragged or resized.
pub(crate) fn popup(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<Div> {
    let (id, mode) = me.links.popup.clone()?;
    if me.links.dialog.is_some() || me.menu.is_some() || super::chrome::pop(cx).is_some() { return None; }
    if let Some(super::canvas::Gesture::Select(g)) = &me.gesture && (g.dragged || g.resize.is_some()) { return None; }
    let sel = me.selected_elements();
    let [e] = sel.as_slice() else { return None };
    if e.id != id { return None; }
    let e = (*e).clone();
    let [x, y] = get_coords_for_popover(&e, &me.scene, me.viewport(), me.canvas());
    let fg = design::color::foreground();
    let muted = design::color::muted_foreground();
    let mut bar = super::chrome::bar("board-link-popup").w(px(POPUP_WIDTH as f32));
    match (&mode, &me.links.field) {
        (LinkPopup::Editor, Some((_, field, _))) => {
            let focused = field.read(cx).focus_handle(cx).is_focused(window);
            bar = bar.child(design::Field::new("board-link-field").sized(design::FieldSize::Sm).focused(focused).flex_1().min_w_0().child(div().flex_1().min_w_0().child(field.clone())));
        }
        _ => match e.link.clone().filter(|l| !l.is_empty()) {
            Some(l) => {
                let url = l.clone();
                bar = bar.child(div().flex_1().min_w_0().flex().items_center().overflow_hidden().child(Button::link("board-link-open").sized(ButtonSize::Sm).relative().children(crate::devtools::anchor_probe("board-link-open")).label(shown(&l))
                    .on_click(cx.listener(move |me, _, window, cx| open(me, &url, window, cx)))));
            }
            None => bar = bar.child(div().flex_1().min_w_0().px(px(8.)).text_size(px(design::geo().text)).text_color(muted).child(tr("未设定链接", "No link is set"))),
        },
    }
    use super::chrome::tip::ExTip;
    if mode != LinkPopup::Editor {
        bar = bar.child(Button::ghost("board-link-edit").sized(ButtonSize::Sm).relative().children(crate::devtools::anchor_probe("board-link-edit")).child(design::icon("pen-line", 16., fg)).ex_tip(tr("编辑", "Edit"), None)
            .on_click(cx.listener(|me, _, window, cx| edit(me, window, cx))));
    }
    bar = bar.child(Button::ghost("board-link-to-element").sized(ButtonSize::Sm).relative().children(crate::devtools::anchor_probe("board-link-to-element")).child(super::chrome::picture("element-link", 16., fg)).ex_tip(tr("链接到对象", "Link to object"), None)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|me, _, window, cx| me.run(super::action::BoardAction::LinkToElement, window, cx))));
    if has_link(&e) && !e.is_embeddable() {
        let rid = id.clone();
        bar = bar.child(Button::ghost("board-link-remove").sized(ButtonSize::Sm).relative().children(crate::devtools::anchor_probe("board-link-remove")).child(design::icon("bin", 16., fg)).ex_tip(tr("删除", "Remove"), None)
            .on_click(cx.listener(move |me, _, _, cx| remove(me, &rid, cx))));
    }
    let bar = bar.on_hover(cx.listener(|me, h: &bool, _, _| if *h { me.links.hide = None; }));
    Some(div().absolute().left(px(x as f32)).top(px(y as f32)).child(bar))
}

/// The icon's tooltip: a spot over the hovered icon carrying the app's tooltip
/// (the link, or `前往目标元素`); presses go through to the canvas.
pub(crate) fn hotspot(me: &BoardView) -> Option<Div> {
    use crate::ui::{TipExt, TipSide};
    let id = me.links.hover.as_ref()?;
    let e = me.scene.get_non_deleted_element(id)?;
    let link = e.link.clone().filter(|l| !l.is_empty())?;
    let [x1, y1, x2, y2, ..] = get_element_absolute_coords(e, &me.scene, false);
    let [x, y, w, h] = get_link_handle_from_coords([x1, y1, x2, y2], e.angle, me.app.zoom);
    let (r, o) = (me.view().rect([x, y, x + w, y + h]), me.bounds.get().origin);
    let label = if element_target(me, &link).is_some() { tr("前往目标元素", "Go to target element").to_string() } else { shown(&link) };
    Some(div().absolute().left(r.origin.x - o.x).top(r.origin.y - o.y).w(r.size.width).h(r.size.height).child(div().id("board-link-tip").size_full().tip_label(label, TipSide::Above)))
}

// ---- links to elements

/// `actionCopyElementLink`: the selection's link on the clipboard.
pub(crate) fn copy_element_link(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let sel = me.selected_elements();
    let Some(id) = get_link_id_and_type_from_selection(&sel, &me.app) else { return };
    let Some(place) = me.links.place.as_ref().and_then(|f| f(cx)) else {
        return super::run::toast(crate::design::ToastTone::Error, tr("这个画板不在文档库里，无法生成链接", "This board isn't in the library, so it has no link"), cx);
    };
    super::run::write_clipboard(normalize_link(&element_link(&place, id.id())), cx);
    super::run::toast(crate::design::ToastTone::Info, tr("链接已复制到剪贴板", "Link copied to clipboard"), cx);
}

/// `actionLinkToElement`'s predicate: one element, the dialog not open.
pub(crate) fn can_link_to_element(me: &BoardView) -> bool {
    let sel = me.selected_elements();
    me.links.dialog.is_none() && sel.len() == 1 && can_create_link_from_elements(&sel)
}

/// `openDialog: elementLinkSelector` for `source`: the selection cleared
/// (the dialog's cleanup), its field holding the element's link, selected.
pub(crate) fn open_dialog(me: &mut BoardView, source: &str, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(original) = me.scene.get_non_deleted_element(source).map(|e| e.link.clone().filter(|l| !l.is_empty())) else { return };
    set_popup(me, None, cx);
    me.menu = None;
    let field = cx.new(|cx| {
        let mut t = TextField::new("", cx);
        t.size = 14.;
        t.line_height = 16.;
        t.set_text(original.as_deref().unwrap_or(""), cx);
        t.select_all_text(cx);
        t
    });
    let sub = cx.subscribe_in(&field, window, |me, _, ev: &TextFieldEvent, window, cx| match ev {
        TextFieldEvent::Changed => { if let Some(d) = &mut me.links.dialog { d.edited = true; } }
        TextFieldEvent::Submit => confirm(me, window, cx),
        TextFieldEvent::Cancel => close_dialog(me, window, cx),
        _ => {}
    });
    let fh = field.read(cx).focus_handle(cx);
    window.focus(&fh, cx);
    window.defer(cx, move |window, cx| window.focus(&fh, cx));
    me.links.dialog = Some(LinkDialog { source: source.to_string(), field, original, edited: false, _sub: sub });
    me.clear_selection();
    me.set_linear(None);
    me.links.sel = me.app.selected_element_ids.clone();
    me.commit(None, cx);
}

/// `handleConfirm`: the field's link on the source element (or, emptied, none).
pub(crate) fn confirm(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(d) = &me.links.dialog else { return };
    let (source, edited) = (d.source.clone(), d.edited);
    let text = d.field.read(cx).text.trim().to_string();
    let now = me.scene.get_non_deleted_element(&source).and_then(|e| e.link.clone());
    if (!text.is_empty() && Some(&text) != now.as_ref()) || (text.is_empty() && edited) {
        let r = action_set_link(me.scene.elements_including_deleted(), &me.app, &source, &text);
        me.apply(r, cx);
    }
    close_dialog(me, window, cx);
}

/// The dialog closes (`onClose`): the selection it made is cleared, the keys back to the board.
pub(crate) fn close_dialog(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    if me.links.dialog.take().is_none() { return; }
    me.clear_selection();
    me.set_linear(None);
    me.links.sel = me.app.selected_element_ids.clone();
    me.commit(None, cx);
    me.focus(window, cx);
}

/// The dialog (`ElementLinkDialog`): a panel over the top of the canvas,
/// which stays usable under it.
pub(crate) fn dialog(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<Div> {
    let d = me.links.dialog.as_ref()?;
    let g = design::geo();
    let focused = d.field.read(cx).focus_handle(cx).is_focused(window);
    let next = d.field.read(cx).text.trim().to_string();
    let field = design::Field::new("board-element-link-field").focused(focused).flex_1().min_w_0().child(div().flex_1().min_w_0().child(d.field.clone()));
    let mut row = div().flex().items_center().gap(px(8.)).child(field);
    if d.original.is_some() && !next.is_empty() {
        use super::chrome::tip::ExTip;
        // clears the field; 确定 then removes the link
        row = row.child(Button::ghost("board-element-link-remove").sized(ButtonSize::Sm).child(design::icon("bin", 16., design::color::foreground())).ex_tip(tr("删除", "Remove"), None)
            .on_click(cx.listener(|me, _, _, cx| if let Some(d) = &mut me.links.dialog { d.edited = true; d.field.update(cx, |f, cx| f.set_text("", cx)); cx.notify(); })));
    }
    let actions = div().flex().justify_end().gap(px(8.))
        .child(Button::outline("board-element-link-cancel").sized(ButtonSize::Sm).relative().children(crate::devtools::anchor_probe("board-element-link-cancel")).label(tr("取消", "Cancel")).on_click(cx.listener(|me, _, window, cx| close_dialog(me, window, cx))))
        .child(Button::primary("board-element-link-confirm").sized(ButtonSize::Sm).relative().children(crate::devtools::anchor_probe("board-element-link-confirm")).label(tr("确定", "Confirm")).on_click(cx.listener(|me, _, window, cx| confirm(me, window, cx))));
    let panel = super::chrome::panel("board-element-link").padded().w(px(440.)).flex().flex_col().gap(px(12.))
        .child(div().flex().flex_col().gap(px(4.))
            .child(div().text_size(px(g.text)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(tr("链接到对象", "Link to object")))
            .child(div().text_size(px(g.text_xs)).text_color(design::color::muted_foreground()).child(tr("点击画布上的形状或粘贴链接。", "Click on a shape on canvas or paste a link."))))
        .child(row)
        .child(actions);
    let top = super::chrome::style::TOP_PADDING + crate::design::toolbar::TOOLBAR_H + 12.;
    Some(div().absolute().top(px(top)).left_0().w_full().flex().justify_center().child(panel))
}

/// For `board-state`: the popup, the hovered icon, the dialog, the last link opened.
#[cfg(feature = "devtools")]
pub(crate) fn state(me: &BoardView, cx: &App) -> String {
    let popup = me.links.popup.as_ref().map_or("-".to_string(), |(id, m)| format!("{id}:{m:?}"));
    let field = me.links.field.as_ref().map(|f| f.1.read(cx).text.clone()).or_else(|| me.links.dialog.as_ref().map(|d| d.field.read(cx).text.clone())).unwrap_or("-".into());
    let links: Vec<String> = me.scene.non_deleted_elements().filter(|e| has_link(e)).map(|e| format!("{}>{}", e.id, e.link.as_deref().unwrap_or(""))).collect();
    let sel: Vec<&str> = me.app.selected_element_ids.iter().map(|s| s.as_str()).collect();
    format!("link_sel=[{}] link_popup={popup} link_hover={} link_dialog={} link_field={} link_opened={} links=[{}]", sel.join(" "), me.links.hover.as_deref().unwrap_or("-"),
        me.links.dialog.as_ref().map_or("-", |d| d.source.as_str()), field.replace(' ', "_"), me.links.opened.as_deref().unwrap_or("-"), links.join(" "))
}
