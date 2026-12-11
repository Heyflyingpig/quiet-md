//! The draw-to-shape recognizer (`convert_to_shape.rs`) and PCA (`math.rs`).
//! `fixtures/board/autoshape.json` is upstream's recognizer and math run by
//! Node (`fixtures/board/autoshape_gen.cjs`, a transcription of
//! convertToShape.ts / pca.ts @ 3a317b5) on drawShape.test.tsx's strokes and
//! some of our own (noisy, a diamond, a triangle, a zigzag, an elbow, an arc,
//! a tiny scribble): the type at zoom 1 and 0.1, after an arrow preview, the
//! features and an arrow's end.
//!
//! - excalidraw/tests/drawShape.test.tsx: the "autoshape tool" cases that
//!   are element logic (rectangle, circle, arrows binding, lines upgraded or
//!   kept, too small a sketch), as calls to `finalize_draw_shape`. Skipped:
//!   selection, tool activation, the double-click text editing, undo while
//!   sketching, the styles panel and the compact toolbar (app state the app
//!   keeps; `tools::autoshape`).
//! - math/tests/pca.test.ts: covered by the fixture's PCA cases.

mod board {
    use fdl_core::board::app_state::AppState;
    use fdl_core::board::binding::NO_BINDING_HOOKS;
    use fdl_core::board::convert_to_shape::*;
    use fdl_core::board::math::*;
    use fdl_core::board::new_element::{ElementOpts, new_element};
    use fdl_core::board::scene::Scene;
    use fdl_core::board::types::{BindMode, Element, ElementType};
    use serde_json::Value;

