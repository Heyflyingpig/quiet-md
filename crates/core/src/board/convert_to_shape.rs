//! The draw-to-shape tool's recognizer, after Excalidraw
//! `element/src/convertToShape.ts` (a moment-based shape recognizer) and the
//! commit of `excalidraw/components/App.drawshape.ts` (`finalize`,
//! `maybeUpgradeLineToArrow`, `bindRecognizedArrow`) @ 3a317b5. The trail
//! itself (`drawShapeTrail.ts`, an animated laser trail) is the app's; its
//! points are the raw pointer positions (`originalPoints`), as upstream's.
//!
//! Rectangle vs. diamond is deliberately *not* rotation invariant (a 45°
//! rectangle is a diamond), as upstream. Left out: the `window.LAST_POINTS`
//! debug hook.

use super::app_state::{AppState, StrokeRoundness};
use super::binding::{BindingHooks, BindingStore, MovePointsOpts, PointUpdate, PointsPositionUpdates, bind_binding_element, move_points, update_bound_point};
use super::bounds::{Bounds, get_bounds_from_points, get_element_absolute_coords, get_point_at_index_global_coordinates};
use super::collision::get_hovered_element_for_binding;
use super::linear::get_normalize_element_points_and_coords;
use super::math::*;
use super::new_element::{ElementOpts, new_arrow_element, new_element, new_linear_element};
use super::types::{BindMode, Element, ElementType, Roundness, StartOrEnd, roundness};
use super::utils::ElementsMap;

/// What a stroke reads as (`Shape`): Freedraw when nothing fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape { Rectangle, Diamond, Ellipse, Arrow, Line, Freedraw }

impl Shape {
    pub fn as_str(self) -> &'static str {
        match self { Shape::Rectangle => "rectangle", Shape::Diamond => "diamond", Shape::Ellipse => "ellipse", Shape::Arrow => "arrow", Shape::Line => "line", Shape::Freedraw => "freedraw" }
    }
}

/// `ShapeRecognitionResult` (the points are the caller's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeRecognition { pub ty: Shape, pub bounding_box: Bounds }

/// `ELEMENT_PENDING_DRAW_SHAPE_OPACITY`: the live preview's opacity.
pub const ELEMENT_PENDING_DRAW_SHAPE_OPACITY: f64 = 70.;
/// `RESAMPLE_N`: every stroke is resampled to this many points first.
const RESAMPLE_N: usize = 64;
/// `RECOGNITION_MIN_SCREEN_SIZE` (screen px): a smaller stroke is a scribble.
const RECOGNITION_MIN_SCREEN_SIZE: f64 = 25.;
/// `CLOSED_GAP_MAX_RATIO`: endpoints farther apart than this share of the
/// path length make an open stroke (a line or an arrow).
const CLOSED_GAP_MAX_RATIO: f64 = 0.15;
/// `LINEAR_MAX_ELONGATION`.
const LINEAR_MAX_ELONGATION: f64 = 0.25;
/// `ARROWHEAD_ZONE_RATIO`: the share of start→tip around the tip exempt
/// from the shaft straightness check.
const ARROWHEAD_ZONE_RATIO: f64 = 0.5;
/// `LINEAR_MAX_SHAFT_DEVIATION`.
const LINEAR_MAX_SHAFT_DEVIATION: f64 = 0.15;
/// `ARROW_MIN_SKEW`: an arrowhead's mass skews the major axis.
const ARROW_MIN_SKEW: f64 = 0.3;
/// `CLOSED_SHAPE_MAX_DISTANCE` (in prototype tolerances).
const CLOSED_SHAPE_MAX_DISTANCE: f64 = 1.5;
/// `TURN_WINDOW` (resampled points).
const TURN_WINDOW: usize = 3;
const HULL_FILL_RATIO_TOLERANCE: f64 = 0.2;
const CORNER_TURN_SHARE_TOLERANCE: f64 = 0.2;
const KURTOSIS_PRODUCT_TOLERANCE: f64 = 0.7;

// ---- feature extraction

