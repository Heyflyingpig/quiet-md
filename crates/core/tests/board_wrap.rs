//! W (wrap / unwrap) and Tab (switch the shape type): upstream Excalidraw
//! tests @ 3a317b5 translated with their inputs and expected values.
//! - excalidraw/tests/wrap.test.tsx: all, through `action_toggle_wrap`. A
//!   key press is one toggle, its result applied; every change of the
//!   selection goes through `WrapMemory::observe`, as the app's commits do.
//!   `dragBy` moves the text (and, into a frame, sets its frame, which the
//!   app's drag decides).
//! - excalidraw/tests/convertElementType.test.tsx and
//!   convertElementType.binding.test.tsx: all, through
//!   `convert_element_types`.
//! - own: the Tab cycle, line ↔ arrow ↔ elbow round trips, labels shrinking
//!   to fit, `convertLineToElbow`, the panel.

mod board {
    use fdl_core::board::actions::*;
    use fdl_core::board::app_state::{AppState, SelectedLinearElement, ToolType};
    use fdl_core::board::binding::{NO_BINDING_HOOKS, get_binding_gap};
    use fdl_core::board::collision::distance_to_element;
    use fdl_core::board::consts::DEFAULT_FONT_FAMILY;
    use fdl_core::board::mutate::fix_timestamp;
    use fdl_core::board::new_element::*;
    use fdl_core::board::random::reseed;
    use fdl_core::board::scene::Scene;
    use fdl_core::board::text_measure::TestMeasure;
    use fdl_core::board::types::*;
    use fdl_core::board::utils::get_size_from_points;

    const M: &TestMeasure = &TestMeasure;
    const BLUE: &str = "#1971c2";
    const RED: &str = "#e03131";

    /// The board under test: its elements, app state and wrap memory.
    struct H { els: Vec<Element>, a: AppState, mem: WrapMemory }

    impl H {
        fn new(els: Vec<Element>) -> H { reseed(1); fix_timestamp(Some(1)); H { els, a: AppState::default(), mem: WrapMemory::default() } }
        fn get(&self, id: &str) -> &Element { self.els.iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no {id}")) }
        fn text(&self, id: &str) -> &TextData { self.get(id).text().unwrap() }
        fn container(&self, id: &str) -> Option<String> { self.text(id).container_id.clone() }
        fn select(&mut self, ids: &[&str]) {
            self.a.selected_element_ids = ids.iter().map(|s| s.to_string()).collect();
            self.mem.observe(&self.a.selected_element_ids);
        }
        fn selected(&self) -> Vec<String> { self.a.selected_element_ids.iter().cloned().collect() }
        fn apply(&mut self, r: ActionResult) {
            if let Some(e) = r.elements { self.els = e; }
            if let Some(a) = r.app_state { self.a = a; }
            self.mem.observe(&self.a.selected_element_ids);
        }
        fn w(&mut self) { let r = action_toggle_wrap(&self.els, &self.a, &mut self.mem, M, &NO_BINDING_HOOKS); self.apply(r); }
        /// `dragBy`: the element moves (the app's drag; `frame`: where it lands).
        fn drag(&mut self, id: &str, dx: f64, dy: f64, frame: Option<&str>) {
            let e = self.els.iter_mut().find(|e| e.id == id).unwrap();
            (e.x, e.y) = (e.x + dx, e.y + dy);
            if let Some(f) = frame { e.frame_id = Some(f.into()); }
            e.version += 1;
        }
        fn convert(&mut self, next: Option<ConvertibleType>, back: bool, cache: &ConversionCache) {
            let sel: Vec<Element> = self.els.iter().filter(|e| self.a.selected_element_ids.contains(&e.id)).cloned().collect();
            let refs: Vec<&Element> = sel.iter().collect();
            let t = get_conversion_type_from_elements(&refs);
            let r = convert_element_types(&self.els, &self.a, t, next, back, cache, M, &NO_BINDING_HOOKS);
            self.apply(r);
        }
    }

