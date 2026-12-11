//! The bucket fill geometry: upstream Excalidraw
//! element/tests/bucketFill.test.ts @ 3a317b5 translated with its inputs and
//! expected values. Elements are built as `API.createElement` does in
//! upstream's test environment (sharp corners, transparent background, solid
//! fill, stroke width 2, seed 1; lines default to 100x100).
//!
//! Adapted, with reasons:
//! - "bounds bridge-grid indexing for scene-spanning edges" spies on
//!   `Map.prototype.set` to count spatial-grid buckets (<= 512); we can't
//!   spy on our hash maps, so only its fill result is checked.
//! - "does not re-enumerate dense segment pairs" ran under a 2s vitest
//!   timeout; here it asserts the same 2s on the clock.
//! - `toBeCloseTo(v, d)` is `|a - v| < 10^-d / 2`, as in jest.

use fdl_core::board::bucket_fill::*;
use fdl_core::board::math::{Point, Segment, distance_to_line_segment, polygon_includes_point};
use fdl_core::board::new_element::*;
use fdl_core::board::shape::get_freedraw_stroke_center_points;
use fdl_core::board::text_measure::TestMeasure;
use fdl_core::board::types::*;
use std::f64::consts::PI;

fn o(x: f64, y: f64, w: f64, h: f64) -> ElementOpts { ElementOpts { x, y, width: w, height: h, seed: Some(1), ..Default::default() } }
fn shape(ty: ElementType, x: f64, y: f64, w: f64, h: f64, f: impl FnOnce(&mut ElementOpts)) -> Element {
    let mut opts = o(x, y, w, h);
    f(&mut opts);
    new_element(ty, opts)
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Element { shape(ElementType::Rectangle, x, y, w, h, |_| {}) }
fn rect_with(x: f64, y: f64, w: f64, h: f64, f: impl FnOnce(&mut ElementOpts)) -> Element { shape(ElementType::Rectangle, x, y, w, h, f) }
fn line(x: f64, y: f64, pts: &[Point]) -> Element { new_linear_element(o(x, y, 100., 100.), pts.to_vec(), None) }
fn line_with(x: f64, y: f64, pts: &[Point], polygon: bool, f: impl FnOnce(&mut ElementOpts)) -> Element {
    let mut opts = o(x, y, 100., 100.);
    f(&mut opts);
    new_linear_element(opts, pts.to_vec(), Some(polygon))
}
fn freedraw(pts: Vec<Point>, w: f64, h: f64) -> Element { new_free_draw_element(o(0., 0., w, h), pts, vec![], true, None) }
fn text(x: f64, y: f64, s: &str, f: impl FnOnce(&mut ElementOpts)) -> Element {
    let mut opts = o(x, y, 0., 0.);
    f(&mut opts);
    let mut e = new_text_element(TextOpts { text: s.into(), ..Default::default() }, opts, &TestMeasure);
    (e.width, e.height) = (100., 100.);
    e
}
fn adaptive() -> Option<Roundness> { Some(Roundness { kind: roundness::ADAPTIVE_RADIUS, value: None }) }
fn proportional() -> Option<Roundness> { Some(Roundness { kind: roundness::PROPORTIONAL_RADIUS, value: None }) }
/// A closed square ring of `size` at the origin.
fn square(size: f64) -> Vec<Point> { vec![[0., 0.], [size, 0.], [size, size], [0., size], [0., 0.]] }

fn compute_with(els: &[Element], p: Point, opts: BucketFillOptions) -> Result<BucketFillGeometry, BucketFillFailureReason> { compute_bucket_fill_polygon(p, els, &els.to_vec(), &opts) }
fn compute(els: &[Element], p: Point) -> Result<BucketFillGeometry, BucketFillFailureReason> { compute_with(els, p, BucketFillOptions::default()) }
fn ok(els: &[Element], p: Point) -> BucketFillGeometry { compute(els, p).expect("a fill") }

/// The test file's own shoelace area.
fn area(pts: &[Point]) -> f64 {
    let mut a = 0.;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() { a += (pts[j][0] + pts[i][0]) * (pts[j][1] - pts[i][1]); j = i; }
    (a / 2.).abs()
}
fn close(a: f64, e: f64, digits: i32) { assert!((a - e).abs() < 10f64.powi(-digits) / 2., "{a} not close to {e} ({digits} digits)"); }
fn is_closed(pts: &[Point]) -> bool { pts.len() > 3 && pts[0] == pts[pts.len() - 1] }
fn below(e: &Element) -> BucketFillInsertion { BucketFillInsertion { placement: Placement::Below, element_id: e.id.clone() } }
fn above(e: &Element) -> BucketFillInsertion { BucketFillInsertion { placement: Placement::Above, element_id: e.id.clone() } }
fn between(a: f64, lo: f64, hi: f64) { assert!(a > lo && a < hi, "{a} not in ({lo}, {hi})"); }

/// `materializeFill`: the line the app would create for a computed fill.
fn materialize_fill(pts: &[Point]) -> Element {
    let min_x = pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let min_y = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_x = pts.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    let max_y = pts.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    new_linear_element(ElementOpts { background_color: "#ffc9c9".into(), stroke_color: "transparent".into(), ..o(min_x, min_y, max_x - min_x, max_y - min_y) },
        pts.iter().map(|p| [p[0] - min_x, p[1] - min_y]).collect(), Some(true))
}

/// Dense (~10px) points along the corners, as drawing input arrives.
fn dense(corners: &[Point], last: Point) -> Vec<Point> {
    let mut pts = vec![];
    for c in 0..corners.len() - 1 {
        let ([ax, ay], [bx, by]) = (corners[c], corners[c + 1]);
        let steps = ((bx - ax).hypot(by - ay) / 10.).ceil() as usize;
        for s in 0..steps { pts.push([ax + (bx - ax) * s as f64 / steps as f64, ay + (by - ay) * s as f64 / steps as f64]); }
    }
    pts.push(last);
    pts
}

#[test]
fn fills_a_simple_rectangle() {
    let r = rect(0., 0., 100., 100.);
    let els = [r.clone()];
    let res = ok(&els, [50., 50.]);
    assert_eq!(res.owner_id.as_deref(), Some(r.id.as_str()));
    assert!(res.boundary_element_ids.is_empty());
    // transparent owner => the fill goes below it
    assert_eq!(res.insertion, below(&r));
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 10000., -1);
}

