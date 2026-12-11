//! Element links on the canvas, after Excalidraw
//! `components/hyperlink/helpers.ts` (the link icon's place and hit tests),
//! the geometry of `components/hyperlink/Hyperlink.tsx` (where the link popup
//! floats, when it hides, the context menu's label) and `App.tsx`'s
//! `getElementLinkAtPosition` @ 3a317b5. Drawing the icon, the popup and
//! opening links are the app's.

use super::app_state::AppState;
use super::bounds::get_element_absolute_coords;
use super::collision::hit_element_bounding_box;
use super::math::{Point, point_rotate_rads};
use super::types::Element;
use super::utils::ElementsMap;
use super::viewport::{Canvas, Viewport, scene_coords_to_viewport_coords, viewport_coords_to_scene_coords};

/// `DEFAULT_LINK_SIZE`: the icon's side at 100% (screen px; it doesn't grow past 100%).
pub const DEFAULT_LINK_SIZE: f64 = 12.;
/// `HYPERLINK_TOOLTIP_DELAY` (ms): the hover before the icon's tooltip.
pub const HYPERLINK_TOOLTIP_DELAY: u64 = 300;
/// The popup (`Hyperlink.tsx`): its width, height and padding, the room kept
/// between it and the element's top, and the delay before it hides once the
/// pointer has left (ms).
pub const POPUP_WIDTH: f64 = 380.;
pub const POPUP_HEIGHT: f64 = 42.;
pub const POPUP_PADDING: f64 = 5.;
pub const SPACE_BOTTOM: f64 = 85.;
pub const AUTO_HIDE_TIMEOUT: u64 = 500;

/// `getLinkHandleFromCoords`: the icon's `[x, y, width, height]` in scene
/// coordinates, at the element's top right corner (where the `ne` resize
/// handle is), turned with the element.
pub fn get_link_handle_from_coords([x1, y1, x2, y2]: [f64; 4], angle: f64, zoom: f64) -> [f64; 4] {
    let size = DEFAULT_LINK_SIZE;
    let zoom = if zoom > 1. { zoom } else { 1. };
    let (w, h, margin_y) = (size / zoom, size / zoom, size / zoom);
    let (cx, cy) = ((x1 + x2) / 2., (y1 + y2) / 2.);
    let centering = (size - 8.) / (2. * zoom);
    let dashed = 4. / zoom;
    let x = x2 + dashed - centering;
    let y = y1 - dashed - margin_y + centering;
    let [rx, ry] = point_rotate_rads([x + w / 2., y + h / 2.], [cx, cy], angle);
    [rx - w / 2., ry - h / 2., w, h]
}

/// `isPointHittingLinkIcon`: within 4 screen px of the icon.
pub fn is_point_hitting_link_icon(e: &Element, map: &dyn ElementsMap, zoom: f64, [x, y]: Point) -> bool {
    let t = 4. / zoom;
    let [x1, y1, x2, y2, ..] = get_element_absolute_coords(e, map, false);
    let [lx, ly, lw, lh] = get_link_handle_from_coords([x1, y1, x2, y2], e.angle, zoom);
    x > lx - t && x < lx + t + lw && y > ly - t && y < ly + lh + t
}

/// `isPointHittingLink`: the icon of an unselected element with a link (in
/// view mode, anywhere on its box, but on phones).
pub fn is_point_hitting_link(e: &Element, map: &dyn ElementsMap, a: &AppState, p: Point, view_mode: bool, is_mobile: bool) -> bool {
    if e.link.as_deref().is_none_or(str::is_empty) || a.selected_element_ids.contains(&e.id) { return false; }
    if !is_mobile && view_mode && hit_element_bounding_box(p, e, map, 0.) { return true; }
    is_point_hitting_link_icon(e, map, a.zoom, p)
}

