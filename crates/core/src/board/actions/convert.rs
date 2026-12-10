//! Tab / ⇧Tab: switch the selection's shapes to another type of the same
//! family. Port of the element logic of Excalidraw
//! `packages/excalidraw/components/ConvertElementTypePopup.tsx` and
//! `actions/actionToggleShapeSwitch.tsx` @ 3a317b5: the families (generic
//! shapes: rectangle, diamond, ellipse; linear: line, sharp, curved and elbow
//! arrows), `convertElementTypes`, `convertElementType`,
//! `adjustBoundTextSize`, `convertLineToElbow` and what the panel shows. The
//! popup itself (where, when it opens and closes) is the app's.
//!
//! Upstream's two module-level caches live while the popup is mounted: here
//! they are a `ConversionCache` the app holds as long as its popup is open,
//! filled by `ConversionCache::remember` after each change (the panel's
//! effects). Differs: an element taken back from the cache gets a version
//! above the live one (upstream puts the old object back, version and all),
//! so history and saving see the change; the elbow route runs once (upstream
//! routes, then `mutateElement` routes again); keys we don't model
//! (`extra`) are kept.

use super::{ActionResult, update_active_tool};
use crate::board::app_state::{AppState, SelectedLinearElement, ToolType};
use crate::board::binding::{BindingCtx, BindingHooks, ElbowOptions, ElbowUpdate, mutate_elbow_arrow, reanchor_bindings_to_outline, update_bindings};
use crate::board::bounds::{get_common_bounding_box, get_element_absolute_coords};
use crate::board::history::CaptureUpdateAction;
use crate::board::math::{Point, point_rotate_rads};
use crate::board::mutate::bump_version;
use crate::board::new_element::{ElementOpts, new_arrow_element, new_element, new_linear_element};
use crate::board::scene::Scene;
use crate::board::selection::{SelectedOpts, get_selected_elements};
use crate::board::text::{font_of, get_bound_text_element, get_bound_text_max_height, get_bound_text_max_width, mutate_in, redraw_text_bounding_box};
use crate::board::text_measure::{Font, Measure, measure_text};
use crate::board::text_wrapping::wrap_text;
use crate::board::types::{Arrowhead, Element, ElementType, FixedSegment, Roundness, roundness};
use crate::board::utils::ElementsMap;
use rustc_hash::FxHashMap;

/// `ConversionType`: which family the selection converts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConversionType { Generic, Linear }

/// `ConvertibleTypes`: generic types and linear sub-types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConvertibleType { Rectangle, Diamond, Ellipse, Line, SharpArrow, CurvedArrow, ElbowArrow }

impl ConvertibleType {
    /// Upstream's type name (the buttons' `title`).
    pub fn as_str(self) -> &'static str {
        match self {
            ConvertibleType::Rectangle => "rectangle", ConvertibleType::Diamond => "diamond", ConvertibleType::Ellipse => "ellipse",
            ConvertibleType::Line => "line", ConvertibleType::SharpArrow => "sharpArrow", ConvertibleType::CurvedArrow => "curvedArrow", ConvertibleType::ElbowArrow => "elbowArrow",
        }
    }
    fn generic(ty: ElementType) -> Option<ConvertibleType> {
        Some(match ty { ElementType::Rectangle => ConvertibleType::Rectangle, ElementType::Diamond => ConvertibleType::Diamond, ElementType::Ellipse => ConvertibleType::Ellipse, _ => return None })
    }
    fn is_generic(self) -> bool { GENERIC_TYPES.contains(&self) }
}

/// `GENERIC_TYPES`, in switching order.
pub const GENERIC_TYPES: [ConvertibleType; 3] = [ConvertibleType::Rectangle, ConvertibleType::Diamond, ConvertibleType::Ellipse];
/// `LINEAR_TYPES`, in switching order.
pub const LINEAR_TYPES: [ConvertibleType; 4] = [ConvertibleType::Line, ConvertibleType::SharpArrow, ConvertibleType::CurvedArrow, ConvertibleType::ElbowArrow];