#[test]
fn fills_a_rotated_rectangle() {
    let els = [rect_with(0., 0., 100., 100., |o| o.angle = PI / 5.)];
    let res = ok(&els, [50., 50.]);
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 10000., -1);
}

#[test]
fn fills_an_ellipse_with_bounded_point_count() {
    let els = [shape(ElementType::Ellipse, 0., 0., 100., 100., |_| {})];
    let res = ok(&els, [50., 50.]);
    assert!(is_closed(&res.scene_points));
    // r=50 circle ~ 7854; the simplified polygon is slightly smaller
    between(area(&res.scene_points), 7000., 7900.);
    assert!(res.scene_points.len() <= 64 && res.scene_points.len() > 6);
}

#[test]
fn fills_a_curved_line_polygon_along_its_smoothed_path() {
    let points = [[0., 50.], [35., 0.], [100., 20.], [90., 80.], [30., 100.], [0., 50.]];
    let els = [line_with(0., 0., &points, true, |o| o.roundness = proportional())];
    let res = ok(&els, [50., 50.]);
    // the curve bulges away from the sparse polyline: some vertex is clearly
    // off every chord
    let chords: Vec<Segment> = points.windows(2).map(|w| [w[0], w[1]]).collect();
    let max_dev = res.scene_points.iter().map(|&v| chords.iter().map(|&c| distance_to_line_segment(v, c)).fold(f64::INFINITY, f64::min)).fold(f64::NEG_INFINITY, f64::max);
    assert!(max_dev > 2., "{max_dev}");
}

#[test]
fn fills_a_diamond() {
    // regression: a sharp diamond still has tiny corner arcs whose dense
    // sub-epsilon segments used to disconnect the outline
    let els = [shape(ElementType::Diamond, 0., 0., 200., 150., |_| {})];
    let res = ok(&els, [100., 75.]);
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 15000., -3);
}

#[test]
fn fills_a_freedraw_loop_with_a_closure_gap() {
    let pts = dense(&[[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., 5.]], [0., 5.]);
    let els = [freedraw(pts, 100., 100.)];
    let res = ok(&els, [50., 50.]);
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 10000., -3);
}

#[test]
fn fills_an_exactly_closed_freedraw_loop() {
    let pts = dense(&[[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., 0.]], [0., 0.]);
    let els = [freedraw(pts, 100., 100.)];
    let res = ok(&els, [50., 50.]);
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 10000., -3);
}

#[test]
fn fills_a_line_polygon() {
    let els = [line_with(0., 0., &[[0., 100.], [50., 0.], [100., 100.], [0., 100.]], true, |_| {})];
    let res = ok(&els, [50., 70.]);
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 5000., -3);
}

