//! The text tool's queries, the autoResize handle and alt-click cycling
//! (`text_tool.rs`): upstream Excalidraw tests @ 3a317b5 translated, each
//! pointer gesture replaced by the query the app makes for it:
//! - excalidraw/wysiwyg/textWysiwyg.test.tsx "Test container-bound text":
//!   "should bind text to a shape nested in a transparent one above it",
//!   "should not reach a shape below a filled one at its center",
//!   "should not let an arrow below a shape take its label off the arrow's
//!   path", "should not bind to a frame child's clipped-off part", "should
//!   label an arrow below a transparent shape when clicking its midpoint",
//!   "should bind text to a frame child container when single clicking its
//!   center" (the container found; binding and frames are the app's);
//!   "autoResize handle › unwraps a text clicked on its handle" (the hit).
//! - excalidraw/tests/selection.test.tsx "alt-click cycling": "selects the
//!   element below the selected one, wrapping around to the topmost",
//!   "cycles through the edited group's elements only".
//!
//! Skipped: the hover state's refreshes (modifiers, viewport), pending center
//! clicks, cursors, history and the handle's form factors: app pointer
//! behaviour, checked by tools/harness/board_text_tool.py.

mod board {
    use fdl_core::board::bounds::is_frame_clippable;
    use fdl_core::board::consts::DEFAULT_COLLISION_THRESHOLD;
    use fdl_core::board::frame::is_cursor_in_frame;
    use fdl_core::board::math::Point;
    use fdl_core::board::new_element::*;
    use fdl_core::board::random::reseed;
    use fdl_core::board::scene::Scene;
    use fdl_core::board::text_tool::*;
    use fdl_core::board::types::*;
    use fdl_core::board::utils::get_size_from_points;

    fn opts(id: &str, x: f64, y: f64, w: f64, h: f64) -> ElementOpts { ElementOpts { id: Some(id.into()), x, y, width: w, height: h, ..Default::default() } }
    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element { new_element(ElementType::Rectangle, opts(id, x, y, w, h)) }
    fn filled(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
        new_element(ElementType::Rectangle, ElementOpts { background_color: "#ffc9c9".into(), fill_style: FillStyle::Solid, ..opts(id, x, y, w, h) })
    }
    fn arrow(id: &str, x: f64, y: f64, points: Vec<Point>) -> Element {
        let (w, h) = get_size_from_points(&points);
        new_arrow_element(opts(id, x, y, w, h), points, None, Some(Arrowhead::Arrow), false, None)
    }

    /// What the app passes: its hit threshold at 100% and `isClippedByFrameAt`.
    fn container_at(s: &Scene, p: Point) -> Option<String> {
        let threshold = |e: &Element| (e.stroke_width / 2. + 0.1).max(0.85 * DEFAULT_COLLISION_THRESHOLD);
        let clipped = |e: &Element| e.frame_id.as_deref().and_then(|f| s.get_non_deleted_element(f)).is_some_and(|f| is_frame_clippable(e, s) && !is_cursor_in_frame(p[0], p[1], f, s));
        get_text_bindable_container_at_position(s.non_deleted_elements(), s, p, &threshold, &clipped).map(|e| e.id.clone())
    }

    #[test]
    fn innermost_centered_container_under_a_transparent_one() {
        reseed(1);
        // the outer one on top, with the same center
        let s = Scene::new(vec![rect("inner", 100., 100., 200., 100.), rect("outer", 50., 50., 300., 200.)]);
        assert_eq!(container_at(&s, [200., 150.]).as_deref(), Some("inner"));
        // off both centers: the top-most
        assert_eq!(container_at(&s, [70., 70.]).as_deref(), Some("outer"));
    }

    #[test]
    fn a_filled_shape_hides_what_is_below() {
        reseed(1);
        let s = Scene::new(vec![rect("inner", 100., 100., 200., 100.), filled("outer", 50., 50., 300., 200.)]);
        assert_eq!(container_at(&s, [200., 150.]).as_deref(), Some("outer"));
    }

    #[test]
    fn an_arrow_below_a_shape_is_hit_on_its_path_only() {
        reseed(1);
        // the arrow's midpoint (200, 200) is off the path at the shape's center
        let s = Scene::new(vec![arrow("arrow", 100., 100., vec![[0., 0.], [200., 200.]]), rect("shape", 65., 35., 300., 300.)]);
        assert_eq!(container_at(&s, [215., 185.]).as_deref(), Some("shape"));
    }

    #[test]
    fn a_frame_childs_clipped_part_is_not_hit() {
        reseed(1);
        let frame = new_frame_element(opts("frame", 0., 0., 200., 200.), None);
        // centered outside the frame, where it is clipped
        let child = new_element(ElementType::Rectangle, ElementOpts { frame_id: Some("frame".into()), ..opts("child", 160., 60., 100., 80.) });
        let s = Scene::new(vec![child, frame, rect("shape", 110., 0., 200., 200.)]);
        assert_eq!(container_at(&s, [210., 100.]).as_deref(), Some("shape"));
    }