    fn opts(id: &str, x: f64, y: f64, w: f64, h: f64) -> ElementOpts { ElementOpts { id: Some(id.into()), x, y, width: w, height: h, seed: Some(1), ..Default::default() } }
    /// `API.createElement` of a shape (100 × 100 by default).
    fn shape(ty: ElementType, id: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
        match ty {
            ElementType::StickyNote => new_sticky_note_element(opts(id, x, y, w, h), Some(h)),
            _ => new_element(ty, opts(id, x, y, w, h)),
        }
    }
    fn arrow(id: &str, x: f64, y: f64, points: Vec<[f64; 2]>) -> Element {
        let (w, h) = get_size_from_points(&points);
        new_arrow_element(opts(id, x, y, w, h), points, None, Some(Arrowhead::Arrow), false, None)
    }
    fn line(id: &str, x: f64, y: f64, points: Vec<[f64; 2]>) -> Element {
        let (w, h) = get_size_from_points(&points);
        new_linear_element(opts(id, x, y, w, h), points, None)
    }
    fn text(id: &str, x: f64, y: f64, s: &str, f: impl FnOnce(&mut TextOpts, &mut ElementOpts)) -> Element {
        let mut t = TextOpts { text: s.into(), font_size: Some(20.), font_family: Some(DEFAULT_FONT_FAMILY), ..Default::default() };
        let mut o = opts(id, x, y, 0., 0.);
        f(&mut t, &mut o);
        new_text_element(t, o, M)
    }
    fn bound(items: &[(&str, BoundType)]) -> Option<Vec<BoundElement>> { Some(items.iter().map(|(id, k)| BoundElement { id: id.to_string(), kind: *k }).collect()) }

    /// `createLabeled`: a 200 × 100 container with its label.
    fn labeled(ty: ElementType, id: &str, b: Option<Vec<BoundElement>>) -> [Element; 2] {
        let mut c = shape(ty, id, 0., 0., 200., 100.);
        let lid = format!("{id}-label");
        c.bound_elements = b.or_else(|| bound(&[(&lid, BoundType::Text)]));
        let l = text(&lid, 50., 40., id, |t, _| { t.container_id = Some(id.into()); t.text_align = Some(TextAlign::Center); t.vertical_align = Some(VerticalAlign::Middle); });
        [c, l]
    }

    /// `API.createLabeledArrow`.
    fn labeled_arrow() -> [Element; 2] {
        let mut a = arrow("arrow", 0., 0., vec![[0., 0.], [100., 100.]]);
        let l = text("label", 0., 0., "label", |t, o| { t.container_id = Some("arrow".into()); (o.width, o.height) = (50., 20.); });
        a.bound_elements = bound(&[("label", BoundType::Text)]);
        [a, l]
    }

    // ---------------------------------------------------------------------------
    // wrap.test.tsx
    // ---------------------------------------------------------------------------

    #[test]
    fn binds_a_text_to_the_selected_container() {
        let mut h = H::new(vec![shape(ElementType::Rectangle, "rect", 0., 0., 100., 100.), text("text", 300., 0., "text", |_, _| {})]);
        h.select(&["rect", "text"]);
        h.w();
        assert_eq!(h.container("text").as_deref(), Some("rect"));
        assert_eq!(h.selected(), ["rect"]);
    }

    #[test]
    fn binds_a_text_to_the_selected_arrow_selecting_the_arrow_to_edit() {
        let mut h = H::new(vec![arrow("arrow", 0., 0., vec![[0., 0.], [100., 100.]]), text("text", 300., 0., "text", |_, _| {})]);
        h.select(&["arrow", "text"]);
        h.w();
        assert_eq!(h.container("text").as_deref(), Some("arrow"));
        assert_eq!(h.a.selected_linear_element.as_ref().map(|s| s.element_id.as_str()), Some("arrow"));
    }

    #[test]
    fn wraps_a_text_in_a_default_rectangle_of_the_texts_color() {
        let mut h = H::new(vec![text("text", 0., 0., "text", |_, o| o.stroke_color = BLUE.into())]);
        h.select(&["text"]);
        h.a.current_item_stroke_color = RED.into();
        h.a.current_item_background_color = "#ffec99".into();
        h.a.current_item_stroke_style = StrokeStyle::Dashed;
        h.w();
        let c = h.get(&h.container("text").unwrap());
        assert_eq!((c.stroke_color.as_str(), c.background_color.as_str(), c.stroke_style), (BLUE, "transparent", StrokeStyle::Solid));
    }

