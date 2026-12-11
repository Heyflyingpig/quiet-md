//! The text tool's queries and the handle that unwraps a fixed-width text,
//! after Excalidraw @ 3a317b5: `components/App.text.ts`
//! (`getTextBindableContainerAtPosition`,
//! `getTextWysiwygSnappedToCenterPosition`), `components/App.textTool.ts`
//! (the hover state `textToolHover` a target shows), `textAutoResizeHandle.ts`
//! and the alt-click cycling of `components/App.selectionTool.ts`
//! (`getSelectableUnit`, `getCyclableSelectedUnit`, `getSelectionCycleTarget`).
//! The hit tests (`getElementHitThreshold`, `isClippedByFrameAt`) are the
//! app's and come in as closures. The handle is always the desktop one (no
//! form factors here).

use super::bounds::get_element_absolute_coords;
use super::collision::{HitTestArgs, hit_element_itself, is_opaque_for_binding};
use super::consts::{DEFAULT_TRANSFORM_HANDLE_SPACING, TEXT_TO_CENTER_SNAP_THRESHOLD};
use super::math::{Point, point_rotate_rads};
use super::text::get_container_center;
use super::types::Element;
use super::utils::ElementsMap;

/// Which arrow point a text would attach to (`textToolHover.anchor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowAnchor { Start, End, Label }

/// `appState.textToolHover`: what a text-tool click would act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextToolHover {
    /// A text it would edit (a dashed box around it).
    Text(String),
    /// An empty container it would label (the binding outline).
    Container(String),
    /// An arrow's free endpoint or midpoint label (a dot on it).
    Arrow(String, ArrowAnchor),
}

impl TextToolHover {
    pub fn element_id(&self) -> &str { match self { TextToolHover::Text(id) | TextToolHover::Container(id) | TextToolHover::Arrow(id, _) => id } }
}

/// `getTextWysiwygSnappedToCenterPosition`: the container's center when `p`
/// is within `TEXT_TO_CENTER_SNAP_THRESHOLD` of it.
pub fn snapped_to_center(p: Point, container: &Element, map: &dyn ElementsMap) -> Option<Point> {
    let c = get_container_center(container, map);
    ((p[0] - c[0]).hypot(p[1] - c[1]) < TEXT_TO_CENTER_SNAP_THRESHOLD).then_some(c)
}

/// `getTextBindableContainerAtPosition`: the text container at `p`, from the
/// top down (`elements` in z-order, deleted ones skipped): an arrow hit on its
/// path, any other container anywhere in its box. Frames are skipped (and a
/// frame child where it is clipped off), so a container inside one can be
/// hit. The search ends at what hides the rest: a filled element or an image
/// (`isOpaqueForBinding`), or an arrow. Of the containers found, the
/// innermost (smallest box, an arrow counting as zero) whose center snaps
/// wins, else the top-most.
pub fn get_text_bindable_container_at_position<'a>(elements: impl DoubleEndedIterator<Item = &'a Element>, map: &dyn ElementsMap, p: Point,
    threshold: &dyn Fn(&Element) -> f64, clipped: &dyn Fn(&Element) -> bool) -> Option<&'a Element> {
    let mut hits: Vec<(&Element, f64)> = vec![];
    for e in elements.rev() {
        if e.is_deleted || e.is_frame_like() || clipped(e) { continue; }
        let [x1, y1, x2, y2, ..] = get_element_absolute_coords(e, map, false);
        let arrow = e.is_arrow();
        let hit = if arrow { hit_element_itself(&HitTestArgs::new(p, e, threshold(e), map)) } else { x1 < p[0] && p[0] < x2 && y1 < p[1] && p[1] < y2 };
        if !hit { continue; }
        if e.is_text_bindable_container(false) { hits.push((e, if arrow { 0. } else { (x2 - x1) * (y2 - y1) })); }
        if arrow || is_opaque_for_binding(e) { break; }
    }
    let innermost = hits.iter().filter(|(c, _)| snapped_to_center(p, c, map).is_some()).fold(None::<&(&Element, f64)>, |m, h| if m.is_none_or(|m| h.1 < m.1) { Some(h) } else { m });
    innermost.or(hits.first()).map(|h| h.0)
}

// ---- textAutoResizeHandle.ts

const TEXT_AUTO_RESIZE_HANDLE_GAP: f64 = 12.;
const TEXT_AUTO_RESIZE_HANDLE_LENGTH: f64 = 16.;
const TEXT_AUTO_RESIZE_HANDLE_HITBOX_WIDTH: f64 = 10.;
const TEXT_AUTO_RESIZE_HANDLE_HITBOX_HEIGHT: f64 = TEXT_AUTO_RESIZE_HANDLE_LENGTH + 2.;
const MAX_HANDLE_HEIGHT_RATIO: f64 = 0.8;

