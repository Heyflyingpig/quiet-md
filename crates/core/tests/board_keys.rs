//! The board's keyboard, wheel and panel helpers in core (the P1 block of
//! docs/design/board-parity.md): upstream Excalidraw tests @ 3a317b5
//! translated where there are some, own tests otherwise.
//!
//! - excalidraw/tests/wheel.test.tsx: "pans on plain wheel, horizontally
//!   with shift, and zooms on ctrl/cmd+wheel", "does nothing on a zoom tick
//!   at the zoom limit", "zooms instead of panning, whatever the modifiers"
//!   (wheel button held), "pans sideways on a horizontal-only wheel instead
//!   of zooming" (mouse); the pan-flush and bitmap-cache cases are React /
//!   renderer plumbing.
//! - excalidraw/tests/scroll.test.tsx: "moving by page up/down/left/right".
//! - the polygon toggle, arrow-type cycle, frame label, legacy roundness and
//!   the re-binding after arrow keys have no upstream unit tests: own tests.

mod board {
    use fdl_core::board::actions::*;
    use fdl_core::board::app_state::{AppState, ArrowType};
    use fdl_core::board::binding::*;
    use fdl_core::board::consts::MIN_ZOOM;
    use fdl_core::board::mutate::fix_timestamp;
    use fdl_core::board::new_element::*;
    use fdl_core::board::random::reseed;
    use fdl_core::board::scene::Scene;
    use fdl_core::board::types::*;
    use fdl_core::board::math::Point;
    use fdl_core::board::utils::get_size_from_points;
    use fdl_core::board::viewport::*;

    fn setup() { reseed(7); fix_timestamp(Some(1)); }
    fn opts(id: &str, x: f64, y: f64, w: f64, h: f64) -> ElementOpts { ElementOpts { id: Some(id.into()), x, y, width: w, height: h, ..Default::default() } }
    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element { new_element(ElementType::Rectangle, opts(id, x, y, w, h)) }
    fn arrow(id: &str, x: f64, y: f64, points: Vec<Point>) -> Element {
        let (w, h) = get_size_from_points(&points);
        new_arrow_element(opts(id, x, y, w, h), points, None, Some(Arrowhead::Arrow), false, None)
    }
    fn line(id: &str, points: Vec<Point>, polygon: bool) -> Element {
        let (w, h) = get_size_from_points(&points);
        let mut e = new_linear_element(opts(id, 0., 0., w, h), points, Some(polygon));
        e.background_color = "#ffc9c9".into();
        e
    }
    fn select(ids: &[&str]) -> AppState { let mut a = AppState::default(); a.selected_element_ids = ids.iter().map(|s| s.to_string()).collect(); a }
    fn canvas() -> Canvas { Canvas { offset_left: 0., offset_top: 0., width: 1000., height: 800. } }
    fn vp() -> Viewport { Viewport { scroll_x: 10., scroll_y: 20., zoom: 1. } }

    // -----------------------------------------------------------------------
    // wheel.test.tsx
    // -----------------------------------------------------------------------

    #[test]
    fn pans_on_plain_wheel_horizontally_with_shift_and_zooms_on_ctrl_cmd_wheel() {
        let (c, at) = (canvas(), [500., 400.]);
        let start = vp();
        let v = wheel_viewport(Wheel { dx: 30., dy: 40., ..Default::default() }, at, start, c).unwrap();
        assert_eq!(v, Viewport { scroll_x: start.scroll_x - 30., scroll_y: start.scroll_y - 40., ..start });
        let v2 = wheel_viewport(Wheel { dy: 40., shift: true, ..Default::default() }, at, v, c).unwrap();
        assert_eq!(v2, Viewport { scroll_x: v.scroll_x - 40., ..v });
        let zin = wheel_viewport(Wheel { dy: -100., zoom_modifier: true, ..Default::default() }, at, v2, c).unwrap();
        assert!(zin.zoom > v2.zoom);
        let zout = wheel_viewport(Wheel { dy: 100., zoom_modifier: true, ..Default::default() }, at, zin, c).unwrap();
        assert!(zout.zoom < zin.zoom);
        // ⌘ + Shift pans vertically
        let v3 = wheel_viewport(Wheel { dy: 40., shift: true, zoom_modifier: true, ..Default::default() }, at, v, c).unwrap();
        assert_eq!(v3, Viewport { scroll_y: v.scroll_y - 40., ..v });
        // Shift with only a horizontal delta (macOS turns shift+wheel into deltaX)
        let v4 = wheel_viewport(Wheel { dx: 25., shift: true, ..Default::default() }, at, v, c).unwrap();
        assert_eq!(v4, Viewport { scroll_x: v.scroll_x - 25., ..v });
    }