    #[test]
    fn wraps_texts_keeping_labeled_containers_selected_to_unwrap_next() {
        let [r, l] = labeled(ElementType::Rectangle, "rect", None);
        let mut h = H::new(vec![r, l, text("text", 300., 0., "text", |_, _| {})]);
        h.select(&["rect", "text"]);
        h.w();
        let cid = h.container("text").unwrap();
        let mut want = vec![cid.clone(), "rect".to_string()];
        want.sort();
        assert_eq!(h.selected(), want);
        h.w();
        assert!(h.get("rect").is_deleted);
        assert!(h.get(&cid).is_deleted);
        assert_eq!(h.container("rect-label"), None);
        assert_eq!(h.container("text"), None);
        assert_eq!(h.selected(), ["rect-label", "text"]);
    }

    #[test]
    fn unwraps_a_text_as_it_rendered_at_a_fixed_width() {
        let mut h = H::new(vec![shape(ElementType::Rectangle, "rect", 0., 0., 120., 100.), text("text", 300., 0., "a label long enough to wrap", |_, _| {})]);
        h.select(&["rect", "text"]);
        h.w();
        let (width, wrapped) = (h.get("text").width, h.text("text").text.clone());
        assert!(wrapped.contains('\n'));
        h.select(&["rect"]);
        h.w();
        let t = h.text("text");
        assert_eq!((t.container_id.clone(), t.auto_resize, h.get("text").width, t.text.clone()), (None, false, width, wrapped));
        h.w();
        assert_eq!((h.container("text").as_deref(), h.text("text").auto_resize), (Some("rect"), true));
    }

    #[test]
    fn brings_back_the_unwrapped_containers_arrows_included() {
        let [d, l] = labeled(ElementType::Diamond, "diamond", bound(&[("diamond-label", BoundType::Text), ("arrow", BoundType::Arrow)]));
        let mut a = arrow("arrow", 100., 400., vec![[0., 0.], [0., -300.]]);
        let end = FixedPointBinding { element_id: "diamond".into(), fixed_point: [0.5, 1.], mode: BindMode::Orbit };
        a.linear_mut().unwrap().end_binding = Some(end.clone());
        let mut h = H::new(vec![d, l, a]);
        h.select(&["diamond"]);
        h.w();
        assert!(h.get("diamond").is_deleted);
        assert_eq!(h.get("arrow").linear().unwrap().end_binding.as_ref().map(|b| b.element_id.as_str()), Some("diamond-label"));
        assert_eq!(h.get("diamond-label").bound_elements, bound(&[("arrow", BoundType::Arrow)]));
        assert_eq!(h.selected(), ["diamond-label"]);
        h.w();
        assert!(!h.get("diamond").is_deleted);
        assert_eq!(h.container("diamond-label").as_deref(), Some("diamond"));
        assert_eq!(h.get("arrow").linear().unwrap().end_binding, Some(end));
        assert_eq!(h.get("diamond").bound_elements, bound(&[("diamond-label", BoundType::Text), ("arrow", BoundType::Arrow)]));
        assert_eq!(h.get("diamond-label").bound_elements, None);
        assert_eq!(h.selected(), ["diamond"]);
    }

    #[test]
    fn brings_back_an_unwrapped_arrow() {
        let [a, l] = labeled_arrow();
        let mut h = H::new(vec![a, l]);
        h.select(&["arrow"]);
        h.w();
        assert!(h.get("arrow").is_deleted);
        assert_eq!(h.selected(), ["label"]);
        h.w();
        assert!(!h.get("arrow").is_deleted);
        assert_eq!(h.container("label").as_deref(), Some("arrow"));
        assert_eq!(h.selected(), ["arrow"]);
    }

    #[test]
    fn drops_the_point_editor_of_an_unwrapped_arrow() {
        let [a, l] = labeled_arrow();
        let mut h = H::new(vec![a, l]);
        h.select(&["arrow"]);
        h.a.selected_linear_element = Some(SelectedLinearElement { element_id: "arrow".into(), is_editing: true });
        h.w();
        assert_eq!(h.a.selected_linear_element, None);
    }

    #[test]
    fn brings_a_note_back_with_the_labels_font_size_and_color() {
        let mut h = H::new(vec![shape(ElementType::StickyNote, "note", 0., 0., 200., 200.), text("text", 0., 0., "note", |_, _| {})]);
        h.select(&["note", "text"]);
        h.w();
        assert_eq!(h.text("text").base_font_size, Some(20.));
        h.select(&["note"]);
        h.w();
        let r = action_change_font_size(&h.els, &h.a, 36., M, &NO_BINDING_HOOKS);
        h.apply(r);
        let r = action_change_stroke_color(&h.els, &h.a, RED);
        h.apply(r);
        h.w();
        let t = h.text("text");
        assert_eq!((t.container_id.as_deref(), t.base_font_size, h.get("text").stroke_color.as_str()), (Some("note"), Some(36.), RED));
        assert_eq!(h.get("note").stroke_color, RED);
    }