/// `getTextBoxPadding`: the selection box's room around a text (scene).
pub fn get_text_box_padding(zoom: f64) -> f64 { DEFAULT_TRANSFORM_HANDLE_SPACING * 2. / zoom }

/// `getTextAutoResizeHandle`'s result (scene coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextAutoResizeHandle { pub center: Point, pub start: Point, pub end: Point, pub hitbox_width: f64, pub hitbox_height: f64 }

/// `getTextAutoResizeHandle`: the short bar right of a fixed-width text's
/// box that turns it back into a growing one; None when the text is too
/// short on screen for it.
pub fn get_text_auto_resize_handle(t: &Element, zoom: f64) -> Option<TextAutoResizeHandle> {
    let padding = get_text_box_padding(zoom);
    if TEXT_AUTO_RESIZE_HANDLE_LENGTH > (t.height + padding * 2.) * zoom * MAX_HANDLE_HEIGHT_RATIO { return None; }
    let (gap, length) = (TEXT_AUTO_RESIZE_HANDLE_GAP / zoom, TEXT_AUTO_RESIZE_HANDLE_LENGTH / zoom);
    let center = [t.x + t.width / 2., t.y + t.height / 2.];
    let hc = point_rotate_rads([center[0] + t.width / 2. + padding + gap, center[1]], center, t.angle);
    Some(TextAutoResizeHandle {
        center: hc,
        // (rotated about the rotated center, as upstream does)
        start: point_rotate_rads([hc[0], hc[1] - length / 2.], hc, t.angle),
        end: point_rotate_rads([hc[0], hc[1] + length / 2.], hc, t.angle),
        hitbox_width: TEXT_AUTO_RESIZE_HANDLE_HITBOX_WIDTH / zoom,
        hitbox_height: TEXT_AUTO_RESIZE_HANDLE_HITBOX_HEIGHT / zoom,
    })
}

/// `isPointHittingTextAutoResizeHandle`.
pub fn is_point_hitting_text_auto_resize_handle(p: Point, t: &Element, zoom: f64) -> bool {
    let Some(h) = get_text_auto_resize_handle(t, zoom) else { return false };
    let q = point_rotate_rads(p, h.center, -t.angle);
    (q[0] - h.center[0]).abs() <= h.hitbox_width / 2. && (q[1] - h.center[1]).abs() <= h.hitbox_height / 2.
}

// ---- App.selectionTool.ts: alt-click cycling

/// `getSelectableUnit`: the element's own id, or the group a click selects
/// (inside the edited group, its elements are units of their own).
pub fn get_selectable_unit(e: &Element, editing_group_id: Option<&str>) -> String {
    let i = editing_group_id.and_then(|g| e.group_ids.iter().position(|x| x == g));
    let groups = match i { Some(i) => &e.group_ids[..i], None => &e.group_ids[..] };
    groups.last().cloned().unwrap_or_else(|| e.id.clone())
}

/// `getCyclableSelectedUnit`: the one selected unit an alt-click can cycle
/// away from (the caller rules out the line and crop editors).
pub fn get_cyclable_selected_unit(selected: &[&Element], editing_group_id: Option<&str>) -> Option<String> {
    let mut units: Vec<String> = selected.iter().map(|e| get_selectable_unit(e, editing_group_id)).collect();
    units.dedup();
    units.sort();
    units.dedup();
    (units.len() == 1).then(|| units.remove(0))
}

/// `getSelectionCycleTarget` past its modifier check: the unit below the
/// selected one among `hits` (bottom to top), wrapping around to the
/// top-most, as the unit's top-most hit element; within the edited group only.
pub fn get_selection_cycle_target<'a>(hits: &[&'a Element], selected: &[&Element], editing_group_id: Option<&str>) -> Option<&'a Element> {
    let unit = get_cyclable_selected_unit(selected, editing_group_id)?;
    let mut order: Vec<(String, &'a Element)> = vec![];
    for e in hits.iter().rev().filter(|e| editing_group_id.is_none_or(|g| e.group_ids.iter().any(|x| x == g))) {
        let u = get_selectable_unit(e, editing_group_id);
        if !order.iter().any(|(x, _)| *x == u) { order.push((u, e)); }
    }
    let i = order.iter().position(|(u, _)| *u == unit)?;
    Some(order[(i + 1) % order.len()].1)
}