#[test]
fn fills_the_overlap_split_by_a_rectangle_below_the_owner() {
    let lower = rect(0., 0., 100., 100.);
    let owner = rect(50., 50., 100., 100.);
    let els = [lower.clone(), owner.clone()];
    let res = ok(&els, [75., 75.]);
    assert_eq!(res.owner_id.as_deref(), Some(owner.id.as_str()));
    assert!(res.boundary_element_ids.contains(&lower.id));
    // both participants transparent => below the lowest one
    assert_eq!(res.insertion, below(&lower));
    between(area(&res.scene_points), 2300., 2700.);
}

#[test]
fn fills_owner_minus_overlap_outside_the_overlap() {
    let els = [rect(0., 0., 100., 100.), rect(50., 50., 100., 100.)];
    let res = ok(&els, [130., 130.]);
    between(area(&res.scene_points), 7200., 7800.);
}

#[test]
fn ignores_outline_hidden_behind_an_opaque_element_on_top() {
    let hidden = rect(40., 40., 100., 100.);
    let owner = rect_with(0., 0., 100., 100., |o| o.background_color = "#ffd43b".into());
    let els = [hidden, owner.clone()];
    let res = ok(&els, [20., 20.]);
    assert_eq!(res.owner_id.as_deref(), Some(owner.id.as_str()));
    assert!(area(&res.scene_points) > 9000.);
}

#[test]
fn respects_outlines_visible_through_a_transparent_element_on_top() {
    let els = [rect(40., 40., 100., 100.), rect(0., 0., 100., 100.)];
    let res = ok(&els, [20., 20.]);
    between(area(&res.scene_points), 6000., 7000.);
}

#[test]
fn ignores_a_text_elements_never_rendered_background() {
    let els = [rect(0., 0., 100., 100.), text(80., 40., "test", |o| o.background_color = "#ffec99".into())];
    // upstream's 60x25 text box
    let mut els = els.to_vec();
    (els[1].width, els[1].height) = (60., 25.);
    let res = ok(&els, [50., 50.]);
    close(area(&res.scene_points), 10000., -1);
}

#[test]
fn hachure_fill_does_not_cover() {
    let owner = rect_with(0., 0., 100., 100., |o| { o.background_color = "#ffd43b".into(); o.fill_style = FillStyle::Hachure; });
    let els = [rect(40., 40., 100., 100.), owner];
    between(area(&ok(&els, [20., 20.]).scene_points), 6000., 7000.);
}

#[test]
fn semi_transparent_element_does_not_cover() {
    let owner = rect_with(0., 0., 100., 100., |o| { o.background_color = "#ffd43b".into(); o.opacity = 50.; });
    let els = [rect(40., 40., 100., 100.), owner];
    between(area(&ok(&els, [20., 20.]).scene_points), 6000., 7000.);
}

#[test]
fn partial_alpha_background_does_not_cover() {
    for bg in ["#ffd43b80", "rgba(255, 212, 59, 0.5)"] {
        let owner = rect_with(0., 0., 100., 100., |o| o.background_color = bg.into());
        let els = [rect(40., 40., 100., 100.), owner];
        between(area(&ok(&els, [20., 20.]).scene_points), 6000., 7000.);
    }
}

#[test]
fn fills_the_whole_top_element_when_clicking_an_opaque_overlap() {
    let lower = rect_with(0., 0., 100., 100., |o| o.background_color = "#ffd43b".into());
    let top = rect_with(50., 50., 100., 100., |o| o.background_color = "#ffd43b".into());
    let els = [lower, top.clone()];
    let res = ok(&els, [75., 75.]);
    assert_eq!(res.owner_id.as_deref(), Some(top.id.as_str()));
    assert!(area(&res.scene_points) > 9000.);
    // the opaque owner would hide a fill beneath it
    assert_eq!(res.insertion, above(&top));
}

#[test]
fn fills_a_rounded_owner_partially_covered_by_a_thin_opaque_overlap() {
    let owner = rect_with(180., 650., 240., 195., |o| { o.roundness = adaptive(); o.background_color = "#ffd43b".into(); });
    let sideways = rect_with(5., 690., 230., 160., |o| { o.roundness = adaptive(); o.background_color = "#ffd43b".into(); });
    let cover = rect_with(110., 510., 245., 145., |o| { o.roundness = adaptive(); o.background_color = "#a5d8ff".into(); });
    let els = [sideways, owner.clone(), cover];
    assert_eq!(ok(&els, [300., 740.]).owner_id.as_deref(), Some(owner.id.as_str()));
}