    #[test]
    fn wraps_in_a_new_container_once_the_selection_changed() {
        let [d, l] = labeled(ElementType::Diamond, "diamond", None);
        let mut h = H::new(vec![d, l]);
        h.select(&["diamond"]);
        h.w();
        h.select(&[]);
        h.select(&["diamond-label"]);
        h.w();
        assert!(h.get("diamond").is_deleted);
        let c = h.container("diamond-label").unwrap();
        assert_eq!(h.get(&c).ty(), ElementType::Rectangle);
    }

    #[test]
    fn brings_the_container_back_where_its_text_was_moved() {
        let [d, l] = labeled(ElementType::Diamond, "diamond", None);
        let mut h = H::new(vec![d, l]);
        h.select(&["diamond"]);
        h.w();
        h.drag("diamond-label", 100., 50., None);
        h.w();
        let d = h.get("diamond");
        assert_eq!((d.is_deleted, d.x, d.y), (false, 100., 50.));
        assert_eq!(h.container("diamond-label").as_deref(), Some("diamond"));
    }

    #[test]
    fn doesnt_count_resizing_the_text_as_moving_it() {
        let [r, l] = labeled(ElementType::Rectangle, "rect", None);
        let mut h = H::new(vec![r, l]);
        h.select(&["rect"]);
        h.w();
        let r = action_change_font_size(&h.els, &h.a, 36., M, &NO_BINDING_HOOKS);
        h.apply(r);
        h.drag("rect-label", 100., 50., None);
        h.w();
        assert!((h.get("rect").x - 100.).abs() < 0.5 && (h.get("rect").y - 50.).abs() < 0.5, "{:?}", (h.get("rect").x, h.get("rect").y));
    }

    #[test]
    fn brings_the_container_back_into_the_frame_its_text_was_moved_to() {
        let [d, l] = labeled(ElementType::Diamond, "diamond", None);
        let frame = new_frame_element(opts("frame", 400., -100., 400., 400.), None);
        let mut h = H::new(vec![frame, d, l]);
        h.select(&["diamond"]);
        h.w();
        h.drag("diamond-label", 500., 0., Some("frame"));
        h.w();
        assert_eq!(h.get("diamond").frame_id.as_deref(), Some("frame"));
        let ids: Vec<&str> = h.els.iter().map(|e| e.id.as_str()).collect();
        let at = |id: &str| ids.iter().position(|x| *x == id).unwrap();
        assert_eq!(at("diamond"), at("diamond-label") - 1);
    }

    #[test]
    fn leaves_an_arrow_connecting_elements_in_place() {
        let mut r = shape(ElementType::Rectangle, "rect", 300., 0., 100., 100.);
        r.bound_elements = bound(&[("arrow", BoundType::Arrow)]);
        let mut a = arrow("arrow", 0., 50., vec![[0., 0.], [295., 0.]]);
        a.linear_mut().unwrap().end_binding = Some(FixedPointBinding { element_id: "rect".into(), fixed_point: [0., 0.5], mode: BindMode::Orbit });
        a.bound_elements = bound(&[("label", BoundType::Text)]);
        let l = text("label", 120., 40., "label", |t, _| t.container_id = Some("arrow".into()));
        let mut h = H::new(vec![r, a, l]);
        h.select(&["arrow"]);
        h.w();
        h.drag("label", 100., 200., None);
        h.w();
        let a = h.get("arrow");
        assert_eq!((a.is_deleted, a.x), (false, 0.));
        assert_eq!(h.container("label").as_deref(), Some("arrow"));
        assert_eq!(h.get("rect").bound_elements, bound(&[("arrow", BoundType::Arrow)]));
    }

    /// `createFrameWithChildren`.
    fn frame_with_children() -> H {
        let frame = new_frame_element(opts("frame", 0., 0., 500., 500.), None);
        let kids = ["a", "b"].iter().enumerate().map(|(i, id)| { let mut e = shape(ElementType::Rectangle, id, 50. + i as f64 * 200., 50., 100., 100.); e.frame_id = Some("frame".into()); e });
        H::new(kids.chain([frame]).collect())
    }