/// `resample`: `n` points evenly spaced along the stroke.
pub fn resample(pts: &[Point], n: usize) -> Vec<Point> {
    let mut total = 0.;
    for i in 1..pts.len() { total += (pts[i][0] - pts[i - 1][0]).hypot(pts[i][1] - pts[i - 1][1]); }
    let interval = total / (n - 1) as f64;
    let mut accumulated = 0.;
    let mut out = vec![pts[0]];
    let mut prev = pts[0];
    for &cur in &pts[1..] {
        let seg = (cur[0] - prev[0]).hypot(cur[1] - prev[1]);
        if accumulated + seg >= interval {
            let mut remaining = interval - accumulated;
            while remaining <= seg + 1e-10 {
                let t = remaining / seg;
                let p = [prev[0] + t * (cur[0] - prev[0]), prev[1] + t * (cur[1] - prev[1])];
                out.push(p);
                if out.len() == n { return out; }
                prev = p;
                remaining += interval;
            }
            accumulated = seg - (remaining - interval);
        } else {
            accumulated += seg;
        }
        prev = cur;
    }
    while out.len() < n { out.push(pts[pts.len() - 1]); }
    out
}

/// `StrokeFeatures`: a stroke in terms that don't depend on where or how big
/// it was drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StrokeFeatures {
    /// Endpoint gap over path length (~0: back at the start).
    pub gap_ratio: f64,
    pub elongation: f64,
    /// Skew along the oriented major axis (≤ 0 by construction).
    pub major_skew: f64,
    /// Convex hull area over the bounding box's: ~1 rectangle, ~π/4 ellipse, ~1/2 diamond.
    pub hull_fill_ratio: f64,
    /// Share of the turning in the 4 strongest corners: ~1 quadrilateral, ~0.5 ellipse.
    pub corner_turn_share: f64,
    /// x kurtosis × y kurtosis: ~1.83 rectangle, 2.25 ellipse, 3.24 diamond.
    pub kurtosis_product: f64,
    /// The farthest stray from the start→tip chord over its length (the tip's zone exempt).
    pub shaft_deviation_ratio: f64,
}

fn shaft_deviation_ratio(pts: &[Point]) -> f64 {
    let start = pts[0];
    let (mut tip, mut tip_distance) = (start, 0.);
    for &p in pts {
        let d = (p[0] - start[0]).hypot(p[1] - start[1]);
        if d > tip_distance { tip_distance = d; tip = p; }
    }
    if tip_distance == 0. { return 0.; }
    let chord = [start, tip];
    let mut max = 0f64;
    for &p in pts {
        if (p[0] - tip[0]).hypot(p[1] - tip[1]) <= ARROWHEAD_ZONE_RATIO * tip_distance { continue; }
        max = max.max(distance_to_line_segment(p, chord));
    }
    max / tip_distance
}

/// `windowedTurns`: the turn at each point between chords `TURN_WINDOW`
/// away (not wrapping around: a closing overshoot isn't a corner).
fn windowed_turns(pts: &[Point]) -> Vec<f64> {
    let mut out = vec![];
    if pts.len() <= 2 * TURN_WINDOW { return out; }
    for i in TURN_WINDOW..pts.len() - TURN_WINDOW {
        let ([ax, ay], [bx, by], [cx, cy]) = (pts[i - TURN_WINDOW], pts[i], pts[i + TURN_WINDOW]);
        let (v1x, v1y, v2x, v2y) = (bx - ax, by - ay, cx - bx, cy - by);
        out.push((v1x * v2y - v1y * v2x).atan2(v1x * v2x + v1y * v2y).abs());
    }
    out
}