/// `getElementLinkAtPosition`: the top-most element (`elements`: the
/// non-deleted ones in z-order) whose link `p` hits, not under the element
/// hit there (`hit_might_be_locked`, none when it's locked).
pub fn get_element_link_at_position<'a>(elements: &[&'a Element], map: &dyn ElementsMap, a: &AppState, p: Point, hit_might_be_locked: Option<&Element>, view_mode: bool) -> Option<&'a Element> {
    if hit_might_be_locked.is_some_and(|e| e.locked) { return None; }
    let mut hit_index = -1isize;
    for (i, e) in elements.iter().enumerate().rev() {
        if hit_might_be_locked.is_some_and(|h| h.id == e.id) { hit_index = i as isize; }
        if e.link.as_deref().is_some_and(|l| !l.is_empty()) && i as isize >= hit_index && is_point_hitting_link(e, map, a, p, view_mode, false) { return Some(e); }
    }
    None
}

/// `getCoordsForPopover`: the popup's top left relative to the canvas,
/// centered over the element's top, `SPACE_BOTTOM` above it.
pub fn get_coords_for_popover(e: &Element, map: &dyn ElementsMap, v: Viewport, c: Canvas) -> Point {
    let [x1, y1, ..] = get_element_absolute_coords(e, map, false);
    let [vx, vy] = scene_coords_to_viewport_coords([x1 + e.width / 2., y1], v, c);
    [vx - c.offset_left - POPUP_WIDTH / 2., vy - c.offset_top - SPACE_BOTTOM]
}

/// `shouldHideLinkPopup`: the pointer (window coordinates) is away from the
/// element, the room between it and the popup, and the popup (15 px around).
pub fn should_hide_link_popup(e: &Element, map: &dyn ElementsMap, v: Viewport, c: Canvas, [cx, cy]: Point) -> bool {
    let [sx, sy] = viewport_coords_to_scene_coords([cx, cy], v, c);
    let threshold = 15. / v.zoom;
    if hit_element_bounding_box([sx, sy], e, map, 0.) { return false; }
    let [x1, y1, x2, ..] = get_element_absolute_coords(e, map, false);
    if sx >= x1 && sx <= x2 && sy >= y1 - SPACE_BOTTOM && sy <= y1 { return false; }
    // (upstream compares client coordinates with the canvas-relative popup and a
    // scene-scaled threshold; kept as is)
    let [px, py] = get_coords_for_popover(e, map, v, c);
    !(cx >= px - threshold && cx <= px + POPUP_WIDTH + POPUP_PADDING * 2. + threshold && cy >= py - threshold && cy <= py + threshold + POPUP_PADDING * 2. + POPUP_HEIGHT)
}

/// The context menu's and the panel button's label (`getContextMenuLabel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkLabel {
    /// `labels.link.create`: 添加链接.
    Create,
    /// `labels.link.edit`: 编辑链接.
    Edit,
    /// `labels.link.editEmbed`: 编辑嵌入链接.
    EditEmbed,
}

pub fn get_context_menu_label(selected: &[&Element]) -> LinkLabel {
    match selected.first() {
        Some(e) if e.is_embeddable() => LinkLabel::EditEmbed,
        Some(e) if e.link.as_deref().is_some_and(|l| !l.is_empty()) => LinkLabel::Edit,
        _ => LinkLabel::Create,
    }
}

/// `actionLink`'s predicate: exactly one element selected.
pub fn can_edit_link(selected: &[&Element]) -> bool { selected.len() == 1 }

/// `appState.showHyperlinkPopup` (false: None).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkPopup { Info, Editor }

/// The popup a selection change leaves (`AppSelection.withFollowingState`):
/// a lone selected element with a link (or an embeddable) shows it, the
/// editor staying open on the same element; anything else hides it.
pub fn link_popup_for_selection<'a>(prev: Option<LinkPopup>, prev_selected: &std::collections::BTreeSet<String>, selected: &std::collections::BTreeSet<String>, get: impl Fn(&str) -> Option<&'a Element>) -> Option<LinkPopup> {
    let mut ids = selected.iter();
    let (Some(id), None) = (ids.next(), ids.next()) else { return None };
    let e = get(id).filter(|e| !e.is_deleted)?;
    if !(e.link.as_deref().is_some_and(|l| !l.is_empty()) || e.is_embeddable()) { return None; }
    let same = prev_selected.len() == 1 && prev_selected.contains(id);
    Some(if prev == Some(LinkPopup::Editor) && same { LinkPopup::Editor } else { LinkPopup::Info })
}