    #[test]
    fn frames_removes_a_selected_frame_along_with_its_children() {
        let mut h = frame_with_children();
        h.select(&["frame", "a", "b"]);
        h.w();
        assert!(h.get("frame").is_deleted);
        assert_eq!((h.get("a").frame_id.clone(), h.get("b").frame_id.clone()), (None, None));
        assert_eq!(h.selected(), ["a", "b"]);
    }

    #[test]
    fn frames_removes_the_frame_when_all_its_children_are_selected() {
        let mut h = frame_with_children();
        h.select(&["a", "b"]);
        let r = action_wrap_selection_in_frame(&h.els, &h.a);
        h.apply(r);
        assert!(h.get("frame").is_deleted);
        assert_eq!(h.get("a").frame_id, None);
        assert_eq!(h.selected(), ["a", "b"]);
    }

    #[test]
    fn frames_moves_some_of_a_frames_children_into_a_new_frame() {
        let mut h = frame_with_children();
        h.select(&["a"]);
        h.w();
        assert!(!h.get("frame").is_deleted);
        let f = h.get("a").frame_id.clone().unwrap();
        assert_ne!(f, "frame");
        assert_eq!(h.get(&f).ty(), ElementType::Frame);
        assert_eq!(h.get("b").frame_id.as_deref(), Some("frame"));
    }

    #[test]
    fn frames_drops_the_point_editor_of_an_arrow_it_frames() {
        let mut h = H::new(vec![arrow("arrow", 0., 0., vec![[0., 0.], [100., 100.]])]);
        h.select(&["arrow"]);
        h.a.selected_linear_element = Some(SelectedLinearElement { element_id: "arrow".into(), is_editing: false });
        h.w();
        assert!(h.get("arrow").frame_id.is_some());
        assert_eq!(h.a.selected_linear_element, None);
    }

    #[test]
    fn frames_leaves_several_frames_be() {
        let frames = vec![new_frame_element(opts("frame0", 0., 0., 100., 100.), None), new_frame_element(opts("frame1", 600., 0., 100., 100.), None)];
        let mut h = H::new(frames.clone());
        h.select(&["frame0", "frame1"]);
        h.w();
        assert_eq!(h.els, frames);
    }

    #[test]
    fn frames_wraps_shapes_with_padding_and_an_image_edge_to_edge() {
        let mut h = H::new(vec![shape(ElementType::Rectangle, "r", 100., 100., 100., 100.)]);
        h.select(&["r"]);
        h.w();
        let f = h.get(&h.get("r").frame_id.clone().unwrap()).clone();
        assert_eq!((f.x, f.y, f.width), (84., 84., 132.));
        h.els.push(new_image_element(opts("img", 400., 100., 300., 200.), None, None, None, None));
        h.els.push(shape(ElementType::Rectangle, "mark", 450., 150., 50., 50.));
        h.select(&["img", "mark"]);
        h.w();
        let f = h.get(&h.get("img").frame_id.clone().unwrap());
        assert_eq!((f.x, f.y, f.width, f.height), (400., 100., 300., 200.));
    }

    #[test]
    fn toggle_wrap_needs_a_selection() {
        let h = H::new(vec![shape(ElementType::Rectangle, "r", 0., 0., 10., 10.)]);
        assert!(!can_toggle_wrap(&h.els, &h.a));
        let mut h = h;
        h.select(&["r"]);
        assert!(can_toggle_wrap(&h.els, &h.a));
    }

    // ---------------------------------------------------------------------------
    // convertElementType.test.tsx, convertElementType.binding.test.tsx
    // ---------------------------------------------------------------------------

    #[test]
    fn recalculates_roundness_type_when_switching_between_generic_shapes() {
        let mut r = shape(ElementType::Rectangle, "r", 0., 0., 100., 100.);
        r.roundness = Some(Roundness { kind: roundness::ADAPTIVE_RADIUS, value: None });
        let mut h = H::new(vec![r]);
        h.select(&["r"]);
        let cache = ConversionCache::default();
        h.convert(Some(ConvertibleType::Diamond), false, &cache);
        assert_eq!((h.els[0].ty(), h.els[0].roundness.map(|r| r.kind)), (ElementType::Diamond, Some(roundness::PROPORTIONAL_RADIUS)));
        h.convert(Some(ConvertibleType::Rectangle), false, &cache);
        assert_eq!((h.els[0].ty(), h.els[0].roundness.map(|r| r.kind)), (ElementType::Rectangle, Some(roundness::ADAPTIVE_RADIUS)));
    }