#[test]
fn fills_a_region_enclosed_only_by_open_lines() {
    let ls = [
        line(0., 0., &[[50., 0.], [100., 50.]]), line(0., 0., &[[100., 50.], [50., 100.]]),
        line(0., 0., &[[50., 100.], [0., 50.]]), line(0., 0., &[[0., 50.], [50., 0.]]),
    ];
    let res = ok(&ls, [50., 50.]);
    assert_eq!(res.owner_id, None);
    let mut ids = res.boundary_element_ids.clone();
    ids.sort();
    let mut want: Vec<String> = ls.iter().map(|l| l.id.clone()).collect();
    want.sort();
    assert_eq!(ids, want);
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 5000., -3);
}

#[test]
fn fills_a_loop_of_a_single_self_crossing_open_polyline() {
    let l = line(0., 0., &[[0., 0.], [100., 100.], [0., 100.], [100., 0.]]);
    let els = [l.clone()];
    let res = ok(&els, [50., 80.]);
    assert_eq!(res.owner_id, None);
    assert_eq!(res.boundary_element_ids, vec![l.id.clone()]);
    close(area(&res.scene_points), 2500., -3);
}

#[test]
fn fills_a_region_closed_by_an_open_line_against_a_shapes_outside_wall() {
    let r = rect(0., 0., 100., 100.);
    let l = new_linear_element(o(100., 20., 60., 60.), vec![[0., 0.], [60., 30.], [0., 60.]], None);
    let els = [r.clone(), l.clone()];
    let res = ok(&els, [115., 50.]);
    assert_eq!(res.owner_id, None);
    let mut ids = res.boundary_element_ids.clone();
    ids.sort();
    let mut want = vec![l.id.clone(), r.id.clone()];
    want.sort();
    assert_eq!(ids, want);
    close(area(&res.scene_points), 1800., -3);
}

#[test]
fn fills_only_the_clicked_lobe_of_a_figure_eight() {
    let els = [line_with(0., 0., &[[0., 0.], [100., 100.], [100., 0.], [0., 100.], [0., 0.]], true, |_| {})];
    close(area(&ok(&els, [17., 50.]).scene_points), 2500., -3);
}

#[test]
fn handles_a_line_retracing_the_owners_edge() {
    let r = rect(0., 0., 100., 100.);
    let retrace = new_linear_element(o(-50., 0., 200., 0.), vec![[0., 0.], [200., 0.]], None);
    let els = [r.clone(), retrace];
    let res = ok(&els, [50., 50.]);
    assert_eq!(res.owner_id.as_deref(), Some(r.id.as_str()));
    assert!(is_closed(&res.scene_points));
    close(area(&res.scene_points), 10000., -3);
}

#[test]
fn bridges_endpoint_gaps_up_to_gap_tolerance_without_distortion() {
    let els = [line(0., 0., &[[4., 0.], [96., 0.]]), line(0., 0., &[[100., 4.], [52., 96.]]), line(0., 0., &[[48., 96.], [0., 4.]])];
    let p = [50., 30.];
    let res = ok(&els, p);
    // gaps are closed by ADDING edges: every vertex lies (near) a stroke
    let strokes: [Segment; 3] = [[[4., 0.], [96., 0.]], [[100., 4.], [52., 96.]], [[48., 96.], [0., 4.]]];
    for &v in &res.scene_points {
        let d = strokes.iter().map(|&s| distance_to_line_segment(v, s)).fold(f64::INFINITY, f64::min);
        assert!(d <= 2., "{v:?} {d}");
    }
    assert!(compute_with(&els, p, BucketFillOptions { gap_tolerance: 2., ..Default::default() }).is_err());
}

#[test]
fn bridges_a_stroke_ending_short_of_a_long_edge_at_the_projection() {
    let chord = new_linear_element(o(6., 50., 88., 0.), vec![[0., 0.], [88., 0.]], None);
    let els = [rect(0., 0., 100., 100.), chord];
    between(area(&ok(&els, [50., 25.]).scene_points), 4500., 5500.);
}

#[test]
fn bounds_bridge_grid_indexing_for_scene_spanning_edges() {
    let chord = new_linear_element(o(6., 50., 88., 0.), vec![[0., 0.], [88., 0.]], None);
    let spanning = new_linear_element(o(-500_000., 105., 1_000_000., 0.), vec![[0., 0.], [1_000_000., 0.]], None);
    let els = [rect(0., 0., 100., 100.), chord, spanning];
    between(area(&ok(&els, [50., 25.]).scene_points), 4500., 5500.);
}

fn line_square(half: f64) -> Vec<Element> {
    let mk = |x: f64, y: f64, dx: f64, dy: f64| line(x, y, &[[0., 0.], [dx, dy]]);
    vec![mk(-half, -half, 2. * half, 0.), mk(half, -half, 0., 2. * half), mk(half, half, -2. * half, 0.), mk(-half, half, 0., -2. * half)]
}