    #[test]
    fn does_nothing_on_a_zoom_tick_at_the_zoom_limit() {
        let start = Viewport { zoom: get_normalized_zoom(MIN_ZOOM), ..vp() };
        assert_eq!(wheel_viewport(Wheel { dy: 100., zoom_modifier: true, ..Default::default() }, [0., 0.], start, canvas()), None);
    }

    #[test]
    fn wheel_button_held_zooms_instead_of_panning_whatever_the_modifiers() {
        let (c, at) = (canvas(), [300., 300.]);
        let start = vp();
        let held = Wheel { wheel_button: true, ..Default::default() };
        let zin = wheel_viewport(Wheel { dy: -100., ..held }, at, start, c).unwrap();
        assert!(zin.zoom > start.zoom);
        let zout = wheel_viewport(Wheel { dy: 100., ..held }, at, zin, c).unwrap();
        assert!(zout.zoom < zin.zoom);
        let shifted = wheel_viewport(Wheel { dy: -100., shift: true, ..held }, at, zout, c).unwrap();
        assert!(shifted.zoom > zout.zoom);
        // during its own drag-pan too
        assert!(wheel_viewport(Wheel { dy: -100., panning: true, ..held }, at, start, c).unwrap().zoom > start.zoom);
    }

    #[test]
    fn a_drag_pan_owns_the_viewport() {
        // App.wheel.ts: a pan (space, hand tool, right button) ignores the wheel
        for w in [Wheel { dy: 40., panning: true, ..Default::default() }, Wheel { dy: -100., zoom_modifier: true, panning: true, ..Default::default() }] {
            assert_eq!(wheel_viewport(w, [0., 0.], vp(), canvas()), None);
        }
        assert_eq!(wheel_viewport(Wheel::default(), [0., 0.], vp(), canvas()), None);
    }

    #[test]
    fn mouse_pans_sideways_on_a_horizontal_only_wheel_instead_of_zooming() {
        let start = Viewport { zoom: 2., ..vp() };
        let v = wheel_viewport(Wheel { dx: 30., mouse: true, ..Default::default() }, [0., 0.], start, canvas()).unwrap();
        assert_eq!(v, Viewport { scroll_x: start.scroll_x - 30. / start.zoom, ..start });
        // a vertical tick zooms with a mouse; a horizontal-only one never zooms, ⌘ or not
        assert!(wheel_viewport(Wheel { dy: -50., mouse: true, ..Default::default() }, [0., 0.], start, canvas()).unwrap().zoom > 2.);
        let side = wheel_viewport(Wheel { dx: 30., zoom_modifier: true, ..Default::default() }, [0., 0.], start, canvas()).unwrap();
        assert_eq!(side.zoom, 2.);
    }

    // -----------------------------------------------------------------------
    // scroll.test.tsx
    // -----------------------------------------------------------------------

    #[test]
    fn moving_by_page_up_down_left_right() {
        let c = canvas();
        for zoom in [1.1, 0.9] {
            let start = Viewport { zoom, ..vp() };
            let (step_y, step_x) = (c.height / zoom, c.width / zoom);
            let up = page_scroll(start, c, false, false);
            assert_eq!((up.scroll_x, up.scroll_y), (start.scroll_x, start.scroll_y + step_y));
            let down = page_scroll(page_scroll(up, c, true, false), c, true, false);
            assert_eq!((down.scroll_x, down.scroll_y), (start.scroll_x, start.scroll_y - step_y));
            let left = page_scroll(down, c, false, true);
            assert_eq!((left.scroll_x, left.scroll_y), (start.scroll_x + step_x, down.scroll_y));
            let right = page_scroll(page_scroll(left, c, true, true), c, true, true);
            assert_eq!((right.scroll_x, right.scroll_y), (start.scroll_x - step_x, down.scroll_y));
        }
    }

    // -----------------------------------------------------------------------
    // own tests
    // -----------------------------------------------------------------------

