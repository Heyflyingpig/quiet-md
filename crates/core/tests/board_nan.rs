//! The board fed numbers gone wrong (NaN, inf, a trackpad's 0 or past-1
//! pressure, huge coordinates) by a device, a file or a bug: the outline,
//! shapes, bounds and snapping must not panic (0.2.9: a crash drawing on a
//! board, its cause unknown, these the paths a bad number could reach).
//! Nor run away: an inf-wide ellipse stepped round its rim forever (steps 0
//! apart), a huge fill laid lines without end, and this test, before the
//! fix, took the machine's memory with it twice. Its allocations are capped
//! (`Capped`): past `LIMIT` one fails, aborting the test, not the machine.

use fdl_core::board::app_state::AppState;
use fdl_core::board::bounds::{get_common_bounds, get_element_bounds};
use fdl_core::board::freehand::{InputPoint, StrokeOptions as Outline, get_stroke};
use fdl_core::board::math::Point;
use fdl_core::board::new_element::*;
use fdl_core::board::shape::{generate_element_shape, get_freedraw_outline_points};
use fdl_core::board::snapping::*;
use fdl_core::board::types::*;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Bytes the whole test binary may hold at once.
const LIMIT: usize = 512 << 20;
struct Capped;
static HELD: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if HELD.fetch_add(l.size(), Relaxed) + l.size() > LIMIT { HELD.fetch_sub(l.size(), Relaxed); return std::ptr::null_mut(); }
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { HELD.fetch_sub(l.size(), Relaxed); unsafe { System.dealloc(p, l) } }
}
#[global_allocator]
static A: Capped = Capped;

const BAD: [f64; 7] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 0., 1e-300];

fn el(ty: ElementType, id: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
    new_element(ty, ElementOpts { id: Some(id.into()), x, y, width: w, height: h, ..Default::default() })
}

fn pen(id: &str, points: Vec<Point>, pressures: Vec<f64>, variable: bool) -> Element {
    let v = if variable { StrokeVariability::Variable } else { StrokeVariability::Constant };
    new_free_draw_element(ElementOpts { id: Some(id.into()), ..Default::default() }, points, pressures, false, Some(StrokeOptions { variability: v, streamline: 0.5 }))
}

fn finite(p: &[Point]) -> bool { p.iter().flatten().all(|v| v.is_finite()) }

#[test]
fn pen_pressure_gone_wrong_keeps_the_outline_finite() {
    let line: Vec<Point> = (0..40).map(|i| [i as f64 * 3., (i as f64 * 0.3).sin() * 20.]).collect();
    for p in [0., -1., 1.5, 1e9, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for variable in [true, false] {
            let e = pen("p", line.clone(), vec![p; line.len()], variable);
            let o = get_freedraw_outline_points(&e);
            assert!(!o.is_empty() && finite(&o), "pressure {p}, variable {variable}");
            let _ = generate_element_shape(&e);
        }
    }
    // fewer pressures than points, and none
    let e = pen("p", line.clone(), vec![0.5; 3], true);
    assert!(finite(&get_freedraw_outline_points(&e)));
    let e = pen("p", line.clone(), vec![], true);
    assert!(finite(&get_freedraw_outline_points(&e)));
}

#[test]
fn pen_points_gone_wrong_dont_spread() {
    for bad in BAD {
        let mut pts: Vec<Point> = (0..20).map(|i| [i as f64 * 4., i as f64]).collect();
        pts[7] = [bad, 3.];
        pts[12] = [5., bad];
        let input: Vec<InputPoint> = pts.iter().map(|&point| InputPoint { point, pressure: Some(bad) }).collect();
        let o = get_stroke(&input, &Outline { size: 8., ..Default::default() });
        if bad.is_finite() && bad.abs() < 1e200 { assert!(finite(&o), "{bad}"); }
        else { assert!(o.iter().flatten().all(|v| !v.is_nan()), "{bad}: no NaN from a NaN or inf point"); }
        let _ = get_stroke(&input, &Outline { size: bad, ..Default::default() });
        let _ = generate_element_shape(&pen("p", pts.clone(), vec![bad; pts.len()], true));
    }
    let _ = get_stroke(&[], &Outline::default());
    let _ = get_stroke(&[InputPoint { point: [f64::NAN, f64::NAN], pressure: None }], &Outline::default());
}