#[test]
fn owner_less_fallback_keeps_expanding_past_an_empty_first_radius() {
    close(area(&ok(&line_square(1000.), [0., 0.]).scene_points), 4_000_000., -5);
}

#[test]
fn owner_less_fallback_accepts_a_complete_face_touching_the_frontier() {
    close(area(&ok(&line_square(508.), [0., 0.]).scene_points), 1016. * 1016., -4);
}

#[test]
fn a_fully_invisible_closed_element_cannot_own() {
    let els = [rect_with(0., 0., 100., 100., |o| { o.stroke_color = "transparent".into(); o.background_color = "transparent".into(); })];
    assert_eq!(compute(&els, [50., 50.]), Err(BucketFillFailureReason::NoOwner));
}

#[test]
fn no_owner_for_open_canvas() {
    assert_eq!(compute(&[], [10., 10.]), Err(BucketFillFailureReason::NoOwner));
}

#[test]
fn fails_outside_every_closed_shape() {
    assert!(compute(&[rect(0., 0., 50., 50.)], [500., 500.]).is_err());
}

#[test]
fn too_complex_over_the_segment_cap() {
    let res = compute_with(&[rect(0., 0., 100., 100.)], [50., 50.], BucketFillOptions { max_boundary_segments: 2, ..Default::default() });
    assert_eq!(res, Err(BucketFillFailureReason::TooComplex));
}

#[test]
fn does_not_re_enumerate_dense_segment_pairs() {
    let mut els = vec![rect(0., 0., 100., 100.)];
    for _ in 0..1000 { els.push(new_linear_element(o(-10., 50., 120., 0.), vec![[0., 0.], [120., 0.]], None)); }
    let t = std::time::Instant::now();
    let res = ok(&els, [50., 25.]);
    assert!(t.elapsed().as_secs_f64() < 2., "{:?}", t.elapsed());
    close(area(&res.scene_points), 5000., -1);
}

#[test]
fn fill_compatible_paint_never_becomes_the_owner() {
    let r = rect(0., 0., 100., 100.);
    // hachure, so it isn't an opaque coverer clipping the rect's outline
    let prior = line_with(0., 0., &square(100.), true, |o| { o.background_color = "#b2f2bb".into(); o.fill_style = FillStyle::Hachure; o.stroke_color = "transparent".into(); });
    let els = [r.clone(), prior];
    assert_eq!(ok(&els, [50., 50.]).owner_id.as_deref(), Some(r.id.as_str()));
}

#[test]
fn inserts_below_a_visible_non_contributor_inside_the_region() {
    let floating = line(30., 50., &[[0., 0.], [40., 0.]]);
    let els = [floating.clone(), rect(0., 0., 100., 100.)];
    assert_eq!(ok(&els, [10., 10.]).insertion, below(&floating));
}

#[test]
fn inserts_below_a_text_label_inside_the_region() {
    let label = text(30., 40., "hi", |_| {});
    let els = [label.clone(), rect(0., 0., 100., 100.)];
    assert_eq!(ok(&els, [10., 10.]).insertion, below(&label));
}

fn solid_paint(bg: &str) -> impl FnOnce(&mut ElementOpts) + '_ {
    move |o: &mut ElementOpts| { o.background_color = bg.into(); o.fill_style = FillStyle::Solid; o.stroke_color = "transparent".into(); }
}

#[test]
fn inserts_above_a_covering_non_participant() {
    let old = line_with(0., 0., &square(100.), true, solid_paint("#b2f2bb"));
    let splitter = line(-5., 50., &[[0., 0.], [110., 0.]]);
    let els = [old.clone(), rect(0., 0., 100., 100.), splitter];
    assert_eq!(ok(&els, [50., 25.]).insertion, above(&old));
}

#[test]
fn inserts_above_a_coverer_straddling_the_region_edge() {
    let l = line(-20., 100., &[[0., 0.], [240., 0.]]);
    let coverer = rect_with(160., 20., 100., 60., solid_paint("#ffc9c9"));
    let els = [l, coverer.clone(), rect(0., 0., 200., 200.)];
    assert_eq!(ok(&els, [170., 50.]).insertion, above(&coverer));
}

#[test]
fn inserts_above_an_opaque_coverer_away_from_the_click() {
    let l = line(-20., 100., &[[0., 0.], [240., 0.]]);
    let coverer = rect_with(150., 20., 110., 60., solid_paint("#a5d8ff"));
    let els = [l, coverer.clone(), rect(0., 0., 200., 200.)];
    assert_eq!(ok(&els, [60., 50.]).insertion, above(&coverer));
}

