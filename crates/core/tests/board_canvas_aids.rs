//! The board's canvas aids in core (the P2 block of
//! docs/design/board-parity.md): the grid's lines (`strokeGrid`), the scroll
//! bars (`getScrollBars`), a new shape's start snapped to what the hover
//! found (`getSnapLinesAtPointer` + `originSnapOffset`) and the unlock
//! popup. Upstream has no unit tests for these but
//! elementLocking.test.tsx's "clicking on a locked element should not select
//! the unlocked element beneath it" (the popup's id, translated below): own
//! tests otherwise, the expected numbers worked out from upstream's code.

mod board {
    use fdl_core::board::actions::*;
    use fdl_core::board::app_state::{AppState, ToolType};
    use fdl_core::board::drag::{DragNewOpts, drag_new_element};
    use fdl_core::board::grid::*;
    use fdl_core::board::mutate::fix_timestamp;
    use fdl_core::board::new_element::*;
    use fdl_core::board::random::reseed;
    use fdl_core::board::scene::Scene;
    use fdl_core::board::scrollbars::*;
    use fdl_core::board::snapping::*;
    use fdl_core::board::text_measure::{Font, Measure};
    use fdl_core::board::types::*;
    use fdl_core::board::viewport::Viewport;

    fn setup() { reseed(7); fix_timestamp(Some(1)); }
    fn rect(id: &str, x: f64, y: f64, w: f64, h: f64) -> Element { new_element(ElementType::Rectangle, ElementOpts { id: Some(id.into()), x, y, width: w, height: h, ..Default::default() }) }
    struct M;
    impl Measure for M { fn line_width(&self, t: &str, f: Font) -> f64 { t.chars().count() as f64 * f.size * 0.5 } }

    // ---------------------------------------------------------------------------
    // the grid
    // ---------------------------------------------------------------------------

    #[test]
    fn grid_lines_at_100_percent() {
        // 20 / 5, no scroll, a 200 × 100 canvas, retina
        let ls = grid_lines(20., 5., 0., 0., 1., 200., 100., 2.);
        let v: Vec<&GridLine> = ls.iter().filter(|l| l.vertical).collect();
        let h: Vec<&GridLine> = ls.iter().filter(|l| !l.vertical).collect();
        // from one cell before the edge to two past it
        assert_eq!(v.len(), 12);
        assert_eq!(h.len(), 7);
        assert_eq!(v[0].pos, -20.);
        // every fifth line from the scene origin is bold, solid, 1 px
        let bold: Vec<f64> = v.iter().filter(|l| l.bold).map(|l| l.pos).collect();
        assert_eq!(bold, vec![0., 100., 200.]);
        assert!(v.iter().all(|l| l.width == 1. && l.bold == l.dash.is_none()));
        // the others dashed 3 on, 3 off (lineWidth × 3, then 1/zoom + lineWidth + 1/zoom)
        assert_eq!(v[0].dash, Some([3., 3.]));
        // a line spans the canvas and a cell more each way
        assert_eq!((v[0].start, v[0].end), (-40., 120.));
    }

    #[test]
    fn grid_lines_follow_the_scroll_and_zoom() {
        // scrolled 7 right, 2x: lines 40 apart starting at (7 % 20 - 20) × 2
        let ls = grid_lines(20., 5., 7., 0., 2., 400., 400., 2.);
        let v: Vec<&GridLine> = ls.iter().filter(|l| l.vertical).collect();
        assert_eq!(v[0].pos, -26.);
        assert_eq!(v[1].pos - v[0].pos, 40.);
        // bold where the scene x is a multiple of 100: screen 7 × 2 + 200 k
        assert!(v.iter().filter(|l| l.bold).all(|l| (l.pos - 14.).rem_euclid(200.) == 0.));
        // still one device pixel wide... at 2x a line is 1 screen px (2 device px) at most
        assert!(v.iter().all(|l| l.width == 1.));
        // the dash stays 3 screen px: 0.5 × 3 scene units at 2x
        assert_eq!(v.iter().find(|l| !l.bold).unwrap().dash, Some([3., 3.]));
    }