    #[test]
    fn convert_element_type_keeps_bound_arrows_attached() {
        let cases = [
            (ElementType::Rectangle, ConvertibleType::Diamond, [1., 0.25]),
            (ElementType::Rectangle, ConvertibleType::Ellipse, [1., 0.1]),
            (ElementType::Ellipse, ConvertibleType::Rectangle, [0.9, 0.2]),
            (ElementType::Diamond, ConvertibleType::Rectangle, [0.75, 0.25]),
        ];
        for elbowed in [false, true] {
            for (from, to, fixed_point) in cases {
                let mut s = shape(from, "s", 0., 0., 200., 200.);
                s.bound_elements = bound(&[("a", BoundType::Arrow)]);
                let (w, hh) = get_size_from_points(&[[0., 0.], [-200., 0.]]);
                let mut a = new_arrow_element(opts("a", 400., 50., w, hh), vec![[0., 0.], [-200., 0.]], None, Some(Arrowhead::Arrow), elbowed, None);
                a.linear_mut().unwrap().end_binding = Some(FixedPointBinding { element_id: "s".into(), fixed_point, mode: BindMode::Orbit });
                let mut h = H::new(vec![s, a]);
                h.select(&["s"]);
                h.convert(Some(to), false, &ConversionCache::default());
                assert_eq!(h.els[0].ty().as_str(), to.as_str(), "elbowed={elbowed}");
                let a = h.get("a");
                let p = a.points().unwrap();
                let end = [a.x + p[p.len() - 1][0], a.y + p[p.len() - 1][1]];
                let scene = Scene::new(h.els.clone());
                let d = distance_to_element(&h.els[0], &scene, end);
                assert!(d <= get_binding_gap(h.els[0].stroke_width) + 1., "elbowed={elbowed} {from:?} -> {to:?}: {d}");
            }
        }
    }

    // ---------------------------------------------------------------------------
    // own
    // ---------------------------------------------------------------------------

    #[test]
    fn tab_cycles_through_the_family_and_back() {
        let mut h = H::new(vec![shape(ElementType::Rectangle, "r", 0., 0., 100., 100.), line("l", 0., 200., vec![[0., 0.], [100., 50.]])]);
        h.select(&["r", "l"]);
        h.a.active_tool.ty = ToolType::Rectangle;
        let cache = ConversionCache::default();
        // generic wins; the line is left be
        for ty in [ElementType::Diamond, ElementType::Ellipse, ElementType::Rectangle] { h.convert(None, false, &cache); assert_eq!(h.get("r").ty(), ty); }
        assert_eq!(h.get("l").ty(), ElementType::Line);
        assert_eq!(h.a.active_tool.ty, ToolType::Selection);
        h.convert(None, true, &cache);
        assert_eq!(h.get("r").ty(), ElementType::Ellipse);
        // mixed: the first type
        h.els.push(shape(ElementType::Diamond, "d", 300., 0., 100., 100.));
        h.select(&["r", "d"]);
        h.convert(None, false, &cache);
        assert_eq!((h.get("r").ty(), h.get("d").ty()), (ElementType::Rectangle, ElementType::Rectangle));
    }

    #[test]
    fn lines_go_round_and_come_back_as_they_were() {
        let mut h = H::new(vec![line("l", 0., 0., vec![[0., 0.], [100., 50.], [200., 40.]])]);
        h.select(&["l"]);
        let mut cache = ConversionCache::default();
        let remember = |h: &H, c: &mut ConversionCache| { let s: Vec<&Element> = h.els.iter().filter(|e| e.id == "l").collect(); let sc = Scene::new(h.els.clone()); c.remember(&s, &sc); };
        remember(&h, &mut cache);
        let orig = h.get("l").points().unwrap().to_vec();
        let subs = [ConvertibleType::SharpArrow, ConvertibleType::CurvedArrow, ConvertibleType::ElbowArrow, ConvertibleType::Line];
        for want in subs {
            h.convert(None, false, &cache);
            remember(&h, &mut cache);
            let e = h.get("l");
            assert_eq!(get_linear_element_sub_type(e), want);
            assert_eq!(h.a.selected_linear_element.as_ref().map(|s| s.element_id.as_str()), Some("l"));
            match want {
                ConvertibleType::SharpArrow => assert_eq!((e.roundness, e.linear().unwrap().end_arrowhead), (None, h.a.current_item_end_arrowhead)),
                ConvertibleType::CurvedArrow => assert_eq!(e.roundness.map(|r| r.kind), Some(roundness::PROPORTIONAL_RADIUS)),
                ConvertibleType::ElbowArrow => {
                    let p = e.points().unwrap();
                    assert!(p.windows(2).all(|w| w[0][0] == w[1][0] || w[0][1] == w[1][1]), "orthogonal: {p:?}");
                    assert_eq!(e.linear().unwrap().end_arrowhead, Some(Arrowhead::Arrow));
                }
                _ => {}
            }
        }
        // back to the line it was: its points too
        assert_eq!(h.get("l").points().unwrap(), &orig[..]);
        assert_eq!(h.get("l").linear().unwrap().end_arrowhead, None);
    }