#[test]
fn an_opaque_prior_fill_hides_strokes_beneath_it() {
    let buried = line(-5., 50., &[[0., 0.], [110., 0.]]);
    let prior = line_with(0., 0., &square(100.), true, solid_paint("#b2f2bb"));
    let els = [buried.clone(), prior, rect(0., 0., 100., 100.)];
    let res = ok(&els, [50., 25.]);
    close(area(&res.scene_points), 10000., -2);
    assert!(!res.boundary_element_ids.contains(&buried.id));
}

#[test]
fn a_fill_does_not_clip_its_bounding_strokes_transparent_container_on_top() {
    let upper = rect_with(0., 0., 100., 100., |o| { o.roundness = adaptive(); o.background_color = "#ffd43b".into(); });
    let lower = rect_with(50., 50., 100., 100., |o| o.roundness = adaptive());
    let first = ok(&[upper.clone(), lower.clone()], [75., 75.]);
    between(area(&first.scene_points), 2000., 2600.);
    assert_eq!(first.insertion, above(&upper));
    let second = ok(&[upper, materialize_fill(&first.scene_points), lower], [120., 120.]);
    // the lower container minus the lens, not the whole container
    between(area(&second.scene_points), 6900., 7700.);
}

#[test]
fn a_fill_does_not_clip_its_bounding_strokes_opaque_container_on_top() {
    let lower = rect_with(50., 50., 100., 100., |o| o.roundness = adaptive());
    let upper = rect_with(0., 0., 100., 100., |o| { o.roundness = adaptive(); o.background_color = "#ffd43b".into(); });
    let first = ok(&[lower.clone(), upper.clone()], [75., 75.]);
    between(area(&first.scene_points), 9000., 10000.);
    assert_eq!(first.insertion, above(&upper));
    let second = ok(&[lower, upper, materialize_fill(&first.scene_points)], [120., 120.]);
    between(area(&second.scene_points), 6900., 7700.);
}

#[test]
fn is_restylable_fill_accepts_strokeless_bg_polygons_covering_the_region() {
    let r = rect(0., 0., 100., 100.);
    let pts = ok(std::slice::from_ref(&r), [50., 50.]).scene_points;
    let mk = |size: f64, f: &dyn Fn(&mut ElementOpts)| line_with(0., 0., &square(size), true, |o| { solid_paint("#b2f2bb")(o); f(o); });
    let fill = mk(100., &|_| {});
    assert!(is_restylable_fill(&fill, &pts, &vec![fill.clone(), r.clone()]));
    // given a visible stroke, it's an outline now
    let stroked = mk(100., &|o| o.stroke_color = "#1e1e1e".into());
    assert!(!is_restylable_fill(&stroked, &pts, &vec![stroked.clone(), r.clone()]));
    // a smaller region than the computed one
    let sub = mk(20., &|_| {});
    assert!(!is_restylable_fill(&sub, &pts, &vec![sub.clone(), r.clone()]));
    // a plain shape never is
    assert!(!is_restylable_fill(&r, &pts, &vec![r.clone()]));
}

#[test]
fn a_fill_given_a_visible_stroke_acts_as_a_boundary() {
    let stroked = line_with(50., 50., &square(100.), true, |o| { o.background_color = "#b2f2bb".into(); o.stroke_color = "#1e1e1e".into(); });
    let outer = rect(0., 0., 200., 200.);
    let els = [stroked.clone(), outer.clone()];
    let annulus = ok(&els, [25., 100.]);
    close(area(&annulus.scene_points), 30000., -2);
    assert!(annulus.boundary_element_ids.contains(&stroked.id));
    // ...but never an owner
    let inside = ok(&els, [100., 100.]);
    assert_eq!(inside.owner_id.as_deref(), Some(outer.id.as_str()));
    close(area(&inside.scene_points), 10000., -2);
}

const CIRCLE_POINTS: &[Point] = &[[240.,120.],[238.18,140.84],[232.76,161.04],[223.92,180.],[211.93,197.13],[197.13,211.93],[180.,223.92],[161.04,232.76],[140.84,238.18],[120.,240.],[99.16,238.18],[78.96,232.76],[60.,223.92],[42.87,211.93],[28.07,197.13],[16.08,180.],[7.24,161.04],[1.82,140.84],[0.,120.],[1.82,99.16],[7.24,78.96],[16.08,60.],[28.07,42.87],[42.87,28.07],[60.,16.08],[78.96,7.24],[99.16,1.82],[120.,0.],[140.84,1.82],[161.04,7.24],[180.,16.08],[197.13,28.07],[211.93,42.87],[223.92,60.],[232.76,78.96],[238.18,99.16],[239.93,115.81]];