    #[test]
    fn grid_lines_zoomed_out() {
        // 0.4: cells 8 px apart, under 10: only the bold lines
        let ls = grid_lines(20., 5., 0., 0., 0.4, 400., 400., 2.);
        assert!(!ls.is_empty() && ls.iter().all(|l| l.bold));
        // bold: min(scale, 4 × zoom × scale) = 2 device px = 1 screen px
        assert!(ls.iter().all(|l| l.width == 1.));
        // 0.1: bold lines 0.8 device px, unsnapped
        let ls = grid_lines(20., 5., 3.3, 0., 0.1, 400., 400., 2.);
        assert!(ls.iter().all(|l| (l.width - 0.4).abs() < 1e-9));
        // 0.5 at 1x: regular lines half a device pixel, where they are
        let ls = grid_lines(20., 5., 0.3, 0., 0.5, 400., 400., 1.);
        let r = ls.iter().find(|l| l.vertical && !l.bold).unwrap();
        assert!((r.width - 0.5).abs() < 1e-9);
        assert!((r.pos - (0.3 - 20. + 20.) * 0.5).abs() < 1e-9 || (r.pos - (0.3 - 20.) * 0.5).abs() < 1e-9);
        // a step of 1 has no bold lines
        assert!(grid_lines(20., 1., 0., 0., 1., 100., 100., 2.).iter().all(|l| !l.bold));
    }

    #[test]
    fn grid_lines_snap_to_device_pixels() {
        // an odd device width (1x, 1 px) sits on the half pixel
        let ls = grid_lines(20., 5., 0.3, 0.3, 1., 100., 100., 1.);
        assert!(ls.iter().all(|l| (l.pos - l.pos.floor() - 0.5).abs() < 1e-9));
        // an even one (2x, 2 device px) on the whole device pixel
        let ls = grid_lines(20., 5., 0.3, 0.3, 1., 100., 100., 2.);
        assert!(ls.iter().all(|l| (l.pos * 2. - (l.pos * 2.).round()).abs() < 1e-9));
    }

    #[test]
    fn dash_coverage_per_pixel() {
        // 3 on, 3 off
        let c: Vec<f64> = (0..7).map(|i| dash_coverage(i, 3., 3.)).collect();
        assert_eq!(c, vec![1., 1., 1., 0., 0., 0., 1.]);
        // 1.5 on, 2.5 off: the second pixel half covered
        assert_eq!(dash_coverage(1, 1.5, 2.5), 0.5);
        assert_eq!(dash_coverage(4, 1.5, 2.5), 1.);
    }

    // ---------------------------------------------------------------------------
    // scroll bars
    // ---------------------------------------------------------------------------

    #[test]
    fn scroll_bars_place_and_drag() {
        let v = Viewport { scroll_x: 0., scroll_y: 0., zoom: 1. };
        assert_eq!(get_scroll_bars(None, 1000., 500., v), ScrollBars::default());
        // the content within the view: no bars
        assert_eq!(get_scroll_bars(Some([100., 100., 200., 200.]), 1000., 500., v), ScrollBars::default());
        // content right of the view, as wide again: a half-width bar at the left
        let b = get_scroll_bars(Some([1000., 0., 2000., 500.]), 1000., 500., v);
        let h = b.horizontal.unwrap();
        assert_eq!((h.x, h.y, h.width, h.height), (10., 490., 1000. * 0.5 - 20., 6.));
        assert!(b.vertical.is_none());
        // the multiplier: the whole extent (2000) over the bar's track (500)
        assert_eq!(h.delta_multiplier, 4.);
        assert_eq!(is_over_scroll_bars(&b, 100., 492.), (true, false));
        assert_eq!(is_over_scroll_bars(&b, 600., 492.), (false, false));
        // dragging it 10 right scrolls the scene 40 left
        assert_eq!(drag_scroll_bar(v, &b, true, 10.).scroll_x, -40.);
        // scrolled to the content: the bar sits at the right
        let v2 = Viewport { scroll_x: -1000., ..v };
        let h = get_scroll_bars(Some([0., 0., 2000., 500.]), 1000., 500., v2).horizontal.unwrap();
        assert_eq!(h.x, 10. + 500.);
        // a vertical bar at the right edge, zoomed
        let b = get_scroll_bars(Some([0., -1000., 100., 0.]), 1000., 500., Viewport { zoom: 2., ..v });
        let vb = b.vertical.unwrap();
        // the view (250 scene units tall) at the bottom of 1250
        assert_eq!((vb.x, vb.y, vb.width, vb.height), (990., 410., 6., 80.));
    }

    // ---------------------------------------------------------------------------
    // a new shape's start snaps (`getSnapLinesAtPointer`, `originSnapOffset`)
    // ---------------------------------------------------------------------------

