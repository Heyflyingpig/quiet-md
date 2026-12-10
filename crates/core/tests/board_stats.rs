//! The stats panel (`fdl_core::board::stats`): upstream Excalidraw
//! `components/Stats/stats.test.tsx` @ 3a317b5 translated with its inputs
//! and expected values, the panel's typing (`UI.updateInput`) as
//! `typed_value` then `apply_stats_change` on a fresh snapshot, as the app
//! does. Left out: the UI-only checks (the panel opens from the context
//! menu); the two binding cases are rebuilt by hand (upstream draws them
//! with the tools). Own: label drags, the grid step, the shown values.

mod board {
    use fdl_core::board::app_state::AppState;
    use fdl_core::board::binding::BindingCtx;
    use fdl_core::board::bounds::get_common_bounds;
    use fdl_core::board::consts::DEFAULT_FONT_FAMILY;
    use fdl_core::board::math::{degrees_to_radians, point_rotate_rads};
    use fdl_core::board::mutate::fix_timestamp;
    use fdl_core::board::new_element::*;
    use fdl_core::board::random::reseed;
    use fdl_core::board::scene::Scene;
    use fdl_core::board::stats::*;
    use fdl_core::board::text_measure::TestMeasure;
    use fdl_core::board::types::*;

    const M: &TestMeasure = &TestMeasure;

    /// The board under test and the panel's selection.
    struct H { s: Scene, a: AppState }

    impl H {
        fn new(els: Vec<Element>) -> H { reseed(7); fix_timestamp(Some(1)); H { s: Scene::new(els), a: AppState::default() } }
        fn get(&self, id: &str) -> &Element { self.s.get_element(id).unwrap_or_else(|| panic!("no {id}")) }
        fn select(&mut self, ids: &[&str]) { self.a.selected_element_ids = ids.iter().map(|s| s.to_string()).collect(); }
        fn selected(&self) -> Vec<&Element> { self.s.non_deleted_elements().filter(|e| self.a.selected_element_ids.contains(&e.id)).collect() }
        /// What the field for `p` shows (None: no field).
        fn shown(&self, p: StatsProperty) -> Option<StatsValue> {
            let sel = self.selected();
            match sel.as_slice() {
                [e] => single_value(e, p, &self.s, &self.a),
                _ => {
                    let targets: Vec<Element> = sel.iter().map(|e| (*e).clone()).collect();
                    multi_value(&sel, p, &get_atomic_units(&targets, &self.a), &self.s)
                }
            }
        }
        fn change(&mut self, p: StatsProperty, c: StatsChange) {
            let sel = self.selected();
            let multi = sel.len() > 1;
            let originals = field_elements(&sel, p, &self.s);
            let snap = snapshot(&self.s);
            let app = self.a.clone();
            let ctx = BindingCtx::from_app(&app);
            apply_stats_change(&mut self.s, &StatsEdit { property: p, multi, originals: &originals, original_map: &snap, original_app: &app }, c, &ctx, M);
        }
        /// `UI.updateInput`: what was typed, applied as the field would.
        fn input(&mut self, p: StatsProperty, text: &str) {
            let current = self.shown(p).and_then(|v| v.num());
            if let Ok(Some(v)) = typed_value(text, current) { self.change(p, StatsChange::Typed(v)); }
        }
        /// A label dragged by `dx` px (in one-pixel moves), then let go.
        fn drag(&mut self, p: StatsProperty, dx: f64, by_step: bool) {
            let sel = self.selected();
            let multi = sel.len() > 1;
            let originals = field_elements(&sel, p, &self.s);
            let snap = snapshot(&self.s);
            let app = self.a.clone();
            let ctx = BindingCtx::from_app(&app);
            let edit = StatsEdit { property: p, multi, originals: &originals, original_map: &snap, original_app: &app };
            let mut d = DragSteps::default();
            let n = dx.abs() as i64;
            for i in 0..=n {
                let x = dx.signum() * i as f64;
                if let Some(instant) = d.moved(x, p.sensitivity()) {
                    apply_stats_change(&mut self.s, &edit, StatsChange::Drag { accumulated: d.accumulated, instant, by_step }, &ctx, M);
                }
            }
            finish_stats_drag(&mut self.s, &edit);
        }
    }

