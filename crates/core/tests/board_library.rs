//! The local library (`board::library`, `json::serialize_library_as_json`):
//! upstream Excalidraw tests @ 3a317b5 translated from
//! excalidraw/tests/library.test.tsx where they test data, not the UI:
//! - "should regenerate ids but retain bindings on library insert" (`insert_regenerates_ids_keeps_bindings`);
//! - "import library via drag&drop" (the v1 fixture parsed: `v1_fixture`);
//! - "drop library item onto canvas" (`v2_round_trip` then insert);
//! - "should fix duplicate ids between items on insert" (`same_item_twice_gets_two_ids`);
//! - "distributeLibraryItemsOnSquareGrid() should distribute items on a grid" (`square_grid`).
//!
//! The panel, the Escape order and the file picker are the app's
//! (tools/harness/board_library.py).

mod board {
    use fdl_core::board::binding::NoBindingHooks;
    use fdl_core::board::bounds::get_common_bounding_box;
    use fdl_core::board::json::serialize_library_as_json;
    use fdl_core::board::library::*;
    use fdl_core::board::new_element::*;
    use fdl_core::board::types::*;
    use fdl_core::board::utils::array_to_map;

    const FIXTURE: &str = include_str!("fixtures/fixture_library.excalidrawlib");

    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element {
        new_element(ElementType::Rectangle, ElementOpts { id: Some(id.into()), width: w, height: h, ..ElementOpts::at(x, y) })
    }

    fn item(id: &str, elements: Vec<Element>) -> LibraryItem {
        LibraryItem { id: id.into(), status: LibraryStatus::Unpublished, elements, created: 1, name: None, extra: Default::default() }
    }

    #[test]
    fn v1_fixture() {
        let items = parse_library_json(FIXTURE, LibraryStatus::Unpublished).unwrap();
        assert_eq!(items.len(), 1);
        let i = &items[0];
        assert_eq!(i.status, LibraryStatus::Unpublished);
        assert!(!i.id.is_empty() && i.created > 0 && i.name.is_none());
        assert_eq!(i.elements.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["A"]);
        assert_eq!((i.elements[0].width, i.elements[0].height, i.elements[0].stroke_color.as_str()), (50., 30., "#c92a2a"));
        // the default status asked for (`updateLibrary`'s `defaultStatus`)
        assert_eq!(parse_library_json(FIXTURE, LibraryStatus::Published).unwrap()[0].status, LibraryStatus::Published);
    }

