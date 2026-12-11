//! The laser pointer's trail (`laser.rs`) and the dark-mode color round trip
//! the eye dropper uses. Upstream has no unit tests for `@excalidraw/laser-pointer`
//! (laser.test.tsx drives links and embeddables through the UI); these check
//! its rules: the streamlined points, the outline's shape, the second's fade,
//! the tail taper, and the trails let go dropping out.

use fdl_core::board::color::{Rgba, apply_dark_mode_filter, remove_dark_mode_filter, rgb_to_hex};
use fdl_core::board::laser::*;
use fdl_core::board::shape::PathCmd;

fn one(_: SizeMapping) -> f64 { 1. }

#[test]
fn streamline_pulls_points_toward_the_last() {
    let mut l = LaserPointer::new(LaserPointerOptions { streamline: 0.4, ..Default::default() });
    l.add_point([0., 0., 0.]);
    l.add_point([10., 0., 10.]);
    // a repeated point is dropped
    l.add_point([10., 0., 20.]);
    assert_eq!(l.original_points.len(), 2);
    // fresh: one point, a circle of the size
    let mut f = LaserPointer::new(LaserPointerOptions::default());
    f.add_point([5., 5., 0.]);
    let o = f.get_stroke_outline(None, &one);
    assert_eq!(o.len(), 33);
    assert!(o.iter().all(|p| ((p[0] - 5.).hypot(p[1] - 5.) - 2.).abs() < 1e-9));
    // nothing added: nothing drawn
    assert!(LaserPointer::new(Default::default()).get_stroke_outline(None, &one).is_empty());
}

#[test]
fn a_straight_trail_is_a_band_its_size_wide() {
    let mut l = LaserPointer::new(LaserPointerOptions { streamline: 0., ..Default::default() });
    for i in 0..20 { l.add_point([i as f64 * 5., 0., 0.]); }
    l.close();
    let o = l.get_stroke_outline(Some(3.), &one);
    assert!(!o.is_empty());
    assert_eq!(o.first(), o.last());
    let (y0, y1) = o.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
    assert!((y0 + 3.).abs() < 1e-6 && (y1 - 3.).abs() < 1e-6, "{y0} {y1}");
    let (x0, x1) = o.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[0]), a.1.max(p[0])));
    assert!((x0 + 3.).abs() < 1e-6 && (x1 - 98.).abs() < 1e-6, "{x0} {x1}");
}

#[test]
fn the_laser_fades_in_a_second_and_tapers_its_tail() {
    let m = |pressure: f64, i: usize, n: usize, now: f64| laser_size_mapping(SizeMapping { pressure, running_length: 0., current_index: i, total_length: n }, now);
    // only the newest 50 points show, tapering toward the old end: easeOut((50 - (n - i)) / 50)
    assert_eq!(m(0., 0, 100, 0.), 0.);
    assert!((m(0., 90, 100, 0.) - ease_out(40. / 50.)).abs() < 1e-12);
    assert_eq!(m(0., 100, 100, 0.), 1.);
    // half a second on: easeOut(0.5); a second on: gone
    assert!((m(0., 100, 100, 500.) - ease_out(0.5)).abs() < 1e-12);
    assert_eq!(m(0., 100, 100, 1000.), 0.);
    assert_eq!(m(0., 100, 100, 5000.), 0.);
}

#[test]
fn trails_let_go_fade_out_and_the_animation_stops() {
    let mut t = LaserTrails::default();
    assert!(!t.is_active());
    assert!(t.frame(0., 1.).is_none());
    t.start_path(0., 0., 0.);
    for i in 1..30 { t.add_point_to_path(i as f64 * 4., (i as f64 * 0.3).sin() * 20., i as f64 * 8.); }
    assert!(t.has_current_trail());
    let f = t.frame(240., 1.).expect("drawing");
    assert_eq!(f.len(), 1);
    assert!(!f[0].is_empty());
    t.end_path();
    assert!(!t.has_current_trail() && t.is_active());
    // still fading shortly after
    assert!(t.frame(400., 1.).is_some_and(|f| !f[0].is_empty()));
    // a second after the last point: the outline is empty, the trail dropped
    let last = t.frame(240. + 1000., 1.);
    assert!(last.is_some_and(|f| f.iter().all(|o| o.is_empty())));
    assert!(!t.is_active());
    assert!(t.frame(1300., 1.).is_none());
    // the size is screen px: zoomed in, the scene outline is thinner
    let mut a = LaserTrails::default();
    a.start_path(0., 0., 0.);
    for i in 1..10 { a.add_point_to_path(i as f64 * 10., 0., 0.); }
    let w = |z: f64| { let o = a.clone().frame(0., z).unwrap().remove(0); o.iter().fold(0f64, |m, p| m.max(p[1].abs())) };
    assert!((w(1.) / w(2.) - 2.).abs() < 1e-6);
}

#[test]
fn svg_path_from_stroke_smooths_with_reflected_controls() {
    assert!(get_svg_path_from_stroke(&[[0., 0.], [1., 0.], [1., 1.]], true).is_empty());
    let d = get_svg_path_from_stroke(&[[0., 0.], [10., 0.], [10., 10.], [0., 10.]], true);
    // M a, Q b mid(b,c), T mid(c,d): the control reflected about mid(b,c)
    assert_eq!(d, vec![PathCmd::MoveTo([0., 0.]), PathCmd::QuadTo([10., 0.], [10., 5.]), PathCmd::QuadTo([10., 10.], [5., 10.]), PathCmd::Close]);
}

#[test]
fn dark_mode_filter_round_trips() {
    // (saturated colors lose some to the clamped hue rotation, upstream alike)
    for c in ["#1e1e1e", "#ffffff", "#868e96", "#ffc9c9", "#b2f2bb", "#a5d8ff"] {
        let p = fdl_core::board::color::parse_color(c).unwrap();
        let back = remove_dark_mode_filter(apply_dark_mode_filter(p));
        for (a, b) in [(p.r, back.r), (p.g, back.g), (p.b, back.b)] { assert!((a as i32 - b as i32).abs() <= 3, "{c}: {back:?}"); }
    }
    assert_eq!(rgb_to_hex(Rgba::rgb(255, 0, 16)), "#ff0010");
    assert_eq!(rgb_to_hex(Rgba { r: 0, g: 0, b: 0, a: 128 }), "#00000080");
}