/// `getLinearElementSubType`.
pub fn get_linear_element_sub_type(e: &Element) -> ConvertibleType {
    if e.is_sharp_arrow() { ConvertibleType::SharpArrow } else if e.is_curved_arrow() { ConvertibleType::CurvedArrow } else if e.is_elbow_arrow() { ConvertibleType::ElbowArrow } else { ConvertibleType::Line }
}

/// `getConvertibleType`.
fn get_convertible_type(e: &Element) -> Option<ConvertibleType> {
    if e.is_linear() { Some(get_linear_element_sub_type(e)) } else { ConvertibleType::generic(e.ty()) }
}

/// `isEligibleLinearElement`: lines, and arrows bound to nothing and
/// without a label.
fn is_eligible_linear_element(e: &Element) -> bool { e.is_linear() && (!e.is_arrow() || (!e.is_arrow_bound() && !e.has_bound_text())) }

/// `getConversionTypeFromElements`: generic wins over linear.
pub fn get_conversion_type_from_elements(elements: &[&Element]) -> Option<ConversionType> {
    let mut linear = false;
    for e in elements {
        if ConvertibleType::generic(e.ty()).is_some() { return Some(ConversionType::Generic); }
        if is_eligible_linear_element(e) { linear = true; }
    }
    linear.then_some(ConversionType::Linear)
}

/// `filterGenericConvetibleElements` / `filterLinearConvertibleElements`.
fn convertible<'a>(elements: &[&'a Element], t: ConversionType) -> Vec<&'a Element> {
    elements.iter().filter(|e| match t { ConversionType::Generic => ConvertibleType::generic(e.ty()).is_some(), ConversionType::Linear => is_eligible_linear_element(e) }).copied().collect()
}

/// What the popup shows for the selection (`Panel`): the family, its
/// types in order, and the one they all are (`sameType`), pressed.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversionPanel { pub conversion_type: ConversionType, pub types: Vec<ConvertibleType>, pub current: Option<ConvertibleType>, pub anchor: Point }

/// `Panel`: None when nothing converts. `anchor` is where it hangs from
/// (scene coordinates): the bottom left of a lone element, rotated with it,
/// else of the elements' common box.
pub fn conversion_panel(selected: &[&Element], map: &dyn ElementsMap) -> Option<ConversionPanel> {
    let t = get_conversion_type_from_elements(selected)?;
    let els = convertible(selected, t);
    let types = match t { ConversionType::Generic => GENERIC_TYPES.to_vec(), ConversionType::Linear => LINEAR_TYPES.to_vec() };
    let first = get_convertible_type(els[0]);
    let current = els.iter().all(|e| get_convertible_type(e) == first).then_some(first).flatten();
    let anchor = if let [e] = els.as_slice() {
        let [x1, _, _, y2, cx, cy] = get_element_absolute_coords(e, map, false);
        point_rotate_rads([x1, y2], [cx, cy], e.angle)
    } else {
        let b = get_common_bounding_box(els.iter().copied(), map);
        [b.min_x, b.max_y]
    };
    Some(ConversionPanel { conversion_type: t, types, current, anchor })
}

/// `FONT_SIZE_CONVERSION_CACHE` and `LINEAR_ELEMENT_CONVERSION_CACHE`: the
/// labels' font sizes as the popup first saw them, and each line as it was
/// in each sub-type it has been, while the popup is open.
#[derive(Clone, Debug, Default)]
pub struct ConversionCache { font_sizes: FxHashMap<String, f64>, linear: FxHashMap<(String, ConvertibleType), Element> }

impl ConversionCache {
    /// The panel's effects: records what isn't recorded yet of the selection.
    pub fn remember(&mut self, selected: &[&Element], map: &dyn ElementsMap) {
        let Some(t) = get_conversion_type_from_elements(selected) else { return };
        for e in convertible(selected, t) {
            match t {
                ConversionType::Linear => { self.linear.entry((e.id.clone(), get_linear_element_sub_type(e))).or_insert_with(|| e.clone()); }
                ConversionType::Generic => if !self.font_sizes.contains_key(&e.id) && let Some(t) = get_bound_text_element(e, map).filter(|t| !t.is_deleted) {
                    self.font_sizes.insert(e.id.clone(), t.text().unwrap().font_size);
                }
            }
        }
    }
}