    #[test]
    fn invalid_files() {
        assert!(matches!(parse_library_json("nope", LibraryStatus::Unpublished), Err(LibraryError::Json(_))));
        assert_eq!(parse_library_json(r#"{"type":"excalidraw","version":2,"elements":[]}"#, LibraryStatus::Unpublished), Err(LibraryError::Invalid));
        assert_eq!(parse_library_json(r#"{"type":"excalidrawlib","version":3,"libraryItems":[]}"#, LibraryStatus::Unpublished), Err(LibraryError::Invalid));
        // items left empty (only deleted elements, not an array) are dropped
        let s = r#"{"type":"excalidrawlib","version":2,"libraryItems":[{"id":"x","status":"published","created":5,"elements":[{"type":"rectangle","id":"d","isDeleted":true,"x":0,"y":0,"width":1,"height":1}]},{"elements":7},3]}"#;
        assert_eq!(parse_library_json(s, LibraryStatus::Unpublished).unwrap(), vec![]);
    }

    #[test]
    fn v2_round_trip() {
        let mut a = item("item-a", vec![rect("r1", 10., 20., 100., 50.)]);
        a.name = Some("Box".into());
        a.status = LibraryStatus::Published;
        a.extra.insert("error".into(), serde_json::json!("x"));
        let b = item("item-b", vec![rect("r2", 0., 0., 10., 10.), rect("r3", 20., 0., 10., 10.)]);
        let s = serialize_library_as_json(&[a.clone(), b.clone()], "https://quiet.md");
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!((v["type"].as_str(), v["version"].as_i64(), v["source"].as_str()), (Some("excalidrawlib"), Some(2), Some("https://quiet.md")));
        assert!(s.starts_with("{\n  \"type\": \"excalidrawlib\",\n  \"version\": 2,"));
        let back = parse_library_json(&s, LibraryStatus::Unpublished).unwrap();
        let shape = |v: &[LibraryItem]| v.iter().map(|i| (i.id.clone(), i.status, i.created, i.name.clone(), i.extra.clone(), i.elements.iter().map(|e| (e.id.clone(), e.x, e.y, e.width, e.seed)).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(shape(&back), shape(&[a, b]));
        // restored once (versions, indices), it goes round as it is
        let s2 = serialize_library_as_json(&back, "https://quiet.md");
        let again = parse_library_json(&s2, LibraryStatus::Unpublished).unwrap();
        assert_eq!(again, back);
        assert_eq!(serialize_library_as_json(&again, "https://quiet.md"), s2);
        // v2 with v1-style bare arrays
        let mixed = r#"{"type":"excalidrawlib","version":2,"libraryItems":[[{"type":"ellipse","id":"e","x":0,"y":0,"width":5,"height":5}]]}"#;
        let m = parse_library_json(mixed, LibraryStatus::Unpublished).unwrap();
        assert_eq!((m.len(), m[0].elements[0].ty()), (1, ElementType::Ellipse));
    }

    #[test]
    fn merge_keeps_unique_first() {
        let a = item("a", vec![rect("r1", 0., 0., 1., 1.)]);
        let b = item("b", vec![rect("r2", 0., 0., 1., 1.)]);
        // the same elements under another item id: not unique
        let a2 = item("a2", a.elements.clone());
        let merged = merge_library_items(std::slice::from_ref(&a), &[b.clone(), a2]);
        assert_eq!(merged.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        // another versionNonce is another item
        let mut a3 = a.clone();
        a3.id = "a3".into();
        a3.elements[0].version_nonce += 1;
        assert!(is_unique_item(&[a], &a3));
    }

    #[test]
    fn disabled_types() {
        assert_eq!(library_disabled_type(&[rect("r", 0., 0., 1., 1.)]), None);
        let img = new_image_element(ElementOpts::at(0., 0.), None, Some("f".into()), None, None);
        assert_eq!(library_disabled_type(&[rect("r", 0., 0., 1., 1.), img]), Some(ElementType::Image));
        assert_eq!(library_disabled_type(&[new_embeddable_element(ElementOpts::at(0., 0.))]), Some(ElementType::Embeddable));
        assert_eq!(library_disabled_type(&[new_iframe_element(ElementOpts::at(0., 0.))]), Some(ElementType::Iframe));
    }

    #[test]
    fn insert_regenerates_ids_keeps_bindings() {
        let s = r#"{"type":"excalidrawlib","version":2,"libraryItems":[{"id":"libraryItem_id0","status":"unpublished","created":0,"name":"test","elements":[
            {"type":"rectangle","id":"rectangle1","x":0,"y":0,"width":100,"height":100,"boundElements":[{"type":"text","id":"text1"},{"type":"arrow","id":"arrow1"}]},
            {"type":"text","id":"text1","x":10,"y":40,"width":30,"height":25,"text":"ola","originalText":"ola","fontSize":20,"fontFamily":5,"containerId":"rectangle1"},
            {"type":"arrow","id":"arrow1","x":50,"y":200,"width":0,"height":100,"points":[[0,0],[0,-100]],"endBinding":{"elementId":"rectangle1","fixedPoint":[0.5,1],"mode":"orbit"}}]}]}"#;
        let items = parse_library_json(s, LibraryStatus::Unpublished).unwrap();
        // created 0 is "now" upstream (`created || Date.now()`)
        assert!(items[0].created > 0);
        let dup = duplicate_for_insert(&items, &NoBindingHooks);
        let els = distribute_library_items_on_square_grid(&dup);
        let find = |t: ElementType| els.iter().find(|e| e.ty() == t).unwrap();
        let (r, t, a) = (find(ElementType::Rectangle), find(ElementType::Text), find(ElementType::Arrow));
        assert!(r.id != "rectangle1" && t.id != "text1" && a.id != "arrow1");
        let bound: Vec<&str> = r.bound_elements.as_ref().unwrap().iter().map(|b| b.id.as_str()).collect();
        assert!(bound.contains(&t.id.as_str()) && bound.contains(&a.id.as_str()));
        assert_eq!(t.container_id(), Some(r.id.as_str()));
        assert_eq!(a.linear().unwrap().end_binding.as_ref().unwrap().element_id, r.id);
        // the library itself is left as it was
        assert_eq!(items[0].elements[0].id, "rectangle1");
    }

    #[test]
    fn same_item_twice_gets_two_ids() {
        let i = item("item1", vec![rect("elem1", 0., 0., 10., 10.)]);
        let dup = duplicate_for_insert(&[i.clone(), i], &NoBindingHooks);
        let els = distribute_library_items_on_square_grid(&dup);
        assert_eq!(els.len(), 2);
        assert!(els[0].id != els[1].id && els.iter().all(|e| e.id != "elem1"));
        // and they don't sit on each other
        assert!(els[0].x != els[1].x || els[0].y != els[1].y);
    }

    #[test]
    fn square_grid() {
        const PADDING: f64 = 50.;
        let el1 = rect("id1", 0., 0., 100., 100.);
        let el2 = rect("id2", -100., -50., 100., 80.);
        let el3 = rect("id3", -100., -50., 40., 50.);
        let el4 = rect("id4", 0., 0., 50., 50.);
        let el5 = rect("id5", 40., 0., 70., 100.);
        let items = [item("a", vec![el1.clone()]), item("b", vec![el2.clone()]), item("c", vec![el3.clone()]), item("d", vec![el4.clone(), el5.clone()])];
        let d = distribute_library_items_on_square_grid(&items);
        assert_eq!(d.len(), 5);
        let at = |id: &str| { let e = d.iter().find(|e| e.id == id).unwrap(); (e.x, e.y) };
        let pair = [el4.clone(), el5.clone()];
        let w45 = get_common_bounding_box(pair.iter(), &array_to_map(&pair)).width;
        assert_eq!(at("id1"), (0., 0.));
        assert_eq!(at("id2"), (el1.width + PADDING + (w45 - el2.width) / 2., (el1.height - el2.height).abs() / 2.));
        assert_eq!(at("id3"), ((el1.width - el3.width).abs() / 2., el1.height.max(el2.height) + PADDING + (el3.height - el4.height.max(el5.height)).abs() / 2.));
        assert_eq!(at("id4"), (el1.width.max(el2.width) + PADDING, el1.height.max(el2.height) + PADDING));
        assert_eq!(at("id5"), (el1.width.max(el2.width) + PADDING + (el5.x - el4.x).abs(), el1.height.max(el2.height) + PADDING + (el5.y - el4.y).abs()));
    }

    #[test]
    fn search_by_name() {
        let mut a = item("a", vec![rect("r1", 0., 0., 1., 1.)]);
        a.name = Some("Café table".into());
        let mut b = item("b", vec![rect("r2", 0., 0., 1., 1.)]);
        b.name = Some("  ".into());
        let c = item("c", vec![rect("r3", 0., 0., 1., 1.)]);
        let items = [a, b, c];
        assert_eq!(filter_library_items(&items, "cafe").iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert_eq!(filter_library_items(&items, "  TABLE ").len(), 1);
        assert!(filter_library_items(&items, "").is_empty());
        assert!(filter_library_items(&items, "chair").is_empty());
    }

    #[test]
    fn shift_click_ranges() {
        let ordered = ["a", "b", "c", "d", "e"];
        let (s, last) = toggle_item_selection(&ordered, &[], None, "b", false);
        assert_eq!((s.clone(), last.clone()), (vec!["b".to_string()], Some("b".to_string())));
        // shift from b to d: b c d
        let (s, last) = toggle_item_selection(&ordered, &s, last.as_deref(), "d", true);
        assert_eq!(s, ["b", "c", "d"]);
        // bottom-up: from d to a keeps what was selected and adds the range
        let (s, _) = toggle_item_selection(&ordered, &s, last.as_deref(), "a", true);
        assert_eq!(s, ["a", "b", "c", "d"]);
        // toggling off clears the last one
        let (s, last) = toggle_item_selection(&ordered, &s, Some("a"), "c", true);
        assert_eq!((s.len(), last), (3, None));
    }
}