    fn pts(v: &Value) -> Vec<Point> { v.as_array().unwrap().iter().map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]).collect() }
    fn close(a: f64, b: f64) -> bool { (a - b).abs() <= 1e-7 * (1. + a.abs().max(b.abs())) }

    #[test]
    fn recognizer_matches_upstream() {
        let fx: Value = serde_json::from_str(include_str!("fixtures/board/autoshape.json")).unwrap();
        for s in fx["strokes"].as_array().unwrap() {
            let name = s["name"].as_str().unwrap();
            let p = pts(&s["points"]);
            let r = recognize_shape(&p, false, 1.);
            assert_eq!(r.ty.as_str(), s["type"], "{name}");
            assert_eq!(recognize_shape(&p, true, 1.).ty.as_str(), s["afterArrow"], "{name} after an arrow");
            assert_eq!(recognize_shape(&p, false, 0.1).ty.as_str(), s["zoomedOut"], "{name} at 10%");
            let bb: Vec<f64> = s["boundingBox"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            assert_eq!(r.bounding_box.to_vec(), bb, "{name}");
            if let Some(f) = s.get("features") {
                let ours = extract_features(&p);
                for (k, v) in [("gapRatio", ours.gap_ratio), ("elongation", ours.elongation), ("majorSkew", ours.major_skew), ("hullFillRatio", ours.hull_fill_ratio),
                    ("cornerTurnShare", ours.corner_turn_share), ("kurtosisProduct", ours.kurtosis_product), ("shaftDeviationRatio", ours.shaft_deviation_ratio)] {
                    // a perfect circle turns the same everywhere: which turns count as its
                    // "corners" is decided by the last bits of `atan2` and `hypot`
                    // (and a symmetric outline's near-equal peaks may trade places: a looser bound)
                    if name == "circle" && k == "cornerTurnShare" { continue; }
                    let want = f[k].as_f64().unwrap();
                    let ok = if k == "cornerTurnShare" { (v - want).abs() < 1e-5 } else { close(v, want) };
                    assert!(ok, "{name} {k}: {v} vs {want}");
                }
            }
            if let Some(end) = s.get("arrowEnd") {
                let end = [end[0].as_f64().unwrap(), end[1].as_f64().unwrap()];
                let e = convert_to_shape(&p, &AppState::default(), &Scene::default(), &[], false).unwrap();
                let last = *e.points().unwrap().last().unwrap();
                assert!(close(e.x + last[0], end[0]) && close(e.y + last[1], end[1]), "{name} end");
                // shorter than 60: a line
                let len = (end[0] - p[0][0]).hypot(end[1] - p[0][1]);
                assert_eq!(e.is_arrow(), len >= 60., "{name}");
            }
        }
    }

    #[test]
    fn pca_matches_upstream() {
        let fx: Value = serde_json::from_str(include_str!("fixtures/board/autoshape.json")).unwrap();
        for c in fx["pca"].as_array().unwrap() {
            let p = pts(&c["points"]);
            let a = principal_axes(&p);
            let v = |k: &str, i: usize| c[k][i].as_f64().unwrap();
            assert!(close(a.centroid[0], v("centroid", 0)) && close(a.centroid[1], v("centroid", 1)));
            assert!(close(a.major[0], v("major", 0)) && close(a.major[1], v("major", 1)));
            assert!(close(a.major_variance, c["majorVariance"].as_f64().unwrap()) && close(a.minor_variance, c["minorVariance"].as_f64().unwrap()));
            let o = orient_principal_axes(&p, a);
            assert!(close(o.major[0], v("orientedMajor", 0)) && close(o.major[1], v("orientedMajor", 1)));
            assert!(close(elongation(&a), c["elongation"].as_f64().unwrap()));
            assert!(close(skewness(&p.iter().map(|q| q[0]).collect::<Vec<_>>()), c["skewness"].as_f64().unwrap()));
            assert!(close(kurtosis(&p.iter().map(|q| q[1]).collect::<Vec<_>>()), c["kurtosis"].as_f64().unwrap()));
            assert!(close(polygon_area(&convex_hull(&p), PRECISION), c["hullArea"].as_f64().unwrap()));
        }
    }

    // ---- drawShape.test.tsx's helpers

    fn rectangle_path(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
        let mut p = vec![];
        let mut i = x; while i <= x + w { p.push([i, y]); i += 10.; }
        let mut i = y; while i <= y + h { p.push([x + w, i]); i += 10.; }
        let mut i = x + w; while i >= x { p.push([i, y + h]); i -= 10.; }
        let mut i = y + h; while i >= y { p.push([x, i]); i -= 10.; }
        p.push([x, y]);
        p
    }
    fn seg(from: Point, to: Point, steps: usize) -> Vec<Point> {
        (0..=steps).map(|i| [from[0] + (to[0] - from[0]) * i as f64 / steps as f64, from[1] + (to[1] - from[1]) * i as f64 / steps as f64]).collect()
    }
    fn arrow_path(x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<Point> {
        let tip = [x2, y2];
        let len = (x2 - x1).hypot(y2 - y1);
        let (ux, uy) = ((x2 - x1) / len, (y2 - y1) / len);
        let (hl, ha) = (len * 0.3, PI / 6.);
        let arm = |s: f64| [x2 - hl * (ux * ha.cos() - s * uy * ha.sin()), y2 - hl * (uy * ha.cos() + s * ux * ha.sin())];
        [seg([x1, y1], tip, 20), seg(tip, arm(1.), 8), seg(arm(1.), tip, 8), seg(tip, arm(-1.), 8)].concat()
    }
    fn circle_path(cx: f64, cy: f64, r: f64) -> Vec<Point> {
        let mut p = vec![];
        let mut a = 0.;
        while a <= PI * 2. + 0.1 { p.push([cx + a.cos() * r, cy + a.sin() * r]); a += 0.15; }
        p
    }
    fn rect(x: f64, y: f64, w: f64, h: f64) -> Element { new_element(ElementType::Rectangle, ElementOpts { width: w, height: h, ..ElementOpts::at(x, y) }) }

    /// `sketch`: the stroke, finalized as on release (no live preview).
    fn sketch(scene: &mut Scene, p: &[Point]) -> Option<Element> {
        let id = finalize_draw_shape(scene, p, None, &AppState::default(), &NO_BINDING_HOOKS)?;
        scene.get_element(&id).cloned()
    }

    #[test]
    fn converts_rectangles_and_circles() {
        let mut s = Scene::default();
        assert_eq!(sketch(&mut s, &rectangle_path(100., 100., 200., 120.)).unwrap().ty(), ElementType::Rectangle);
        let e = sketch(&mut s, &circle_path(600., 300., 80.)).unwrap();
        assert_eq!(e.ty(), ElementType::Ellipse);
        assert_eq!(s.non_deleted_elements().count(), 2);
        // in the current style, its box the stroke's
        let r = s.non_deleted_elements().next().unwrap();
        assert_eq!((r.x, r.y, r.width, r.height, r.opacity), (100., 100., 200., 120., 100.));
    }

    #[test]
    fn ignores_a_sketch_too_small_to_be_a_shape() {
        let mut s = Scene::default();
        assert!(sketch(&mut s, &[[100., 100.], [105., 102.], [110., 100.], [108., 106.]]).is_none());
        assert_eq!(s.non_deleted_elements().count(), 0);
    }

    fn binding(e: &Element, start: bool) -> Option<(String, BindMode)> {
        let l = e.linear().unwrap();
        let b = if start { &l.start_binding } else { &l.end_binding };
        b.as_ref().map(|b| (b.element_id.clone(), b.mode))
    }

    #[test]
    fn binds_a_recognized_arrow() {
        let (a, b) = (rect(50., 50., 100., 100.), rect(400., 300., 100., 100.));
        let mut s = Scene::new(vec![a.clone(), b.clone()]);
        let e = sketch(&mut s, &arrow_path(160., 160., 390., 290.)).unwrap();
        assert!(e.is_arrow());
        assert_eq!(binding(&e, true).unwrap().0, a.id);
        assert_eq!(binding(&e, false).unwrap().0, b.id);
    }

    #[test]
    fn a_free_arrow_binds_nothing() {
        let mut s = Scene::default();
        let e = sketch(&mut s, &arrow_path(100., 100., 400., 300.)).unwrap();
        assert!(e.is_arrow() && binding(&e, true).is_none() && binding(&e, false).is_none());
    }

    #[test]
    fn upgrades_a_line_between_two_shapes() {
        let (a, b) = (rect(100., 100., 100., 100.), rect(400., 400., 100., 100.));
        let mut s = Scene::new(vec![a.clone(), b.clone()]);
        let e = sketch(&mut s, &seg([205., 205.], [395., 395.], 30)).unwrap();
        assert!(e.is_arrow());
        assert_eq!(binding(&e, true).unwrap().0, a.id);
        assert_eq!(binding(&e, false).unwrap().0, b.id);
    }

    #[test]
    fn orbit_binds_from_inside_one_shape_into_another() {
        let mut s = Scene::new(vec![rect(100., 100., 100., 100.), rect(400., 400., 100., 100.)]);
        let e = sketch(&mut s, &seg([150., 150.], [450., 450.], 30)).unwrap();
        assert_eq!(binding(&e, true).unwrap().1, BindMode::Orbit);
        assert_eq!(binding(&e, false).unwrap().1, BindMode::Orbit);
        let end = *e.points().unwrap().last().unwrap();
        assert!(e.x > 200. && e.y > 200., "start on the outline: {} {}", e.x, e.y);
        assert!(e.x + end[0] < 400. && e.y + end[1] < 400.);
    }

    #[test]
    fn keeps_inside_bindings_within_a_single_shape() {
        let mut s = Scene::new(vec![rect(50., 50., 500., 500.)]);
        let e = sketch(&mut s, &arrow_path(150., 300., 400., 300.)).unwrap();
        assert!(e.is_arrow());
        assert_eq!(binding(&e, true).unwrap().1, BindMode::Inside);
        assert_eq!(binding(&e, false).unwrap().1, BindMode::Inside);
        assert!((e.x - 150.).abs() < 0.5 && (e.y - 300.).abs() < 0.5);
    }

    #[test]
    fn lines_within_one_shape_or_touching_none_stay_lines() {
        let mut s = Scene::new(vec![rect(50., 50., 500., 500.)]);
        assert!(sketch(&mut s, &seg([150., 150.], [450., 450.], 30)).unwrap().is_line());
        let mut s = Scene::default();
        assert!(sketch(&mut s, &seg([100., 100.], [400., 400.], 30)).unwrap().is_line());
    }

    #[test]
    fn upgrades_a_line_from_or_into_a_single_shape() {
        let only = rect(100., 100., 100., 100.);
        let mut s = Scene::new(vec![only.clone()]);
        let e = sketch(&mut s, &seg([150., 150.], [395., 395.], 30)).unwrap();
        assert_eq!(binding(&e, true), Some((only.id.clone(), BindMode::Orbit)));
        assert!(binding(&e, false).is_none());
        assert!(e.x > 200. && e.y > 200.);
        let only = rect(400., 400., 100., 100.);
        let mut s = Scene::new(vec![only.clone()]);
        let e = sketch(&mut s, &seg([100., 100.], [450., 450.], 30)).unwrap();
        assert!(binding(&e, true).is_none());
        assert_eq!(binding(&e, false), Some((only.id.clone(), BindMode::Orbit)));
        let end = *e.points().unwrap().last().unwrap();
        assert!(e.x + end[0] < 400. && e.y + end[1] < 400.);
    }

    #[test]
    fn previews_keep_their_id_and_skip_lines() {
        let a = AppState::default();
        let s = Scene::default();
        let p = rectangle_path(100., 100., 200., 120.);
        let first = draw_shape_preview(&p[..20], &a, &s, &[], None);
        let full = draw_shape_preview(&p, &a, &s, &[], first.as_ref()).unwrap();
        assert_eq!(full.ty(), ElementType::Rectangle);
        assert_eq!(full.opacity, ELEMENT_PENDING_DRAW_SHAPE_OPACITY);
        if let Some(f) = first.filter(|f| f.ty() == ElementType::Rectangle) { assert_eq!(f.id, full.id); }
        let again = draw_shape_preview(&p, &a, &s, &[], Some(&full)).unwrap();
        assert_eq!(again, full);
        assert!(draw_shape_preview(&seg([100., 100.], [400., 400.], 30), &a, &s, &[], None).is_none());
    }

    #[test]
    fn a_shape_lands_in_the_frame_holding_it() {
        use fdl_core::board::new_element::new_frame_element;
        let f = new_frame_element(ElementOpts { width: 600., height: 600., ..ElementOpts::at(0., 0.) }, None);
        let s = Scene::new(vec![f.clone()]);
        let e = convert_to_shape(&rectangle_path(100., 100., 200., 120.), &AppState::default(), &s, &[&f], false).unwrap();
        assert_eq!(e.frame_id, Some(f.id));
    }
}