/// `adjustBoundTextSize`: the label shrinks a pixel at a time until it fits
/// the container, then is laid out again. (Upstream wraps the shown text
/// once, then measures the text unwrapped as it shrinks; so does this.)
pub fn adjust_bound_text_size(scene: &mut Scene, container_id: &str, text_id: &str, m: &dyn Measure) {
    let (Some(c), Some(t)) = (scene.get_element(container_id).cloned(), scene.get_element(text_id).cloned()) else { return };
    let td = t.text().unwrap();
    let (max_w, max_h) = (get_bound_text_max_width(&c, Some(&t)), get_bound_text_max_height(&c, &t));
    let font = font_of(&t);
    let wrapped = wrap_text(m, &td.text, font, max_w);
    let mut metrics = measure_text(m, &wrapped, font, td.line_height);
    let mut size = td.font_size;
    while (metrics.width > max_w || metrics.height > max_h) && size > 0. {
        size -= 1.;
        metrics = measure_text(m, &td.text, Font::new(size, td.font_family), td.line_height);
    }
    mutate_in(scene, text_id, |e| {
        (e.width, e.height) = (metrics.width, metrics.height);
        if let Some(d) = e.text_mut() { d.font_size = size; }
    });
    let t = scene.get_element(text_id).unwrap().clone();
    redraw_text_bounding_box(scene, &t, Some(container_id), m);
}