/// `cornerTurnShare`: the 4 strongest turn peaks, each taking its
/// ±`TURN_WINDOW` neighborhood, over the total turning.
fn corner_turn_share(pts: &[Point]) -> f64 {
    let turns = windowed_turns(pts);
    let total: f64 = turns.iter().sum();
    if total == 0. { return 0.; }
    let mut taken = vec![false; turns.len()];
    let mut top4 = 0.;
    for _ in 0..4 {
        let (mut peak, mut peak_turn) = (None, 0.);
        for (i, &t) in turns.iter().enumerate() { if !taken[i] && t > peak_turn { peak_turn = t; peak = Some(i); } }
        let Some(peak) = peak else { break };
        for i in peak.saturating_sub(TURN_WINDOW)..=peak + TURN_WINDOW {
            if i < turns.len() && !taken[i] { top4 += turns[i]; taken[i] = true; }
        }
    }
    top4 / total
}

/// `extractFeatures` (resampled first: moments would otherwise follow the
/// pointer's speed).
pub fn extract_features(points: &[Point]) -> StrokeFeatures {
    let pts = resample(points, RESAMPLE_N);
    let mut path = 0.;
    for i in 1..pts.len() { path += (pts[i][0] - pts[i - 1][0]).hypot(pts[i][1] - pts[i - 1][1]); }
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    let gap = (last[0] - first[0]).hypot(last[1] - first[1]);
    let axes = orient_principal_axes(&pts, principal_axes(&pts));
    let major: Vec<f64> = principal_coords(&pts, &axes, 1.).iter().map(|p| p[0]).collect();
    let hull = convex_hull(&pts);
    let [min_x, min_y, max_x, max_y] = get_bounds_from_points(&pts, 0.);
    let box_area = (max_x - min_x) * (max_y - min_y);
    let xs: Vec<f64> = pts.iter().map(|p| p[0]).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p[1]).collect();
    StrokeFeatures {
        gap_ratio: if path > 0. { gap / path } else { 0. },
        elongation: elongation(&axes),
        major_skew: skewness(&major),
        hull_fill_ratio: if box_area > 0. { polygon_area(&hull, PRECISION) / box_area } else { 0. },
        corner_turn_share: corner_turn_share(&pts),
        kurtosis_product: kurtosis(&xs) * kurtosis(&ys),
        shaft_deviation_ratio: shaft_deviation_ratio(&pts),
    }
}

// ---- classification

/// `CLOSED_SHAPE_PROTOTYPES`: (type, hull fill, corner turn share, kurtosis product).
const CLOSED_SHAPE_PROTOTYPES: [(Shape, f64, f64, f64); 3] = [
    (Shape::Rectangle, 1., 0.95, 1.83),
    (Shape::Diamond, 0.5, 0.95, 3.24),
    (Shape::Ellipse, std::f64::consts::FRAC_PI_4, 0.55, 2.25),
];

/// `classifyClosedStroke`: the nearest prototype, or freedraw when it's too far.
fn classify_closed_stroke(f: &StrokeFeatures) -> Shape {
    let (mut best, mut best_distance) = (Shape::Freedraw, CLOSED_SHAPE_MAX_DISTANCE);
    for (ty, hull, corner, kurt) in CLOSED_SHAPE_PROTOTYPES {
        let a = (f.hull_fill_ratio - hull) / HULL_FILL_RATIO_TOLERANCE;
        let b = (f.corner_turn_share - corner) / CORNER_TURN_SHARE_TOLERANCE;
        let c = (f.kurtosis_product - kurt) / KURTOSIS_PRODUCT_TOLERANCE;
        // `Math.hypot` of three
        let d = (a * a + b * b + c * c).sqrt();
        if d < best_distance { best_distance = d; best = ty; }
    }
    best
}

/// `classifyOpenStroke`: a line, or an arrow when the head skews it; freedraw when not straight.
fn classify_open_stroke(f: &StrokeFeatures) -> Shape {
    if f.elongation > LINEAR_MAX_ELONGATION || f.shaft_deviation_ratio > LINEAR_MAX_SHAFT_DEVIATION { return Shape::Freedraw; }
    if f.major_skew.abs() >= ARROW_MIN_SKEW { Shape::Arrow } else { Shape::Line }
}

pub fn classify(f: &StrokeFeatures) -> Shape {
    if f.gap_ratio > CLOSED_GAP_MAX_RATIO { classify_open_stroke(f) } else { classify_closed_stroke(f) }
}