fn dist_to_polyline(p: Point, poly: &[Point]) -> f64 {
    poly.windows(2).map(|w| distance_to_line_segment(p, [w[0], w[1]])).fold(f64::INFINITY, f64::min)
}

#[test]
fn fills_a_sparse_freedraw_along_its_smoothed_centerline() {
    let circle = freedraw(CIRCLE_POINTS.to_vec(), 240., 240.);
    let res = ok(std::slice::from_ref(&circle), [120., 120.]);
    let mut raw = CIRCLE_POINTS.to_vec();
    raw.push(CIRCLE_POINTS[0]);
    let mut smoothed = get_freedraw_stroke_center_points(&circle);
    smoothed.push(CIRCLE_POINTS[0]);
    // every vertex ON the smoothed centerline (RDP only drops vertices)...
    let from_smoothed = res.scene_points.iter().map(|&v| dist_to_polyline(v, &smoothed)).fold(0., f64::max);
    assert!(from_smoothed < 0.5, "{from_smoothed}");
    // ...and measurably off the raw chords
    let from_raw = res.scene_points.iter().map(|&v| dist_to_polyline(v, &raw)).fold(0., f64::max);
    assert!(from_raw > 1.5, "{from_raw}");
}

const BLOB_POINTS: &[Point] = &[[0.,0.],[0.,-0.3],[0.,-0.6],[-0.6,-0.6],[-2.1,-0.6],[-4.7,-0.6],[-7.9,-0.6],[-11.2,0.3],[-18.2,3.8],[-26.2,7.9],[-33.8,13.2],[-42.3,20.0],[-50.9,27.6],[-56.7,34.7],[-62.0,43.5],[-63.2,50.3],[-63.8,54.7],[-60.0,60.3],[-51.7,65.3],[-38.2,69.1],[-21.5,72.3],[-3.5,73.8],[16.5,75.0],[36.7,75.0],[66.7,75.0],[74.4,75.8],[76.1,75.8],[76.1,76.1],[75.6,76.7],[71.1,77.9],[59.7,80.5],[46.2,85.0],[33.5,89.1],[21.2,95.0],[12.6,101.1],[6.8,106.7],[4.4,112.6],[4.4,116.4],[5.6,119.9],[10.3,124.1],[18.8,127.3],[32.0,129.6],[47.3,131.7],[62.6,131.7],[80.5,131.7],[97.3,129.1],[114.4,126.4],[139.0,123.5],[147.0,122.0],[150.2,122.0],[152.9,121.7],[154.6,120.2],[155.8,118.5],[157.9,114.1],[162.0,104.9],[167.0,93.2],[172.3,81.4],[177.3,69.7],[181.4,60.6],[184.6,52.0],[186.4,46.2],[187.3,42.3],[187.8,39.7],[187.8,37.6],[187.8,36.2],[185.5,34.4],[181.1,32.0],[172.9,29.4],[158.7,25.0],[144.3,21.8],[128.2,19.1],[100.0,14.4],[90.8,13.2],[86.7,12.1],[85.8,11.5],[85.5,11.5],[85.5,11.2],[86.1,10.9],[87.6,9.7],[88.8,7.9],[89.4,6.5],[89.4,5.6],[89.4,4.4],[86.7,2.9],[81.4,1.5],[74.1,0.3],[62.6,-0.6],[50.9,-1.2],[42.0,-1.2],[31.7,-1.2],[23.2,-0.6],[17.1,0.6],[12.1,1.5],[9.7,2.1],[8.5,2.1],[7.9,2.1],[7.6,2.1],[7.3,2.1],[6.5,1.5],[4.7,0.],[1.8,-1.2],[-1.5,-2.4],[-5.6,-2.9],[-10.0,-3.8],[-14.7,-4.1],[-17.6,-4.4],[-21.5,-5.3],[-23.8,-5.6],[-25.6,-5.9],[-26.8,-6.2],[-27.0,-6.2],[-27.3,-6.2],[-27.3,-5.3],[-27.3,-4.4],[-26.8,-2.9],[-25.9,-1.5],[-24.7,-0.3],[-24.1,0.3],[-23.2,1.2],[-22.6,1.5],[-22.0,1.8],[-21.8,2.1],[-21.5,2.1],[-21.5,2.1]];

#[test]
fn fills_a_freedraw_whose_closure_only_exists_in_the_smoothed_stroke() {
    let els = [freedraw(BLOB_POINTS.to_vec(), 252., 138.)];
    assert!(area(&ok(&els, [126., 69.]).scene_points) > 15000.);
}

// islands (holes)