    #[test]
    fn a_frame_child_is_found_through_its_frame() {
        reseed(1);
        let frame = new_frame_element(opts("frame", 0., 0., 200., 200.), None);
        let child = new_element(ElementType::Rectangle, ElementOpts { frame_id: Some("frame".into()), background_color: "red".into(), ..opts("rect", 10., 20., 90., 75.) });
        let s = Scene::new(vec![child, frame]);
        assert_eq!(container_at(&s, [55., 57.5]).as_deref(), Some("rect"));
    }

    #[test]
    fn an_arrow_midpoint_below_a_transparent_shape() {
        reseed(1);
        let s = Scene::new(vec![arrow("arrow", 100., 200., vec![[0., 0.], [150., 0.]]), rect("shape", 50., 50., 300., 200.)]);
        let found = container_at(&s, [175., 200.]);
        assert_eq!(found.as_deref(), Some("arrow"));
        assert!(snapped_to_center([175., 200.], s.get_element("arrow").unwrap(), &s).is_some());
    }

    /// The handle is right of the box and hits within its hitbox, at any zoom;
    /// a text too short on screen has none.
    #[test]
    fn auto_resize_handle() {
        reseed(1);
        let mut t = new_element(ElementType::Rectangle, opts("t", 100., 100., 300., 50.));
        for z in [0.5, 1., 2.] {
            let h = get_text_auto_resize_handle(&t, z).unwrap();
            let pad = get_text_box_padding(z);
            assert!((h.center[0] - (400. + pad + 12. / z)).abs() < 1e-9 && (h.center[1] - 125.).abs() < 1e-9);
            assert!((h.end[1] - h.start[1] - 16. / z).abs() < 1e-9);
            assert!(is_point_hitting_text_auto_resize_handle(h.center, &t, z));
            assert!(is_point_hitting_text_auto_resize_handle([h.center[0] + 4.9 / z, h.center[1] + 8.9 / z], &t, z));
            assert!(!is_point_hitting_text_auto_resize_handle([h.center[0] + 5.1 / z, h.center[1]], &t, z));
        }
        // rotated: the handle turns with the text
        t.angle = std::f64::consts::FRAC_PI_2;
        let h = get_text_auto_resize_handle(&t, 1.).unwrap();
        assert!((h.center[0] - 250.).abs() < 1e-9 && h.center[1] > 125.);
        assert!(is_point_hitting_text_auto_resize_handle([h.center[0] + 8., h.center[1]], &t, 1.));
        // 16 > (8 + 8) * 0.8
        t.height = 8.;
        assert!(get_text_auto_resize_handle(&t, 1.).is_none());
    }

    fn stack(bottom: &[&str], middle: &[&str]) -> Vec<Element> {
        let g = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        vec![
            new_element(ElementType::Rectangle, ElementOpts { group_ids: g(bottom), ..opts("bottom", 0., 0., 100., 100.) }),
            new_element(ElementType::Rectangle, ElementOpts { group_ids: g(middle), ..opts("middle", 10., 10., 100., 100.) }),
            rect("top", 20., 20., 100., 100.),
        ]
    }

    #[test]
    fn cycles_below_the_selected_wrapping_to_the_top() {
        reseed(1);
        let els = stack(&[], &[]);
        let hits: Vec<&Element> = els.iter().collect();
        let next = |sel: &str| get_selection_cycle_target(&hits, &[els.iter().find(|e| e.id == sel).unwrap()], None).map(|e| e.id.clone());
        assert_eq!(next("top").as_deref(), Some("middle"));
        assert_eq!(next("middle").as_deref(), Some("bottom"));
        assert_eq!(next("bottom").as_deref(), Some("top"));
        // two selected: nothing to cycle from
        assert!(get_selection_cycle_target(&hits, &[&els[0], &els[2]], None).is_none());
        // alone: itself
        assert_eq!(get_selection_cycle_target(&hits[2..], &[&els[2]], None).map(|e| e.id.as_str()), Some("top"));
    }

    #[test]
    fn cycles_within_the_edited_group() {
        reseed(1);
        let els = stack(&["group"], &["group"]);
        let hits: Vec<&Element> = els.iter().collect();
        assert_eq!(get_selection_cycle_target(&hits, &[&els[1]], Some("group")).map(|e| e.id.as_str()), Some("bottom"));
        assert_eq!(get_selection_cycle_target(&hits, &[&els[0]], Some("group")).map(|e| e.id.as_str()), Some("middle"));
        // outside the group, its elements are one unit: the group's top-most hit
        assert_eq!(get_selectable_unit(&els[0], None), "group");
        assert_eq!(get_selection_cycle_target(&hits, &[&els[2]], None).map(|e| e.id.as_str()), Some("middle"));
        assert_eq!(get_selection_cycle_target(&hits, &[&els[0], &els[1]], None).map(|e| e.id.as_str()), Some("top"));
    }
}