/// `getArrowEndpoint`: the input point nearest the bounding box's perimeter
/// point (corners and edge midpoints) farthest from the start.
fn get_arrow_endpoint(points: &[Point], [min_x, min_y, max_x, max_y]: Bounds, start: Point) -> Point {
    let last = points[points.len() - 1];
    if max_x - min_x == 0. && max_y - min_y == 0. { return last; }
    let (mx, my) = ((min_x + max_x) / 2., (min_y + max_y) / 2.);
    let perimeter = [[min_x, min_y], [mx, min_y], [max_x, min_y], [max_x, my], [max_x, max_y], [mx, max_y], [min_x, max_y], [min_x, my]];
    let (mut ideal_dist, mut ideal) = (-1., [max_x, max_y]);
    for p in perimeter {
        let d = (p[0] - start[0]).hypot(p[1] - start[1]);
        if d > ideal_dist { ideal_dist = d; ideal = p; }
    }
    let (mut best_dist, mut best) = (f64::INFINITY, last);
    for &p in points {
        let d = (p[0] - ideal[0]).hypot(p[1] - ideal[1]);
        if d < best_dist { best_dist = d; best = p; }
    }
    best
}

// ---- public

/// `recognizeShape`: what `points` (scene) read as at `zoom`; an arrow
/// preview stays an arrow or nothing (`previous_is_arrow`).
pub fn recognize_shape(points: &[Point], previous_is_arrow: bool, zoom: f64) -> ShapeRecognition {
    let bounding_box = get_bounds_from_points(points, 0.);
    let [min_x, min_y, max_x, max_y] = bounding_box;
    let max_dim = (max_x - min_x).max(max_y - min_y);
    if points.len() < 3 || max_dim * zoom < RECOGNITION_MIN_SCREEN_SIZE { return ShapeRecognition { ty: Shape::Freedraw, bounding_box }; }
    let recognized = classify(&extract_features(points));
    let ty = if previous_is_arrow && recognized != Shape::Arrow { Shape::Freedraw } else { recognized };
    ShapeRecognition { ty, bounding_box }
}

/// The current item's style, as `convertToShape` gives every shape.
fn opts(a: &AppState, ty: ElementType, x: f64, y: f64, frame_id: Option<String>) -> ElementOpts {
    let roundness = (a.current_item_roundness == StrokeRoundness::Round)
        .then(|| Roundness { kind: if ty.uses_adaptive_radius() { roundness::ADAPTIVE_RADIUS } else { roundness::PROPORTIONAL_RADIUS }, value: None });
    ElementOpts {
        frame_id, roundness, roughness: a.current_item_roughness, background_color: a.current_item_background_color.clone(),
        stroke_color: a.current_item_stroke_color.clone(), fill_style: a.current_item_fill_style, opacity: a.current_item_opacity,
        stroke_style: a.current_item_stroke_style, stroke_width: a.current_item_stroke_width(false), ..ElementOpts::at(x, y)
    }
}

/// The points normalized (`getNormalizeElementPointsAndCoords`). Upstream
/// leaves a recognized line's width and height at 0; they are set from the
/// points here, as any later change of the element sets them.
fn normalized(mut e: Element) -> Element {
    let (points, x, y) = get_normalize_element_points_and_coords(&e);
    let b = get_bounds_from_points(&points, 0.);
    (e.x, e.y, e.width, e.height) = (x, y, b[2] - b[0], b[3] - b[1]);
    if let Some(p) = e.points_mut() { *p = points; }
    e
}