fn even_odd_contains(pts: &[Point], p: Point) -> bool { polygon_includes_point(p, pts) }

#[test]
fn punches_a_hole_for_an_island() {
    let (outer, inner) = (rect(0., 0., 200., 200.), rect(50., 50., 100., 100.));
    let res = ok(&[outer.clone(), inner.clone()], [25., 100.]);
    close(area(&res.scene_points), 30000., -2);
    assert!(is_closed(&res.scene_points));
    assert!(res.boundary_element_ids.contains(&inner.id));
    assert_eq!(res.insertion, below(&outer));
}

#[test]
fn clicking_inside_the_island_fills_just_the_island() {
    let inner = rect(50., 50., 100., 100.);
    let res = ok(&[rect(0., 0., 200., 200.), inner.clone()], [100., 100.]);
    assert_eq!(res.owner_id.as_deref(), Some(inner.id.as_str()));
    close(area(&res.scene_points), 10000., -2);
}

#[test]
fn subtracts_only_outermost_islands() {
    let els = [rect(0., 0., 300., 300.), rect(50., 50., 200., 200.), rect(100., 100., 100., 100.)];
    close(area(&ok(&els, [25., 150.]).scene_points), 90000. - 40000., -2);
}

#[test]
fn subtracts_a_subdivided_island_by_its_outside_contour() {
    let els = [rect(0., 0., 200., 200.), rect(50., 50., 100., 100.), line(50., 100., &[[0., 0.], [100., 0.]])];
    close(area(&ok(&els, [25., 100.]).scene_points), 30000., -2);
}

#[test]
fn an_island_connected_to_the_boundary_is_not_a_hole() {
    let els = [rect(0., 0., 200., 200.), rect(50., 50., 100., 100.), line(150., 100., &[[0., 0.], [50., 0.]])];
    close(area(&ok(&els, [25., 100.]).scene_points), 30000., -2);
}

#[test]
fn an_open_line_island_does_not_punch_a_hole() {
    let els = [rect(0., 0., 100., 100.), line(30., 50., &[[0., 0.], [40., 0.]])];
    close(area(&ok(&els, [10., 10.]).scene_points), 10000., -2);
}

#[test]
fn punches_multiple_sibling_islands() {
    let els = [rect(0., 0., 300., 300.), rect(30., 30., 80., 80.), rect(190., 190., 80., 80.)];
    let res = ok(&els, [150., 20.]);
    close(area(&res.scene_points), 90000. - 2. * 6400., -2);
    assert!(!even_odd_contains(&res.scene_points, [70., 70.]));
    assert!(!even_odd_contains(&res.scene_points, [230., 230.]));
    assert!(even_odd_contains(&res.scene_points, [150., 150.]));
}

#[test]
fn overlapping_islands_punch_their_union_regardless_of_order() {
    let outer = rect(0., 0., 400., 400.);
    let (a, b, c) = (rect(40., 100., 120., 80.), rect(140., 140., 120., 80.), rect(240., 100., 120., 80.));
    for order in [[&a, &b, &c, &outer], [&c, &b, &a, &outer], [&b, &a, &c, &outer]] {
        let els: Vec<Element> = order.iter().map(|e| (*e).clone()).collect();
        let res = ok(&els, [200., 30.]);
        // outer minus the union: 3 x (120 x 80) - two 20 x 40 lenses
        close(area(&res.scene_points), 160000. - (3. * 9600. - 2. * 800.), -2);
        assert!(!even_odd_contains(&res.scene_points, [150., 160.]));
        assert!(!even_odd_contains(&res.scene_points, [80., 140.]));
        assert!(!even_odd_contains(&res.scene_points, [200., 170.]));
        assert!(even_odd_contains(&res.scene_points, [200., 30.]));
    }
}

#[test]
fn inserts_below_the_island_when_it_is_lowest() {
    let inner = rect(50., 50., 100., 100.);
    assert_eq!(ok(&[inner.clone(), rect(0., 0., 200., 200.)], [25., 100.]).insertion, below(&inner));
}

#[test]
fn a_hole_dropped_for_the_point_budget_keeps_z_order() {
    let inner = rect(50., 50., 100., 100.);
    let els = [inner.clone(), rect(0., 0., 200., 200.)];
    let res = compute_with(&els, [25., 100.], BucketFillOptions { max_generated_points: 6, ..Default::default() }).unwrap();
    // the fill paints through the dropped island...
    close(area(&res.scene_points), 40000., -2);
    // ...doesn't claim it as a boundary...
    assert!(!res.boundary_element_ids.contains(&inner.id));
    // ...but still goes below it
    assert_eq!(res.insertion, below(&inner));
}
