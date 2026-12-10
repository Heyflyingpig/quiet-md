//! Canvas search (`board::search`) and the command palette's matching
//! (`board::fuzzy`): upstream Excalidraw tests @ 3a317b5 translated where
//! there are some, from excalidraw/tests/search.test.tsx:
//! - "should match text and cycle through matches on Enter" (`two_texts_cycle`);
//! - "should match text split across multiple lines" (`wrapped_text_lines`);
//! - "should match frame names" (`frame_names`).
//!
//! The toggling and focus tests there are the app's (tools/harness/board_search.py).
//! The rest checks the focus viewport against upstream's formulas and the
//! palette's ranking on our command labels.

mod board {
    use fdl_core::board::fuzzy::{filter, haystack, palette_query};
    use fdl_core::board::new_element::*;
    use fdl_core::board::search::*;
    use fdl_core::board::text_measure::TestMeasure;
    use fdl_core::board::types::*;
    use fdl_core::board::viewport::{Canvas, Offsets, Viewport};

    fn text(id: &str, s: &str, x: f64, y: f64) -> Element {
        let t = TextOpts { text: s.into(), original_text: None, font_size: None, font_family: None, text_align: None, vertical_align: None, container_id: None, line_height: None,
            auto_resize: None, label_position: None, base_font_size: None };
        new_text_element(t, ElementOpts { id: Some(id.into()), ..ElementOpts::at(x, y) }, &TestMeasure)
    }

    fn frame(id: &str, name: Option<&str>, y: f64) -> Element {
        new_frame_element(ElementOpts { id: Some(id.into()), width: 400., height: 300., ..ElementOpts::at(0., y) }, name.map(str::to_owned))
    }

    #[test]
    fn two_texts_cycle() {
        let els = [text("a", "test one", 0., 0.), text("b", "test two", 0., 50.)];
        let (items, focus) = handle_search(&els, "test", 1., &TestMeasure, |_| true);
        assert_eq!(items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        // the first visible match has the focus; Enter goes on, around
        assert_eq!(focus, Some(0));
        let f = next_index(focus, items.len());
        assert_eq!(f, Some(1));
        assert_eq!(next_index(f, items.len()), Some(0));
        assert_eq!(prev_index(Some(0), items.len()), Some(1));
        // nothing visible: no focus yet (-1), the first ↓ goes to the first match
        let (_, none) = handle_search(&els, "TEST", 1., &TestMeasure, |_| false);
        assert_eq!(none, Some(-1));
        assert_eq!(next_index(none, 2), Some(0));
        assert_eq!(handle_search(&els, "", 1., &TestMeasure, |_| true), (vec![], None));
    }

    #[test]
    fn wrapped_text_lines() {
        let mut e = text("w", "", 0., 0.);
        let t = e.text_mut().unwrap();
        t.text = "t\ne\ns\nt \nt\ne\nx\nt \ns\np\nli\nt \ni\nn\nt\no\nm\nu\nlt\ni\np\nl\ne \nli\nn\ne\ns".into();
        t.original_text = "test text split into multiple lines".into();
        let (items, _) = handle_search([&e], "test", 1., &TestMeasure, |_| true);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].matched_lines.len(), 4);
        let (items, _) = handle_search([&e], "ext spli", 1., &TestMeasure, |_| true);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].matched_lines.len(), 6);
        // from the sixth wrapped line on, each box a line further down
        let ys: Vec<f64> = items[0].matched_lines.iter().map(|l| l.offset_y).collect();
        let step = ys[1] - ys[0];
        assert!(step > 0. && ys.iter().enumerate().all(|(i, y)| (y - (5 + i) as f64 * step).abs() < 1e-9), "{ys:?}");
    }

    #[test]
    fn frame_names() {
        let els = [frame("f", Some("Frame: name test for frame, yes, frame!"), 0.)];
        let (items, _) = handle_search(&els, "frame", 1., &TestMeasure, |_| true);
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|m| m.frame));
        // the name over the frame: 14px Assistant, above its 2px stroke
        let l = &items[1].matched_lines[0];
        assert_eq!((l.offset_x, l.width), (210., 50.));
        assert!(l.offset_y < -2.);
        // an unnamed frame is searched by its default name
        let (items, _) = handle_search(&[frame("g", None, 0.)], "fra", 1., &TestMeasure, |_| true);
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn frames_first_then_by_y() {
        let els = [text("low", "apple", 0., 300.), frame("f", Some("apple frame"), 500.), text("high", "Apple pie", 0., -10.)];
        let (items, focus) = handle_search(&els, "apple", 1., &TestMeasure, |e| e.id == "low");
        assert_eq!(items.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["f", "high", "low"]);
        assert_eq!(focus, Some(2));
        // (the query stands for the match; the space before what follows doubled, as upstream's)
        assert_eq!(items[1].preview.preview_text, "apple  pie");
    }

    #[test]
    fn centered_text_offsets() {
        let mut e = text("c", "ab cd", 0., 0.);
        e.width = 200.;
        e.text_mut().unwrap().text_align = TextAlign::Center;
        let (items, _) = handle_search([&e], "cd", 1., &TestMeasure, |_| true);
        // "ab cd" is 50 wide: 75 in, then "ab " (30)
        assert_eq!(items[0].matched_lines[0].offset_x, 105.);
    }

    #[test]
    fn focus_viewport_follows_upstream() {
        let c = Canvas { offset_left: 0., offset_top: 0., width: 1000., height: 800. };
        let e = text("t", "hello", 100., 100.);
        let (items, _) = handle_search([&e], "hello", 1., &TestMeasure, |_| true);
        let o = Offsets::default();
        // in view and legible: left alone
        assert_eq!(focus_viewport(&e, &items[0], Viewport { scroll_x: 0., scroll_y: 0., zoom: 1. }, c, o), None);
        // off screen: centered, no closer than 100%
        let v = focus_viewport(&e, &items[0], Viewport { scroll_x: -5000., scroll_y: 0., zoom: 1. }, c, o).unwrap();
        assert_eq!(v.zoom, 1.);
        assert!((v.scroll_x + 125. - 500.).abs() < 1e-9);
        // tiny at this zoom (20px × 0.5 < 14): fills the view
        let v = focus_viewport(&e, &items[0], Viewport { scroll_x: 0., scroll_y: 0., zoom: 0.5 }, c, o).unwrap();
        assert_eq!(v.zoom, 1.);
        let mut small = e.clone();
        small.text_mut().unwrap().font_size = 10.;
        let (items, _) = handle_search([&small], "hello", 1., &TestMeasure, |_| true);
        assert!(focus_viewport(&small, &items[0], Viewport { scroll_x: 0., scroll_y: 0., zoom: 1. }, c, o).unwrap().zoom > 1.);
    }

    #[test]
    fn palette_ranks_tools() {
        // the haystacks as the palette builds them (the label, the English label, keywords)
        let labels = [("重置画布", "Reset the canvas"), ("矩形", "Rectangle"), ("重做", "Redo"), ("菱形", "Diamond")];
        let h: Vec<String> = labels.iter().map(|(zh, en)| haystack(zh, &[&en.to_lowercase(), "toolbar"])).collect();
        assert_eq!(filter(&palette_query("rect"), &h)[0], 1);
        assert_eq!(filter(&palette_query("矩"), &h), [1]);
        assert_eq!(filter(&palette_query("Dia mond"), &h), [3]);
    }
}