    #[test]
    fn bound_and_labeled_arrows_dont_convert() {
        let mut a = arrow("a", 0., 0., vec![[0., 0.], [100., 0.]]);
        let b = arrow("b", 0., 0., vec![[0., 0.], [100., 0.]]);
        a.linear_mut().unwrap().start_binding = Some(FixedPointBinding { element_id: "x".into(), fixed_point: [0.5, 0.5], mode: BindMode::Orbit });
        let [la, ll] = labeled_arrow();
        assert_eq!(get_conversion_type_from_elements(&[&a]), None);
        assert_eq!(get_conversion_type_from_elements(&[&la, &ll]), None);
        assert_eq!(get_conversion_type_from_elements(&[&a, &b]), Some(ConversionType::Linear));
        let t = text("t", 0., 0., "t", |_, _| {});
        assert_eq!(get_conversion_type_from_elements(&[&t]), None);
        assert_eq!(get_conversion_type_from_elements(&[]), None);
    }

    #[test]
    fn the_panel_hangs_from_the_bottom_left() {
        let r = shape(ElementType::Rectangle, "r", 10., 20., 100., 50.);
        let d = shape(ElementType::Diamond, "d", 200., 0., 100., 100.);
        let scene = Scene::new(vec![r.clone(), d.clone()]);
        let p = conversion_panel(&[&r], &scene).unwrap();
        assert_eq!((p.conversion_type, p.current, p.anchor), (ConversionType::Generic, Some(ConvertibleType::Rectangle), [10., 70.]));
        assert_eq!(p.types, GENERIC_TYPES.to_vec());
        let p = conversion_panel(&[&r, &d], &scene).unwrap();
        assert_eq!((p.current, p.anchor), (None, [10., 100.]));
    }

    #[test]
    fn a_label_shrinks_to_fit_its_new_shape() {
        let [mut r, l] = labeled(ElementType::Rectangle, "rect", None);
        r.width = 120.;
        let mut h = H::new(vec![r, l]);
        // lay the label out in the rectangle, then make it long
        h.els[1].text_mut().unwrap().original_text = "a long label in a box".into();
        h.els[1].text_mut().unwrap().text = "a long label in a box".into();
        h.select(&["rect"]);
        let mut cache = ConversionCache::default();
        let s: Vec<Element> = h.els.iter().filter(|e| e.id == "rect").cloned().collect();
        let sc = Scene::new(h.els.clone());
        cache.remember(&s.iter().collect::<Vec<_>>(), &sc);
        h.convert(Some(ConvertibleType::Diamond), false, &cache);
        let size = h.text("rect-label").font_size;
        assert!(size < 20., "{size}");
        // back to the rectangle: the size the popup first saw, fitted again
        h.convert(Some(ConvertibleType::Rectangle), false, &cache);
        assert!(h.text("rect-label").font_size >= size);
    }

    #[test]
    fn convert_line_to_elbow_routes_orthogonally() {
        assert_eq!(convert_line_to_elbow(&[[0., 0.], [100., 100.]]), vec![[0., 0.], [0., 100.], [100., 100.]]);
        // a small offset snaps onto the axis
        assert_eq!(convert_line_to_elbow(&[[0., 0.], [100., 10.]]), vec![[0., 0.], [100., 0.]]);
        // repeated points and colinear middles go
        assert_eq!(convert_line_to_elbow(&[[0., 0.], [0., 0.], [50., 0.], [100., 0.]]), vec![[0., 0.], [100., 0.]]);
        assert!(convert_line_to_elbow(&[]).is_empty());
    }
}
