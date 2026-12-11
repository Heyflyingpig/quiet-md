//! `board-state <label>`: one log line of the open 画板's state for
//! tools/harness/board_keys.py, board_canvas.py and board_text_tool.py (the
//! tool, the viewport, the selection, the line editor, the right-click menu;
//! the texts, the text tool's hover, the cursor, the text being edited; the
//! last element's box, 显示提示, the cursor hint, the unlock popup's id,
//! whether the view is off the content and the scroll bars; for
//! board_wrap.py each selected element's corners; the element links:
//! board_links.py; the laser, the eye dropper, each element's background and
//! the undo steps: board_tools_new.py; find on canvas and the command palette:
//! board_search.py), read back by the script.
use super::*;
use crate::app::Workspace;

pub(super) fn step(label: &str, ws: &mut Workspace, cx: &mut Context<Workspace>) {
    let Some(v) = ws.editor.as_ref().and_then(|e| e.read(cx).board_view()) else { eprintln!("devtools: board-state {label}: no board open"); std::process::exit(3) };
    let me = v.read(cx);
    let a = &me.app;
    let vp = me.viewport();
    let sel: Vec<String> = me.scene.non_deleted_elements().filter(|e| a.selected_element_ids.contains(&e.id)).map(|e| {
        let l = e.linear();
        // the corners last (board_wrap.py tells the arrow types apart by them)
        let corners = if e.is_elbow_arrow() { "elbow" } else if e.roundness.is_some() { "round" } else { "sharp" };
        format!("{:?}/{}/{:?}/{}/{corners}", e.ty(), l.map_or(0, |l| l.points.len()), l.and_then(|l| l.end_arrowhead), e.is_line_polygon())
    }).collect();
    let pts = me.linear.as_ref().filter(|l| l.is_editing).map(|l| format!("{:?}", l.selected_points_indices.clone().unwrap_or_default())).unwrap_or("-".into());
    // the canvas aids (board-parity P2): the last element's box, hints, the unlock popup, scroll bars
    let last = me.scene.non_deleted_elements().last().map_or("-".into(), |e| format!("{:.1},{:.1},{:.1},{:.1}", e.x, e.y, e.width, e.height));
    let bars = me.scroll_bars();
    let aids = format!("last={last} hints={} cursor_hint={} locked_id={} outside={} hbar={} vbar={} grid={}",
        a.show_hints, me.cursor_hint.map_or("-".into(), |h| format!("{:?}", h.what).replace(' ', "")), a.active_locked_id.as_deref().unwrap_or("-"), me.scrolled_outside,
        bars.horizontal.is_some(), bars.vertical.is_some(), a.grid_mode_enabled);
    // the modes and preferences (board-parity P9)
    let aids = format!("{aids} zen={} view={} stats={} panels={} box={} input={} snap={} step={} pop={:?}", a.zen_mode_enabled, a.view_mode_enabled, a.stats.open, a.stats.panels,
        a.box_selection_mode.as_str(), a.input_device.as_str(), a.objects_snap_mode_enabled, a.grid_step, crate::board::chrome::pop_of_board(&v, cx));
    // the texts (board_text_tool.py): what holds each (a container's type, an arrow end
    // bound to it, or free), whether it grows, its text (spaces as _), its width
    let word = |t: &str| t.replace([' ', '\n'], "_").replace([']', '['], "");
    let texts: Vec<String> = me.scene.non_deleted_elements().filter(|e| e.is_text()).map(|e| {
        let t = e.text().unwrap();
        let holder = match e.container_id().and_then(|c| me.scene.get_element(c)) { Some(c) => format!("{:?}", c.ty()), None if crate::board::arrow_text::is_endpoint_bound_text(e, &me.scene) => "endpoint".into(), None => "free".into() };
        format!("{holder}/{}/{}/{:.0}", t.auto_resize, word(&t.original_text), e.width)
    }).collect();
    use crate::board::text_tool::TextToolHover as H;
    let hover = match &me.text_tool_hover { None => "none".to_string(), Some(H::Text(_)) => "text".into(), Some(H::Container(c)) => format!("container:{:?}", me.scene.get_element(c).map(|e| e.ty())),
        Some(H::Arrow(_, a)) => format!("arrow:{a:?}") };
    let edit = me.text.as_ref().map(|t| word(&t.field.read(cx).text)).unwrap_or("-".into());
    let sizes: Vec<String> = me.scene.non_deleted_elements().filter(|e| !e.is_text()).map(|e| format!("{:?}/{:.0}x{:.0}", e.ty(), e.width, e.height)).collect();
    eprintln!("devtools: board-state {label} tool={:?} locked={} arrow={:?} zoom={:.3} scroll={:.1},{:.1} elements={} selected=[{}] editing={} menu={} variability={:?} texts=[{}] hover={hover} cursor={:?} edit={edit} shapes=[{}] font={} {aids} {} {} {} {}",
        a.active_tool.ty, a.active_tool.locked, a.current_item_arrow_type, vp.zoom, vp.scroll_x, vp.scroll_y,
        me.scene.non_deleted_elements().count(), sel.join(" "), pts, me.menu.is_some(), a.current_item_stroke_variability, texts.join(" "), me.hover_cursor, sizes.join(" "),
        me.scene.non_deleted_elements().filter_map(|e| e.text()).map(|t| format!("{:.0}", t.font_size)).collect::<Vec<_>>().join(","), crate::board::links::state(me, cx),
        crate::board::find::state(me, cx), crate::board::chrome::palette::state(me, cx), crate::board::library::state(me, cx));
    // the new tools (board-parity P8a)
    let bgs: Vec<String> = me.scene.non_deleted_elements().map(|e| format!("{:?}/{}/{:?}/{}", e.ty(), e.background_color, e.fill_style, e.stroke_color)).collect();
    let dropper = me.eye_dropper.as_ref().map_or("-".into(), |d| format!("{:?}/{}", d.stroke, crate::board::eye_dropper::to_apply(d.shown)));
    eprintln!("devtools: board-state {label}+p8 laser={} laser_frames={} trails={} dropper={dropper} cur_bg={} cur_stroke={} undo={} bgs=[{}]",
        me.laser.is_active(), crate::board::tools::laser::FRAMES_ASKED.load(std::sync::atomic::Ordering::Relaxed), me.laser_paths.len(), a.current_item_background_color, a.current_item_stroke_color, me.history.undo_stack.len(), bgs.join(" "));
    // paste as chart, Mermaid (board-parity P12): each arrow's bound ends' types, each element's groups
    let ty_of = |id: Option<&str>| id.and_then(|i| me.scene.get_element(i)).map_or("-".to_string(), |e| format!("{:?}", e.ty()));
    let bound: Vec<String> = me.scene.non_deleted_elements().filter(|e| e.is_arrow()).map(|e| {
        let l = e.linear().unwrap();
        format!("{}>{}", ty_of(l.start_binding.as_ref().map(|b| b.element_id.as_str())), ty_of(l.end_binding.as_ref().map(|b| b.element_id.as_str())))
    }).collect();
    let groups: std::collections::BTreeSet<&str> = me.scene.non_deleted_elements().flat_map(|e| e.group_ids.iter().map(String::as_str)).collect();
    // how many elements are in a frame (a chart pasted across a frame's edge stays out)
    let framed = me.scene.non_deleted_elements().filter(|e| e.frame_id.is_some()).count();
    eprintln!("devtools: board-state {label}+p12 {} {} bound=[{}] groups={} framed={framed}", crate::board::chrome::charts::state(me), crate::board::chrome::mermaid::state(me), bound.join(" "), groups.len());
    // interop, export and files (board-parity P4 / P5): the canvas state a save writes, the dialogs, the history
    let a = &me.app;
    let images: Vec<String> = me.files.values().map(|f| format!("{}:{}", f.mime_type, if f.data_url.is_some() { "inline" } else if f.path.is_some() { "asset" } else { "none" })).collect();
    eprintln!("devtools: board-state {label}+p45 bg={} grid={} locked_groups={} {} redo={} files=[{}]", a.view_background_color, a.grid_mode_enabled, a.locked_multi_selections.len(), crate::board::chrome::export::state(me, cx), me.history.redo_stack.len(), images.join(" "));
}