    #[test]
    fn a_pressed_again_cycles_the_arrow_type() {
        assert_eq!([ArrowType::Sharp, ArrowType::Round, ArrowType::Elbow].map(ArrowType::next), [ArrowType::Round, ArrowType::Elbow, ArrowType::Sharp]);
    }

    #[test]
    fn toggling_polygon_closes_open_lines_and_opens_polygons_transparent() {
        setup();
        let open = line("open", vec![[0., 0.], [100., 0.], [100., 100.], [0., 100.]], false);
        let closed = line("closed", vec![[0., 0.], [100., 0.], [100., 100.], [0., 0.]], true);
        let els = vec![open, closed, rect("r", 0., 0., 10., 10.)];
        // a mix: all become polygons
        assert!(can_toggle_polygon(&els, &select(&["open", "closed"])));
        assert!(!show_polygon_toggle(&els, &select(&["open", "closed"])));
        let r = action_toggle_polygon(&els, &select(&["open", "closed"]));
        let next = r.elements.unwrap();
        for e in &next[..2] { assert!(e.is_line_polygon(), "{}", e.id); let p = e.points().unwrap(); assert_eq!(p[0], p[p.len() - 1]); }
        assert_eq!(next[0].background_color, "#ffc9c9");
        // all polygons: break them, background transparent
        assert!(show_polygon_toggle(&next, &select(&["open", "closed"])));
        let back = action_toggle_polygon(&next, &select(&["open", "closed"])).elements.unwrap();
        for e in &back[..2] { assert!(!e.is_line_polygon()); assert_eq!(e.background_color, "transparent"); }
        // anything but lines: nothing
        assert!(!can_toggle_polygon(&els, &select(&["open", "r"])));
        assert!(action_toggle_polygon(&els, &select(&["open", "r"])).elements.is_none());
        // a line of three points can't
        let short = vec![line("s", vec![[0., 0.], [10., 0.], [10., 10.]], false)];
        assert!(!can_toggle_polygon(&short, &select(&["s"])));
    }

    #[test]
    fn edges_show_mixed_on_legacy_roundness() {
        setup();
        let mut a = rect("a", 0., 0., 10., 10.);
        let b = rect("b", 0., 0., 10., 10.);
        assert!(!has_legacy_roundness(&[&a, &b]));
        a.roundness = Some(Roundness { kind: roundness::LEGACY, value: None });
        assert!(has_legacy_roundness(&[&a, &b]));
    }

    #[test]
    fn wrapping_all_of_a_frames_children_reads_remove_frame() {
        setup();
        let f = new_frame_element(opts("f", 0., 0., 200., 200.), None);
        let mut a = rect("a", 10., 10., 20., 20.);
        let mut b = rect("b", 50., 50., 20., 20.);
        a.frame_id = Some("f".into());
        b.frame_id = Some("f".into());
        let els = vec![f, a, b, rect("c", 500., 500., 10., 10.)];
        assert!(wrap_selection_removes_frame(&els, &select(&["a", "b"])));
        assert!(!wrap_selection_removes_frame(&els, &select(&["a"])));
        assert!(!wrap_selection_removes_frame(&els, &select(&["c"])));
    }

    #[test]
    fn arrow_keys_reanchor_the_moved_arrows_on_release() {
        // upstream `bindOrUnbindBindingElements` passes no dragged points, so
        // the bindings stay; the simple arrows' fixed points follow their ends
        setup();
        let r = rect("rect", 200., 0., 100., 100.);
        let a = arrow("arrow", 0., 50., vec![[0., 0.], [195., 0.]]);
        let mut s = Scene::new(vec![r, a]);
        bind_binding_element("arrow", "rect", BindMode::Orbit, StartOrEnd::End, &mut s, 1., None, true, true);
        let before = s.get_element("arrow").unwrap().linear().unwrap().end_binding.clone().unwrap();
        s.mutate_element("arrow", true, |e| e.y += 20.);
        rebind_after_nudge(&["arrow".into(), "rect".into()], &mut s, &BindingCtx::default());
        let after = s.get_element("arrow").unwrap().linear().unwrap().end_binding.clone().unwrap();
        assert_eq!(after.element_id, "rect");
        assert!((after.fixed_point[1] - before.fixed_point[1] - 0.2).abs() < 0.01, "{before:?} -> {after:?}");
        assert!(s.get_element("rect").unwrap().bound_elements.iter().flatten().any(|b| b.id == "arrow"));
    }
}