/// `convertToShape`: the element `points` (scene, the raw stroke) read as,
/// in the current item's style, in the frame that holds its bounding box;
/// None for freedraw. `previous_is_arrow`: the live preview is an arrow.
pub fn convert_to_shape(points: &[Point], a: &AppState, map: &dyn ElementsMap, frames: &[&Element], previous_is_arrow: bool) -> Option<Element> {
    let r = recognize_shape(points, previous_is_arrow, a.zoom);
    let [min_x, min_y, max_x, max_y] = r.bounding_box;
    let frame_id = frames.iter().find(|f| {
        let [fx1, fy1, fx2, fy2, ..] = get_element_absolute_coords(f, map, false);
        fx1 <= min_x && fy1 <= min_y && fx2 >= max_x && fy2 >= max_y
    }).map(|f| f.id.clone());
    let start = points[0];
    match r.ty {
        Shape::Rectangle | Shape::Diamond | Shape::Ellipse => {
            let ty = match r.ty { Shape::Rectangle => ElementType::Rectangle, Shape::Diamond => ElementType::Diamond, _ => ElementType::Ellipse };
            Some(new_element(ty, ElementOpts { width: max_x - min_x, height: max_y - min_y, ..opts(a, ty, min_x, min_y, frame_id) }))
        }
        Shape::Arrow => {
            let end = get_arrow_endpoint(points, r.bounding_box, start);
            let local = vec![[0., 0.], [end[0] - start[0], end[1] - start[1]]];
            // too short for an arrow: a line (the shape key stays "arrow" for the style, as upstream)
            if (end[0] - start[0]).hypot(end[1] - start[1]) < 60. {
                return Some(normalized(new_linear_element(opts(a, ElementType::Line, start[0], start[1], frame_id), local, None)));
            }
            Some(normalized(new_arrow_element(opts(a, ElementType::Arrow, start[0], start[1], frame_id), local, a.current_item_start_arrowhead, a.current_item_end_arrowhead, false, None)))
        }
        Shape::Line => {
            let end = points[points.len() - 1];
            let local = vec![[0., 0.], [end[0] - start[0], end[1] - start[1]]];
            Some(normalized(new_linear_element(opts(a, ElementType::Line, start[0], start[1], frame_id), local, None)))
        }
        Shape::Freedraw => None,
    }
}

/// `isDrawShapePreviewEqual`: the same type, box and points.
pub fn is_draw_shape_preview_equal(a: Option<&Element>, b: &Element) -> bool {
    let Some(a) = a else { return false };
    if a.ty() != b.ty() || a.x != b.x || a.y != b.y || a.width != b.width || a.height != b.height || a.angle != b.angle { return false; }
    a.points() == b.points()
}

/// The live preview while sketching (`convertToShapeHandlePointerMoveFromPointerDown`):
/// the recognized shape, translucent, keeping `prev`'s id while the type
/// stays; None for lines (nearly every stroke reads as one early on) and freedraw.
pub fn draw_shape_preview(points: &[Point], a: &AppState, map: &dyn ElementsMap, frames: &[&Element], prev: Option<&Element>) -> Option<Element> {
    if points.len() < 3 { return prev.cloned(); }
    let e = convert_to_shape(points, a, map, frames, prev.is_some_and(|p| p.is_arrow()))?;
    if e.is_line() { return None; }
    let mut next = e;
    if let Some(p) = prev.filter(|p| p.ty() == next.ty()) { next.id = p.id.clone(); next.created = p.created; }
    next.seed = 1;
    next.opacity = ELEMENT_PENDING_DRAW_SHAPE_OPACITY;
    Some(if is_draw_shape_preview_equal(prev, &next) { prev.cloned().unwrap_or(next) } else { next })
}

/// `maybeUpgradeLineToArrow`: a line from or to a bindable element (but
/// not inside a single one) was meant as a connector: the arrow it becomes.
pub fn maybe_upgrade_line_to_arrow(line: &Element, elements: &[Element], map: &dyn ElementsMap, a: &AppState) -> Option<Element> {
    let hit = |i: isize| get_hovered_element_for_binding(get_point_at_index_global_coordinates(line, i, map), elements, map, a.zoom).map(|e| e.id.clone());
    let (s, e) = (hit(0), hit(-1));
    if (s.is_none() && e.is_none()) || s == e { return None; }
    let o = ElementOpts {
        width: line.width, height: line.height, group_ids: line.group_ids.clone(), frame_id: line.frame_id.clone(), angle: line.angle,
        stroke_color: line.stroke_color.clone(), background_color: line.background_color.clone(), fill_style: line.fill_style, roughness: line.roughness,
        opacity: line.opacity, stroke_style: line.stroke_style, stroke_width: line.stroke_width, ..ElementOpts::at(line.x, line.y)
    };
    Some(new_arrow_element(o, line.points().unwrap_or(&[]).to_vec(), None, a.current_item_end_arrowhead, false, None))
}