/// Every element type, its numbers gone wrong one at a time.
fn broken() -> Vec<Element> {
    let mut out = vec![];
    let types = [ElementType::Rectangle, ElementType::Ellipse, ElementType::Diamond, ElementType::Text, ElementType::Frame];
    for (i, bad) in BAD.iter().copied().enumerate() {
        for (j, ty) in types.iter().enumerate() {
            let id = format!("{i}-{j}");
            for k in 0..5 {
                let mut e = el(*ty, &format!("{id}-{k}"), 10., 20., 100., 50.);
                match k { 0 => e.x = bad, 1 => e.y = bad, 2 => e.width = bad, 3 => e.height = bad, _ => e.angle = bad }
                out.push(e);
            }
        }
        out.push(new_linear_element(ElementOpts { id: Some(format!("{i}-line")), x: 5., y: 5., ..Default::default() }, vec![[0., 0.], [bad, 10.], [30., bad]], None));
        out.push(new_arrow_element(ElementOpts { id: Some(format!("{i}-arrow")), x: bad, y: 5., ..Default::default() }, vec![[0., 0.], [40., 10.]], None, None, false, None));
        out.push(pen(&format!("{i}-pen"), vec![[0., 0.], [bad, bad], [10., 4.]], vec![bad; 3], true));
    }
    out
}

#[test]
fn shapes_and_bounds_of_broken_elements_dont_panic() {
    let els = broken();
    for e in &els {
        let _ = generate_element_shape(e);
        let _ = get_element_bounds(e, &els, false);
        let _ = get_element_bounds(e, &els, true);
    }
    let _ = get_common_bounds(els.iter(), &els);
}

#[test]
fn snapping_among_broken_elements_doesnt_panic() {
    let good = [el(ElementType::Rectangle, "a", 0., 0., 100., 100.), el(ElementType::Rectangle, "b", 300., 0., 100., 100.), el(ElementType::Ellipse, "c", 150., 300., 80., 60.)];
    let mut app = AppState { objects_snap_mode_enabled: true, ..Default::default() };
    for bad in broken() {
        for moving in [bad.clone(), good[2].clone()] {
            let mut els: Vec<Element> = good.to_vec();
            if moving.id != bad.id { els.push(bad.clone()); }
            if !els.iter().any(|e| e.id == moving.id) { els.push(moving.clone()); }
            app.selected_element_ids = [moving.id.clone()].into();
            let c = SnapCtx { app: &app, width: 1000., height: 1000., dragging_selection: true };
            let mut cache = SnapCache::default();
            cache.maybe_cache_reference_snap_points(&els, &[&moving], &c, &els, None, false);
            cache.maybe_cache_visible_gaps(&els, &[&moving], &c, &els, None, false);
            for off in [[3., -2.], [f64::NAN, 0.], [1e300, -1e300], [f64::INFINITY, 1.]] {
                let _ = snap_dragged_elements(&els, off, &c, None, &els, &cache);
                let _ = snap_new_element(&moving, &c, None, [10., 10.], off, &els, &cache);
                let _ = snap_resizing_elements(&[&moving], &[&moving], &c, None, off, None, &els, &cache);
            }
            let _ = get_snap_lines_at_pointer(&els, &c, [f64::NAN, 50.], None, &els);
            let _ = get_snap_lines_at_pointer(&els, &c, [100., 50.], None, &els);
            let _ = get_elements_corners(&[&moving, &good[0]], &els, CornersOpts::default());
        }
    }
}

#[test]
fn rough_shapes_huge_or_infinite_stay_bounded() {
    use fdl_core::board::rough::{self, FillStyle, Options};
    for style in [FillStyle::Hachure, FillStyle::CrossHatch, FillStyle::Zigzag, FillStyle::Dots, FillStyle::Dashed, FillStyle::ZigzagLine, FillStyle::Solid] {
        let o = Options { fill: Some("#ff0000".into()), fill_style: style, ..Default::default() };
        for size in [1e7, 1e9, 1e300, f64::INFINITY, f64::NAN] {
            let _ = rough::ellipse(0., 0., size, size, &o);
            let _ = rough::ellipse(0., 0., size, 50., &o);
            let _ = rough::rectangle(0., 0., size, size, &o);
            let _ = rough::rectangle(-size, 0., 50., size, &o);
            let _ = rough::polygon(&[[0., 0.], [size, 0.], [size / 2., size]], &o);
            for (a, b) in [(0., size), (-size, 1.), (f64::NAN, 1.), (-1e300, 0.)] { let _ = rough::arc(0., 0., 100., 100., a, b, true, &o); }
        }
    }
    // the largest an element may be still draws whole (an ellipse at 1e7 needs ~4000 steps)
    let e = el(ElementType::Ellipse, "big", 0., 0., MAX_EXTENT, MAX_EXTENT);
    assert!(e.drawable() && !matches!(generate_element_shape(&e), fdl_core::board::shape::ElementShape::None));
    let e = el(ElementType::Ellipse, "past", 0., 0., MAX_EXTENT * 10., 50.);
    assert!(!e.drawable() && matches!(generate_element_shape(&e), fdl_core::board::shape::ElementShape::None));
    assert!(HELD.load(Relaxed) < LIMIT / 2);
}