/// `convertElementTypes`: converts the selection's elements of the family
/// to `next` (None: the next type after the one they share, or the first;
/// `back`: the one before). The selection stays, the tool goes back to the
/// selection; a lone line gets its editor. Nothing without a family.
#[allow(clippy::too_many_arguments)]
pub fn convert_element_types(elements: &[Element], a: &AppState, conversion_type: Option<ConversionType>, next: Option<ConvertibleType>, back: bool,
    cache: &ConversionCache, m: &dyn Measure, hooks: &dyn BindingHooks) -> ActionResult {
    let Some(t) = conversion_type else { return ActionResult::none() };
    let selected = get_selected_elements(elements, &a.selected_element_ids, SelectedOpts::default());
    let advancement: isize = if back { -1 } else { 1 };
    let step = |types: &[ConvertibleType], cur: Option<ConvertibleType>| {
        let i = cur.and_then(|c| types.iter().position(|x| *x == c)).map_or(-1, |i| i as isize);
        let n = types.len() as isize;
        types[((i + n + advancement) % n) as usize]
    };
    let mut scene = Scene::new(elements.to_vec());
    let mut out = a.clone();
    match t {
        ConversionType::Generic => {
            let els = convertible(&selected, t);
            let first = ConvertibleType::generic(els[0].ty());
            let same = els.iter().all(|e| ConvertibleType::generic(e.ty()) == first);
            let next = next.unwrap_or_else(|| step(&GENERIC_TYPES, if same { first } else { None }));
            if next.is_generic() {
                let ids: Vec<String> = els.iter().map(|e| e.id.clone()).collect();
                for e in &els {
                    let c = convert_element_type(e, next, a);
                    scene.mutate_element(&e.id, true, move |x| *x = c);
                }
                let ctx = BindingCtx { hooks, ..BindingCtx::from_app(a) };
                for id in &ids {
                    let Some(e) = scene.get_element(id).cloned() else { continue };
                    if e.is_bindable(false) {
                        reanchor_bindings_to_outline(id, &mut scene, a.zoom);
                        update_bindings(id, &mut scene, &ctx, None);
                    }
                    let Some(text_id) = get_bound_text_element(&e, &scene).map(|t| t.id.clone()) else { continue };
                    if let Some(&size) = cache.font_sizes.get(id) { mutate_in(&mut scene, &text_id, |t| if let Some(d) = t.text_mut() { d.font_size = size; }); }
                    adjust_bound_text_size(&mut scene, id, &text_id, m);
                }
                out.active_tool = update_active_tool(a, ToolType::Selection);
            }
        }
        ConversionType::Linear => {
            let els = convertible(&selected, t);
            let next = next.unwrap_or_else(|| {
                let first = get_linear_element_sub_type(els[0]);
                step(&LINEAR_TYPES, els.iter().all(|e| get_linear_element_sub_type(e) == first).then_some(first))
            });
            if !next.is_generic() {
                let mut converted = vec![];
                for e in &els {
                    // switching back to a sub-type it has been takes that one
                    // back, with its own properties (simple → elbow → simple,
                    // line ↔ arrows)
                    let c = match cache.linear.get(&(e.id.clone(), next)).filter(|c| get_linear_element_sub_type(c) == next) {
                        Some(c) => { let mut c = c.clone(); bump_version(&mut c, Some(e.version)); c }
                        None => convert_element_type(e, next, a),
                    };
                    converted.push(c.id.clone());
                    scene.mutate_element(&e.id, true, move |x| *x = c);
                }
                for id in &converted {
                    let Some(e) = scene.get_element(id).cloned() else { continue };
                    if e.is_elbow_arrow() {
                        let points = convert_line_to_elbow(e.points().unwrap());
                        if points.len() < 2 { continue; }
                        let fixed: Vec<FixedSegment> = (1..points.len().saturating_sub(2)).map(|i| FixedSegment { start: points[i], end: points[i + 1], index: i + 1 }).collect();
                        mutate_elbow_arrow(&mut scene, id, &ElbowUpdate { points: Some(points), fixed_segments: Some(Some(fixed)), ..Default::default() }, &ElbowOptions::default(), hooks);
                        mutate_in(&mut scene, id, |x| if let Some(l) = x.linear_mut() { l.end_arrowhead = Some(Arrowhead::Arrow); });
                    } else if let Some(similar) = [ConvertibleType::Line, ConvertibleType::SharpArrow, ConvertibleType::CurvedArrow].iter().find_map(|k| cache.linear.get(&(id.clone(), *k))) {
                        // back from elbow (curved → elbow → line …): the points it had
                        let points = similar.points().unwrap().to_vec();
                        mutate_in(&mut scene, id, |x| if let Some(p) = x.points_mut() { *p = points; });
                    }
                }
            }
            let els = scene.elements_including_deleted();
            let sel = convertible(&get_selected_elements(els, &a.selected_element_ids, SelectedOpts::default()), t);
            out.selected_linear_element = (sel.len() == 1).then(|| SelectedLinearElement { element_id: sel[0].id.clone(), is_editing: false });
            out.active_tool = update_active_tool(a, ToolType::Selection);
        }
    }
    ActionResult::new(Some(scene.into_elements()), Some(out), CaptureUpdateAction::Immediately)
}

/// `convertElementType`: `e` rebuilt as `target` (same family), with the
/// properties the new type needs. The same element when it is that type.
pub fn convert_element_type(e: &Element, target: ConvertibleType, a: &AppState) -> Element {
    if get_convertible_type(e).is_none_or(|t| t.is_generic() != target.is_generic()) || get_convertible_type(e) == Some(target) { return e.clone(); }
    let o = ElementOpts::from_element(e);
    let mut next = match target {
        ConvertibleType::Rectangle | ConvertibleType::Diamond | ConvertibleType::Ellipse => {
            let ty = match target { ConvertibleType::Rectangle => ElementType::Rectangle, ConvertibleType::Diamond => ElementType::Diamond, _ => ElementType::Ellipse };
            let kind = if ty.uses_adaptive_radius() { roundness::ADAPTIVE_RADIUS } else { roundness::PROPORTIONAL_RADIUS };
            new_element(ty, ElementOpts { roundness: e.roundness.map(|_| Roundness { kind, value: None }), ..o })
        }
        ConvertibleType::Line => new_linear_element(o, e.points().unwrap().to_vec(), Some(e.is_line_polygon())),
        ConvertibleType::SharpArrow | ConvertibleType::CurvedArrow => {
            let round = (target == ConvertibleType::CurvedArrow).then_some(Roundness { kind: roundness::PROPORTIONAL_RADIUS, value: None });
            new_arrow_element(ElementOpts { roundness: round, ..o }, e.points().unwrap().to_vec(), a.current_item_start_arrowhead, a.current_item_end_arrowhead, false, None)
        }
        ConvertibleType::ElbowArrow => {
            let l = e.linear().unwrap();
            new_arrow_element(ElementOpts { roundness: None, ..o }, e.points().unwrap().to_vec(), l.start_arrowhead, l.end_arrowhead, true, None)
        }
    };
    next.extra = e.extra.clone();
    bump_version(&mut next, None);
    next
}