    fn opts(id: &str, x: f64, y: f64, w: f64, h: f64) -> ElementOpts { ElementOpts { id: Some(id.into()), x, y, width: w, height: h, seed: Some(1), ..Default::default() } }
    fn shape(ty: ElementType, id: &str, x: f64, y: f64, w: f64, h: f64) -> Element { new_element(ty, opts(id, x, y, w, h)) }
    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element { shape(ElementType::Rectangle, id, x, y, w, h) }
    fn frame(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element { new_frame_element(opts(id, x, y, w, h), None) }
    fn text(id: &str, x: f64, y: f64, s: &str, f: impl FnOnce(&mut TextOpts, &mut ElementOpts)) -> Element {
        let mut t = TextOpts { text: s.into(), font_size: Some(20.), font_family: Some(DEFAULT_FONT_FAMILY), ..Default::default() };
        let mut o = opts(id, x, y, 0., 0.);
        f(&mut t, &mut o);
        new_text_element(t, o, M)
    }
    fn top_left(e: &Element) -> [f64; 2] { point_rotate_rads([e.x, e.y], [e.x + e.width / 2., e.y + e.height / 2.], e.angle) }
    fn close(a: f64, b: f64) { assert!((a - b).abs() < 1e-4, "{a} != {b}"); }

    // ---------------------------------------------------------------------------
    // step sized value
    // ---------------------------------------------------------------------------

    #[test]
    fn step_sized_value_edges() {
        for v in [10., 15., 20., 25., 30.] { assert_eq!(get_step_sized_value(v, v), v); }
    }

    #[test]
    fn step_sized_value_in_the_middle() {
        for v in [7.5, 9., 12., 14.99, 15., 22.49] { assert_eq!(get_step_sized_value(v, 15.), 15.); }
        for v in [-5., 4.99, 0., 1.23] { assert_eq!(get_step_sized_value(v, 10.), 0.); }
    }

    // ---------------------------------------------------------------------------
    // binding with linear elements (an arrow bound at its start to a rectangle)
    // ---------------------------------------------------------------------------

    fn bound_arrow() -> H {
        let mut r = rect("r", 0., 0., 200., 100.);
        r.bound_elements = Some(vec![BoundElement { id: "a".into(), kind: BoundType::Arrow }]);
        let mut a = new_arrow_element(opts("a", 180., 50., 120., 0.), vec![[0., 0.], [120., 0.]], None, Some(Arrowhead::Arrow), false, None);
        a.linear_mut().unwrap().start_binding = Some(FixedPointBinding { element_id: "r".into(), fixed_point: [0.9, 0.5], mode: BindMode::Inside });
        let mut h = H::new(vec![r, a]);
        h.select(&["a"]);
        h
    }

    #[test]
    fn stays_bound_on_a_small_position_change() {
        let mut h = bound_arrow();
        h.input(StatsProperty::X, "184");
        assert!(h.get("a").linear().unwrap().start_binding.is_some());
        // less than the drag threshold: nothing moves
        assert_eq!(h.get("a").x, 180.);
    }

    #[test]
    fn unbinds_on_a_large_position_change() {
        let mut h = bound_arrow();
        h.input(StatsProperty::X, "254");
        assert!(h.get("a").linear().unwrap().start_binding.is_none());
        assert_eq!(h.get("a").x, 254.);
        assert!(h.get("r").bound_elements.as_ref().is_none_or(|b| b.is_empty()));
    }

    // ---------------------------------------------------------------------------
    // stats for a generic element
    // ---------------------------------------------------------------------------

    fn one_rect() -> H {
        let mut h = H::new(vec![rect("r", 0., 0., 200., 100.)]);
        h.select(&["r"]);
        h
    }

    #[test]
    fn edits_every_property_of_a_generic_element() {
        let mut h = one_rect();
        for (p, from, to) in [(StatsProperty::Width, 200., 300.), (StatsProperty::Height, 100., 150.), (StatsProperty::X, 0., 15.), (StatsProperty::Y, 0., 25.)] {
            assert_eq!(h.shown(p), Some(StatsValue::Num(from)));
            h.input(p, &to.to_string());
            assert_eq!(h.shown(p), Some(StatsValue::Num(to)));
        }
        h.input(StatsProperty::Angle, "45");
        close(h.get("r").angle, degrees_to_radians(45.));
        assert_eq!(h.shown(StatsProperty::Angle), Some(StatsValue::Num(45.)));
        // no text: no font size
        assert_eq!(h.shown(StatsProperty::FontSize), None);
    }

    #[test]
    fn keeps_two_decimal_places() {
        let mut h = one_rect();
        h.input(StatsProperty::Width, "123.123");
        assert_eq!(h.get("r").width, 123.12);
        assert_eq!(h.shown(StatsProperty::Width).unwrap().text("Mixed"), "123.12");
        h.input(StatsProperty::Width, "88.98766");
        assert_eq!(h.get("r").width, 88.99);
    }

    #[test]
    fn rejects_non_finite_values() {
        let mut h = one_rect();
        h.input(StatsProperty::Width, "100");
        assert_eq!(h.get("r").width, 100.);
        for garbage in ["Infinity", "-Infinity", "1e999", "inf", "NaN", "abc"] {
            assert_eq!(typed_value(garbage, Some(100.)), Err(NotANumber));
            h.input(StatsProperty::Width, garbage);
            assert_eq!(h.get("r").width, 100.);
        }
        // within 0.01 of the value: nothing to do
        assert_eq!(typed_value("100.004", Some(100.)), Ok(None));
        assert_eq!(typed_value(" 7 ", None), Ok(Some(7.)));
    }

    #[test]
    fn the_position_follows_the_angle() {
        let mut h = one_rect();
        let tl = top_left(h.get("r"));
        assert_eq!(h.shown(StatsProperty::X), Some(StatsValue::Num(tl[0])));
        h.input(StatsProperty::Angle, "45");
        let now = top_left(h.get("r"));
        assert_ne!(h.shown(StatsProperty::X), Some(StatsValue::Num(tl[0])));
        close(h.shown(StatsProperty::X).unwrap().num().unwrap(), (now[0] * 100.).round() / 100.);
        h.input(StatsProperty::Angle, "66");
        close(h.get("r").angle, degrees_to_radians(66.));
    }

    #[test]
    fn the_top_left_corner_stays_when_the_size_changes() {
        let mut h = one_rect();
        h.input(StatsProperty::Angle, "45");
        let tl = top_left(h.get("r"));
        h.input(StatsProperty::Width, "400");
        assert_eq!(h.get("r").width, 400.);
        let now = top_left(h.get("r"));
        close(now[0], tl[0]);
        close(now[1], tl[1]);
        h.input(StatsProperty::Height, "400");
        assert_eq!(h.get("r").height, 400.);
        let now = top_left(h.get("r"));
        close(now[0], tl[0]);
        close(now[1], tl[1]);
    }

    // ---------------------------------------------------------------------------
    // stats for a non-generic element
    // ---------------------------------------------------------------------------

    #[test]
    fn text_element() {
        let mut h = H::new(vec![text("t", 20., 30., "Hello!", |_, _| {})]);
        h.select(&["t"]);
        assert_eq!(h.shown(StatsProperty::FontSize), Some(StatsValue::Num(20.)));
        h.input(StatsProperty::FontSize, "36");
        assert_eq!(h.get("t").text().unwrap().font_size, 36.);
        // a narrower box wraps the text, the original text kept
        let (height, wrapped) = (h.get("t").height, h.get("t").text().unwrap().text.clone());
        h.input(StatsProperty::Width, "30");
        assert!(h.get("t").height > height);
        assert_ne!(h.get("t").text().unwrap().text, wrapped);
        assert_eq!(h.get("t").text().unwrap().original_text, "Hello!");
        // at least 4
        h.input(StatsProperty::FontSize, "0");
        assert_eq!(h.get("t").text().unwrap().font_size, 4.);
    }

    #[test]
    fn frame_element() {
        let mut h = H::new(vec![frame("f", 150., 0., 150., 100.)]);
        h.select(&["f"]);
        // no angle for a frame
        assert_eq!(h.shown(StatsProperty::Angle), None);
        h.input(StatsProperty::Width, "250");
        assert_eq!(h.get("f").width, 250.);
        h.input(StatsProperty::Height, "500");
        assert_eq!(h.get("f").height, 500.);
    }

    #[test]
    fn image_element_keeps_its_aspect_ratio() {
        let img = new_image_element(opts("i", 0., 0., 200., 100.), None, None, None, None);
        let mut h = H::new(vec![img]);
        h.select(&["i"]);
        let ratio = 2.;
        h.input(StatsProperty::Width, "400");
        assert_eq!(h.get("i").width, 400.);
        assert_eq!(h.get("i").width / h.get("i").height, ratio);
        h.input(StatsProperty::Height, "80");
        assert_eq!(h.get("i").height, 80.);
        assert_eq!(h.get("i").width / h.get("i").height, ratio);
    }

    #[test]
    fn font_size_of_a_bound_text() {
        let mut c = rect("c", 0., 0., 200., 100.);
        c.bound_elements = Some(vec![BoundElement { id: "t".into(), kind: BoundType::Text }]);
        let t = text("t", 0., 0., "label", |t, o| { t.container_id = Some("c".into()); (o.width, o.height) = (200., 100.); });
        let mut h = H::new(vec![c, t]);
        h.select(&["c"]);
        assert_eq!(h.shown(StatsProperty::FontSize), Some(StatsValue::Num(20.)));
        h.input(StatsProperty::FontSize, "40");
        assert_eq!(h.get("t").text().unwrap().font_size, 40.);
    }

    // ---------------------------------------------------------------------------
    // stats for multiple elements
    // ---------------------------------------------------------------------------

    #[test]
    fn shows_mixed_for_different_values() {
        let mut h = H::new(vec![rect("r", 0., 0., 200., 100.), shape(ElementType::Ellipse, "e", 50., 50., 50., 50.), shape(ElementType::Diamond, "d", -100., -100., 225., 245.)]);
        h.select(&["r", "e", "d"]);
        assert_eq!(h.shown(StatsProperty::Width), Some(StatsValue::Mixed));
        assert_eq!(h.shown(StatsProperty::Height), Some(StatsValue::Mixed));
        assert_eq!(h.shown(StatsProperty::Angle), Some(StatsValue::Num(0.)));
        assert_eq!(StatsValue::Mixed.text("Mixed"), "Mixed");
        h.input(StatsProperty::Width, "250");
        for id in ["r", "e", "d"] { assert_eq!(h.get(id).width, 250.); }
        h.input(StatsProperty::Height, "450");
        for id in ["r", "e", "d"] { assert_eq!(h.get(id).height, 450.); }
    }

    #[test]
    fn a_field_shows_when_one_element_can_take_it() {
        let mut h = H::new(vec![text("t", 20., 30., "Hello!", |_, _| {}), rect("r", 0., 0., 200., 100.), frame("f", 150., 0., 150., 100.)]);
        h.select(&["t", "r", "f"]);
        assert_eq!(h.shown(StatsProperty::Width), Some(StatsValue::Mixed));
        assert_eq!(h.shown(StatsProperty::Height), Some(StatsValue::Mixed));
        assert_eq!(h.shown(StatsProperty::Angle), Some(StatsValue::Num(0.)));
        assert!(h.shown(StatsProperty::FontSize).is_some());
        h.input(StatsProperty::Width, "200");
        assert_eq!(h.get("r").width, 200.);
        assert_eq!(h.get("f").width, 200.);
        assert_eq!(h.get("t").width, 200.);
        h.input(StatsProperty::Angle, "40");
        close(h.get("r").angle, degrees_to_radians(40.));
        close(h.get("t").angle, degrees_to_radians(40.));
        assert_eq!(h.get("f").angle, 0.);
    }

    #[test]
    fn groups_are_single_units() {
        let g = vec!["g".to_string()];
        let mut a = rect("a", 0., 0., 100., 100.);
        let mut b = rect("b", 100., 100., 100., 100.);
        (a.group_ids, b.group_ids) = (g.clone(), g);
        let mut h = H::new(vec![a, b]);
        h.select(&["a", "b"]);
        h.a.selected_group_ids.insert("g".into(), true);
        assert_eq!(h.shown(StatsProperty::X), Some(StatsValue::Num(0.)));
        h.input(StatsProperty::X, "300");
        assert_eq!((h.get("a").x, h.get("b").x), (300., 400.));
        assert_eq!(h.shown(StatsProperty::X), Some(StatsValue::Num(300.)));
        h.input(StatsProperty::Y, "200");
        assert_eq!((h.get("a").y, h.get("b").y), (200., 300.));
        assert_eq!(h.shown(StatsProperty::Width), Some(StatsValue::Num(200.)));
        assert_eq!(h.shown(StatsProperty::Height), Some(StatsValue::Num(200.)));
        let group_size = |h: &H| { let b = get_common_bounds([h.get("a"), h.get("b")], &h.s); (b[2] - b[0], b[3] - b[1]) };
        h.input(StatsProperty::Width, "400");
        close(group_size(&h).0, 400.);
        h.input(StatsProperty::Width, "300");
        close(group_size(&h).0, 300.);
        h.input(StatsProperty::Height, "500");
        close(group_size(&h).1, 500.);
    }

    // ---------------------------------------------------------------------------
    // frame resizing behavior
    // ---------------------------------------------------------------------------

    #[test]
    fn a_wider_frame_takes_in_a_shape() {
        let mut h = H::new(vec![frame("f", 0., 0., 100., 103.), rect("r", 150., 50., 50., 50.)]);
        h.select(&["f"]);
        assert_eq!(h.get("r").frame_id, None);
        assert_eq!(h.shown(StatsProperty::Width), Some(StatsValue::Num(100.)));
        h.input(StatsProperty::Width, "250");
        assert_eq!(h.get("r").frame_id.as_deref(), Some("f"));
    }

    #[test]
    fn a_taller_frame_takes_in_shapes() {
        let mut h = H::new(vec![frame("f", 0., 0., 200., 100.), rect("r1", 50., 150., 50., 50.), rect("r2", 100., 180., 40., 40.)]);
        h.select(&["f"]);
        h.input(StatsProperty::Height, "250");
        assert_eq!(h.get("r1").frame_id.as_deref(), Some("f"));
        assert_eq!(h.get("r2").frame_id.as_deref(), Some("f"));
    }

    #[test]
    fn shapes_left_outside_the_frame_stay_out() {
        let mut h = H::new(vec![frame("f", 0., 0., 100., 100.), rect("in", 120., 50., 30., 30.), rect("out", 300., 50., 30., 30.)]);
        h.select(&["f"]);
        h.input(StatsProperty::Width, "200");
        assert_eq!(h.get("in").frame_id.as_deref(), Some("f"));
        assert_eq!(h.get("out").frame_id, None);
    }

    // ---------------------------------------------------------------------------
    // own: label drags, the grid step, the scene numbers
    // ---------------------------------------------------------------------------

    #[test]
    fn dragging_a_label_changes_by_pixels() {
        let mut h = one_rect();
        h.drag(StatsProperty::Width, 30., false);
        assert_eq!(h.get("r").width, 230.);
        h.drag(StatsProperty::X, -12., false);
        assert_eq!(h.get("r").x, -12.);
        // Shift: by steps of 10 (positions, sizes) and 15° (angles)
        h.drag(StatsProperty::Height, 7., true);
        assert_eq!(h.get("r").height, 110.);
        h.drag(StatsProperty::Angle, 20., true);
        close(h.get("r").angle, degrees_to_radians(15.));
        // a drag left of zero wraps the angle round
        h.drag(StatsProperty::Angle, -30., false);
        close(h.get("r").angle, degrees_to_radians(345.));
    }

    #[test]
    fn dragging_a_frame_size_takes_shapes_in_on_release() {
        let mut h = H::new(vec![frame("f", 0., 0., 100., 103.), rect("r", 150., 50., 50., 50.)]);
        h.select(&["f"]);
        h.drag(StatsProperty::Width, 150., false);
        assert_eq!(h.get("f").width, 250.);
        assert_eq!(h.get("r").frame_id.as_deref(), Some("f"));
    }

    #[test]
    fn drag_steps_follow_the_sensitivity() {
        let mut d = DragSteps::default();
        // the first move only marks where the pointer is
        assert_eq!(d.moved(0., 8.), None);
        assert_eq!(d.moved(5., 8.), None);
        assert_eq!(d.moved(9., 8.), Some(1.));
        assert_eq!(d.moved(30., 8.), Some(2.));
        assert_eq!(d.accumulated, 3.);
        assert_eq!(d.moved(10., 8.), Some(-2.));
    }

    #[test]
    fn grid_step() {
        assert_eq!(next_grid_step(5., StatsChange::Typed(12.4)), Some(12.));
        assert_eq!(next_grid_step(5., StatsChange::Typed(0.)), None);
        assert_eq!(next_grid_step(5., StatsChange::Typed(500.)), Some(100.));
        assert_eq!(next_grid_step(5., StatsChange::Typed(-3.)), Some(1.));
        assert_eq!(next_grid_step(5., StatsChange::Drag { accumulated: 1., instant: 1., by_step: false }), Some(6.));
        assert_eq!(next_grid_step(7., StatsChange::Drag { accumulated: 1., instant: 1., by_step: true }), Some(10.));
        assert_eq!(next_grid_step(1., StatsChange::Drag { accumulated: -1., instant: -1., by_step: false }), None);
    }

    #[test]
    fn scene_numbers() {
        let h = H::new(vec![rect("a", 0.4, 0., 100., 50.), rect("b", 200., 100., 50.6, 50.)]);
        assert_eq!(scene_stats(&h.s), (2, 251., 150.));
        assert_eq!(scene_stats(&Scene::new(vec![])), (0, 0., 0.));
        assert_eq!(js_number(-0.), "0");
        assert_eq!(js_number(12.5), "12.5");
    }
}