/// `bindRecognizedArrow`: each end over a bindable element binds to it,
/// orbiting (on the outline) unless both are over the same one (inside);
/// orbit-bound ends are then pulled onto the outlines.
pub fn bind_recognized_arrow(arrow_id: &str, store: &mut dyn BindingStore, elements: &[Element], a: &AppState, hooks: &dyn BindingHooks) {
    let Some(arrow) = store.get_element(arrow_id).cloned() else { return };
    let ends: Vec<(StartOrEnd, Point, Option<String>)> = [(StartOrEnd::Start, 0isize), (StartOrEnd::End, -1)].into_iter().map(|(s, i)| {
        let p = get_point_at_index_global_coordinates(&arrow, i, store);
        (s, p, get_hovered_element_for_binding(p, elements, store, a.zoom).map(|e| e.id.clone()))
    }).collect();
    let same = ends[0].2.is_some() && ends[0].2 == ends[1].2;
    let midpoint = a.is_midpoint_snapping_enabled && !a.grid_mode_enabled;
    for (s, p, t) in &ends {
        if let Some(t) = t { bind_binding_element(arrow_id, t, if same { BindMode::Inside } else { BindMode::Orbit }, *s, store, a.zoom, Some(*p), a.is_binding_enabled, midpoint); }
    }
    if same { return; }
    let mut updates = PointsPositionUpdates::new();
    for (s, _, t) in &ends {
        let (Some(t), Some(arrow)) = (t, store.get_element(arrow_id).cloned()) else { continue };
        let Some(target) = store.get_element(t).cloned() else { continue };
        let b = arrow.linear().and_then(|l| if *s == StartOrEnd::Start { l.start_binding.clone() } else { l.end_binding.clone() });
        if let Some(p) = update_bound_point(&arrow, *s, b.as_ref(), &target, store, false) {
            updates.insert(if *s == StartOrEnd::Start { 0 } else { arrow.points().map_or(1, |q| q.len() - 1) }, PointUpdate::at(p));
        }
    }
    if !updates.is_empty() { move_points(arrow_id, store, &updates, None, &MovePointsOpts::default(), hooks); }
}

/// `AppDrawShape.finalize`: the sketch (its preview, else what it reads as)
/// inserted with a fresh seed and the current opacity, a line meant as a
/// connector made an arrow, an arrow's ends bound; the new element's id.
/// Not selected (the tool stays on, the panel keeps the tool's defaults).
pub fn finalize_draw_shape(scene: &mut super::scene::Scene, points: &[Point], preview: Option<&Element>, a: &AppState, hooks: &dyn BindingHooks) -> Option<String> {
    if points.len() < 3 { return None; }
    let detected = match preview {
        Some(p) => p.clone(),
        None => {
            let all = scene.elements_including_deleted();
            let frames: Vec<&Element> = all.iter().filter(|e| !e.is_deleted && e.is_frame_like()).collect();
            convert_to_shape(points, a, scene, &frames, false)?
        }
    };
    let mut e = detected;
    e.seed = super::random::random_integer();
    e.opacity = a.current_item_opacity;
    let live: Vec<Element> = scene.non_deleted_elements().cloned().collect();
    if a.is_binding_enabled && e.is_line() && let Some(arrow) = maybe_upgrade_line_to_arrow(&e, &live, scene, a) { e = arrow; }
    let (id, arrow) = (e.id.clone(), e.is_arrow());
    scene.insert_element(e);
    if a.is_binding_enabled && arrow { bind_recognized_arrow(&id, scene, &live, a, hooks); }
    Some(id)
}