    #[test]
    fn new_shape_starts_at_the_snapped_point() {
        setup();
        let app = AppState { objects_snap_mode_enabled: true, active_tool: fdl_core::board::app_state::ActiveTool { ty: ToolType::Rectangle, locked: false, from_selection: false, last_active_tool: None }, ..Default::default() };
        let a = rect("a", 0., 0., 100., 50.);
        let mut scene = Scene::new(vec![a.clone()]);
        let els: Vec<Element> = scene.non_deleted_elements().cloned().collect();
        let ctx = SnapCtx { app: &app, width: 1000., height: 1000., dragging_selection: false };
        // hovering 3 right of and 2 below a's corner: the corner, both ways
        // (each line from the corners on it: x 100 and y 50 have two)
        let (offset, lines) = get_snap_lines_at_pointer(&els, &ctx, [103., 52.], None, &scene);
        assert_eq!(offset, [-3., -2.]);
        assert_eq!(lines.len(), 4);
        // ⌘ held turns snapping off (the mode is on)
        assert_eq!(get_snap_lines_at_pointer(&els, &ctx, [103., 52.], Some(SnapModifiers { ctrl_or_cmd: true }), &scene), ([0., 0.], vec![]));
        // pressed there and dragged to (200, 150): the rectangle starts at the corner
        let b = new_element(ElementType::Rectangle, ElementOpts { id: Some("b".into()), x: 103., y: 52., ..Default::default() });
        scene.insert_element(b.clone());
        let origin = [103., 52.];
        let cache = SnapCache::default();
        let snap = snap_new_element(&b, &ctx, None, [origin[0] + offset[0], origin[1] + offset[1]], [200. - origin[0], 150. - origin[1]], &scene, &cache);
        let mut o = DragNewOpts::new(ToolType::Rectangle, origin, [200. + snap.snap_offset[0], 150. + snap.snap_offset[1]], 1.);
        o.origin_offset = Some(offset);
        drag_new_element(&mut scene, "b", &o, &M);
        let b = scene.get_element("b").unwrap();
        assert_eq!((b.x, b.y, b.width, b.height), (100., 50., 97., 98.));
        // far from everything: no offset
        assert_eq!(get_snap_lines_at_pointer(&els, &ctx, [500., 500.], None, &scene).0, [0., 0.]);
    }

    // ---------------------------------------------------------------------------
    // the unlock popup
    // ---------------------------------------------------------------------------

    /// elementLocking.test.tsx "clicking on a locked element should not
    /// select the unlocked element beneath it" (the id part; the click
    /// itself is the app's) and the popup's unlock.
    #[test]
    fn unlock_popup_unlocks_what_was_clicked() {
        setup();
        let r = rect("r", 0., 0., 100., 100.);
        let mut l = rect("l", 0., 0., 100., 100.);
        l.locked = true;
        assert_eq!(active_locked_id_of(&l), "l");
        let els = vec![r, l];
        let a = AppState { active_locked_id: Some("l".into()), ..Default::default() };
        assert_eq!(unlock_popup_elements(&els, "l").len(), 1);
        let res = action_unlock_popup(&els, &a, "l");
        let next = res.elements.unwrap();
        let app = res.app_state.unwrap();
        assert!(!next.iter().find(|e| e.id == "l").unwrap().locked);
        assert_eq!(app.selected_element_ids, ["l".to_string()].into());
        assert_eq!(app.active_locked_id, None);
    }

    #[test]
    fn unlock_popup_unlocks_a_locked_group() {
        setup();
        let els = vec![rect("a", 0., 0., 10., 10.), rect("b", 20., 0., 10., 10.), rect("c", 50., 0., 10., 10.)];
        // a and b locked together: a temporary group, the popup's id
        let a = AppState { selected_element_ids: ["a".to_string(), "b".to_string()].into(), ..Default::default() };
        let res = action_toggle_element_lock(&els, &a);
        let (els, app) = (res.elements.unwrap(), res.app_state.unwrap());
        let g = app.active_locked_id.clone().unwrap();
        assert!(app.locked_multi_selections.contains(&g));
        assert_eq!(active_locked_id_of(els.iter().find(|e| e.id == "a").unwrap()), g);
        assert_eq!(unlock_popup_elements(&els, &g).len(), 2);
        let res = action_unlock_popup(&els, &app, &g);
        let (els, app) = (res.elements.unwrap(), res.app_state.unwrap());
        assert!(els.iter().all(|e| !e.locked && e.group_ids.is_empty()));
        assert_eq!(app.selected_element_ids, ["a".to_string(), "b".to_string()].into());
        assert!(app.locked_multi_selections.is_empty());
        // an id that's gone: nothing
        assert!(action_unlock_popup(&els, &app, "nope").elements.is_none());
    }
}