const THRESHOLD: f64 = 20.;
fn is_vert(a: Point, b: Point) -> bool { a[0] == b[0] }
fn is_horz(a: Point, b: Point) -> bool { a[1] == b[1] }
fn dist(a: Point, b: Point) -> f64 { if is_vert(a, b) { (a[1] - b[1]).abs() } else { (a[0] - b[0]).abs() } }

/// `sanitizePoints`: drops points repeating the one before.
fn sanitize_points(points: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = vec![];
    for &p in points { if out.last() != Some(&p) { out.push(p); } }
    out
}

/// `convertLineToElbow`: an orthogonal route through the line's points
/// (offsets under 20 snapped onto the axis), colinear middle points dropped
/// and short jogs collapsed.
pub fn convert_line_to_elbow(points: &[Point]) -> Vec<Point> {
    let Some(&p0) = points.first() else { return vec![] };
    // 1. an orthogonal route, snapping small offsets
    let mut ortho: Vec<Point> = vec![p0];
    let src = sanitize_points(points);
    for &p in src.iter().skip(1) {
        let start = *ortho.last().unwrap();
        let mut end = p;
        if (end[0] - start[0]).abs() < THRESHOLD { end[0] = start[0]; } else if (end[1] - start[1]).abs() < THRESHOLD { end[1] = start[1]; }
        if is_vert(start, end) || is_horz(start, end) { ortho.push(end); } else { ortho.push([start[0], end[1]]); ortho.push(end); }
    }
    // 2. drop colinear middle points
    let mut trimmed: Vec<Point> = vec![ortho[0]];
    for i in 1..ortho.len().saturating_sub(1) {
        let (a, b, c) = (ortho[i - 1], ortho[i], ortho[i + 1]);
        if !((is_vert(a, b) && is_vert(b, c)) || (is_horz(a, b) && is_horz(b, c))) { trimmed.push(b); }
    }
    trimmed.push(*ortho.last().unwrap());
    // 3. collapse micro jogs (V-H-V / H-V-H whose short leg is under 20)
    let mut clean: Vec<Point> = vec![trimmed[0]];
    for i in 1..trimmed.len().saturating_sub(1) {
        let a = *clean.last().unwrap();
        let b = trimmed[i];
        let c = trimmed[i + 1];
        let (v1, v2) = (is_vert(a, b), is_vert(b, c));
        if v1 != v2 {
            let (d1, d2) = (dist(a, b), dist(b, c));
            if d1 < THRESHOLD || d2 < THRESHOLD {
                if d2 < d1 {
                    // absorb leg 2: pull c onto the axis of a-b
                    if v1 { trimmed[i + 1][0] = a[0]; } else { trimmed[i + 1][1] = a[1]; }
                } else {
                    // absorb leg 1: slide the first leg onto the axis of b-c.
                    // Upstream walks back over the points on a's axis, but `a`
                    // is the last of them and moves first, so only it moves
                    let last = clean.last_mut().unwrap();
                    if v2 { last[0] = b[0]; } else { last[1] = b[1]; }
                }
                // b is gone
                continue;
            }
        }
        clean.push(b);
    }
    clean.push(*trimmed.last().unwrap());
    clean
}
