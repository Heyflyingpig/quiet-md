//! The wysiwyg text editor, after Excalidraw `wysiwyg/textWysiwyg.tsx` and
//! `App.text.ts`'s `handleTextWysiwyg` @ 3a317b5: our `TextField` (IME,
//! selection, caret) laid over the text where core's `TextEditSession`
//! places it, at the zoomed font size; every change re-lays the element
//! out (containers grow, labels re-center) and arrows bound to it follow.
//! Tab / ⇧Tab (and ⌘] / ⌘[) indent / outdent the selected lines; ⌘= / ⌘- /
//! ⌘0 zoom about the caret and ⌘⇧> / ⌘⇧< change the font size (the
//! `onkeydown` keys, bound in `keys`). Escape, ⌘Enter or a click elsewhere
//! submits; empty text is deleted. An alt-press on the field (selection or
//! lasso tool) submits and hands the press to the canvas, which alt-drags a
//! duplicate of the text (`onPointerDown`, `handOverTextEditorPress`).
//! GPUI can't rotate the field: a rotated text is edited upright.

use super::BoardView;
use super::app_state::ToolType;
use super::binding::{UpdateBoundOpts, fix_bindings_after_deletion, update_bound_elements};
use super::history::CaptureUpdateAction;
use super::render::GpuiMeasure;
use super::text_edit::{EditView, EditorLayout, TextEditSession, caret_index_at, editor_lines, get_max_text_width, indent, outdent};
use super::types::TextAlign;
use super::Hooks;
use crate::editor::text::Breaks;
use crate::input::{TextField, TextFieldEvent};
use gpui::*;
use std::rc::Rc;

pub struct TextEditing {
    pub session: TextEditSession,
    pub field: Entity<TextField>,
    _sub: Subscription,
    pub layout: Option<EditorLayout>,
    /// The view or the element moved: lay the editor out again.
    pub restyle: bool,
}

fn edit_view(me: &BoardView) -> EditView { EditView { viewport: me.viewport(), canvas: me.canvas() } }

fn max_width(me: &BoardView) -> f64 {
    let pad = super::consts::TEXT_VIEWPORT_PADDING;
    get_max_text_width(me.canvas().width, pad, pad, me.app.zoom)
}

/// The field's look from the layout: lines laid out as the board draws
/// them, so editing starts and ends with the text where it is.
fn style_field(f: &mut TextField, l: &EditorLayout, m: &Rc<GpuiMeasure>) {
    let z = l.placement.zoom as f32;
    f.size = l.font.size as f32 * z;
    f.line_height = (l.font.size * l.line_height) as f32 * z;
    f.color = super::render::color(super::color::color_or_black(&l.color), l.opacity);
    f.align = match l.text_align { TextAlign::Center => crate::model::Align::Center, TextAlign::Right => crate::model::Align::Right, TextAlign::Left => crate::model::Align::Left };
    f.wrap = l.wraps;
    // baselines and rows where the board draws them (`display::text_run`)
    let (a, d) = super::text_measure::line_box_metrics(l.font.family, l.font.size);
    f.metrics = Some((a as f32 * z, d as f32 * z));
    let (m, b) = (m.clone(), l.text);
    f.breaks = l.wraps.then(|| Rc::new(move |line: &str| editor_lines(&*m, &b, line, true).into_iter().map(|r| r.start..r.end).collect()) as Breaks);
    let family = l.font.family;
    f.font_runs = Some(std::rc::Rc::new(move |s: &str| super::fonts::runs(s, family)));
}

/// `handleTextWysiwyg`: starts editing the text `id`, the caret where
/// `caret_at` lands, or `select` selected (`initialSelection`), else all of it.
pub fn begin(me: &mut BoardView, id: &str, existing: bool, caret_at: Option<[f64; 2]>, select: Option<std::ops::Range<usize>>, window: &mut Window, cx: &mut Context<BoardView>) {
    let m = me.m.clone();
    let mut session = TextEditSession::new(&me.scene, id, existing);
    let original = me.scene.get_element(id).and_then(|e| e.text()).map(|t| t.original_text.clone()).unwrap_or_default();
    let mw = max_width(me);
    session.update_element(&mut me.scene, &*m, &original, false, mw);
    let view = edit_view(me);
    let layout = session.update_style(&mut me.scene, &view).layout;
    me.app.editing_text_element = Some(id.to_string());
    // editing deselects (the container shows through the editor)
    me.clear_selection();
    me.set_linear(None);
    // a caret where the click landed, else everything selected (`autoSelect`)
    let caret = match (&layout, caret_at, select) {
        (_, _, Some(r)) => crate::input::clamp_range(&original, r),
        (Some(l), Some(p), None) => { let i = caret_index_at(&*m, &l.text, &original, p, l.wraps); i..i }
        _ => 0..original.len(),
    };
    let field = cx.new(|cx| {
        let mut f = TextField::new("", cx);
        f.multiline = true;
        f.tab_events = true;
        if let Some(l) = &layout { style_field(&mut f, l, &m); }
        f.set_text(&original, cx);
        f.select_range(caret, cx);
        f
    });
    let sub = cx.subscribe_in(&field, window, |me, field, ev: &TextFieldEvent, window, cx| match ev {
        TextFieldEvent::Changed => {
            let value = field.read(cx).text.clone();
            changed(me, &value, cx);
        }
        TextFieldEvent::Cancel => submit(me, true, window, cx),
        // Tab / ⇧Tab: indent / outdent the selected lines
        TextFieldEvent::Tab | TextFieldEvent::ShiftTab => indent_lines(me, *ev == TextFieldEvent::ShiftTab, cx),
        _ => {}
    });
    // after the press that started the edit is done with focus
    let fh = field.read(cx).focus_handle(cx);
    window.focus(&fh, cx);
    window.defer(cx, move |window, cx| window.focus(&fh, cx));
    me.text = Some(TextEditing { session, field, _sub: sub, layout, restyle: false });
    me.commit(None, cx);
}

/// `indent` / `outdent` on the selected lines (Tab, ⌘]; ⇧Tab, ⌘[).
pub fn indent_lines(me: &mut BoardView, out: bool, cx: &mut Context<BoardView>) {
    let Some(field) = me.text.as_ref().map(|t| t.field.clone()) else { return };
    let (v, r) = { let f = field.read(cx); (f.text.clone(), f.selection()) };
    let (next, a, b) = if out { outdent(&v, r.start, r.end) } else { indent(&v, r.start, r.end) };
    if next == v { return; }
    field.update(cx, |f, cx| { f.set_text(&next, cx); f.select_range(a..b, cx); });
    changed(me, &next, cx);
}

/// `getCaretZoomAnchor`: the caret's middle (window px), kept within the canvas.
pub fn caret_anchor(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<[f64; 2]> {
    use gpui::EntityInputHandler;
    let field = me.text.as_ref()?.field.clone();
    let b = field.update(cx, |f, cx| {
        let c = f.caret();
        let c16 = crate::input::to16(&f.text, c);
        f.bounds_for_range(c16..c16, Bounds::default(), window, cx)
    })?;
    let c = me.canvas();
    let mid = b.center();
    Some([(f32::from(mid.x) as f64).clamp(c.offset_left, c.offset_left + c.width), (f32::from(mid.y) as f64).clamp(c.offset_top, c.offset_top + c.height)])
}

/// `onChange`.
fn changed(me: &mut BoardView, value: &str, cx: &mut Context<BoardView>) {
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let mw = max_width(me);
    let view = edit_view(me);
    let Some(t) = &mut me.text else { return };
    let res = t.session.on_change(&mut me.scene, &*m, value, mw, &view);
    let id = t.session.element_id.clone();
    if let Some(l) = &res.style.layout { t.field.update(cx, |f, _| style_field(f, l, &m)); }
    t.layout = res.style.layout.clone();
    if res.value != value {
        let v = res.value.clone();
        t.field.update(cx, |f, cx| { let c = f.caret().min(v.len()); f.set_text(&v, cx); f.select_range(c..c, cx); });
    }
    update_bound_elements(&id, &mut me.scene, &UpdateBoundOpts::default(), &hooks);
    for c in res.style.resized_containers.iter().chain(res.sticky_container.iter()) {
        update_bound_elements(c, &mut me.scene, &UpdateBoundOpts::default(), &hooks);
    }
    me.commit(None, cx);
}

/// `handleSubmit`: Escape / ⌘Enter (`via_keyboard`) or a click elsewhere.
pub fn submit(me: &mut BoardView, via_keyboard: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(mut t) = me.text.take() else { return };
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let value = t.field.read(cx).text.clone();
    let mw = max_width(me);
    let id = t.session.element_id.clone();
    let out = t.session.submit(&mut me.scene, &*m, &value, via_keyboard, mw);
    me.app.editing_text_element = None;
    let mut capture = false;
    if let Some(o) = out {
        if o.is_deleted {
            if let Some(e) = me.scene.get_element(&id).cloned() { fix_bindings_after_deletion(&mut me.scene, &[e]); }
        } else {
            update_bound_elements(&id, &mut me.scene, &UpdateBoundOpts::default(), &hooks);
        }
        if let Some(c) = &o.sticky_container { update_bound_elements(c, &mut me.scene, &UpdateBoundOpts::default(), &hooks); }
        if let Some(c) = t.session.container_id.clone() { update_bound_elements(&c, &mut me.scene, &UpdateBoundOpts::default(), &hooks); }
        if let Some(s) = o.select_id.filter(|s| !me.app.active_tool.locked && me.scene.get_non_deleted_element(s).is_some()) {
            super::tools::selection::select_only(me, &[s], false);
        }
        capture = o.capture;
    }
    if !me.app.active_tool.locked && me.app.active_tool.ty == ToolType::Text {
        me.app.active_tool = super::actions::update_active_tool(&me.app, ToolType::Selection);
    }
    me.focus(window, cx);
    me.commit(Some(if capture { CaptureUpdateAction::Immediately } else { CaptureUpdateAction::Eventually }), cx);
}

/// Before a render: the editor follows zoom, scroll and style changes
/// (`updateWysiwygStyle`).
pub fn restyle(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let view = edit_view(me);
    let m = me.m.clone();
    let Some(t) = &mut me.text else { return };
    if t.restyle {
        t.restyle = false;
        let up = t.session.update_style(&mut me.scene, &view);
        if let Some(l) = &up.layout { t.field.update(cx, |f, _| style_field(f, l, &m)); }
        t.layout = up.layout;
    }
    // what layout's rounding leaves out of the field's place, drawn in
    let Some(shift) = t.layout.as_ref().map(|l| place(l, window.scale_factor()).2) else { return };
    if t.field.read(cx).shift != shift { t.field.update(cx, |f, cx| { f.shift = shift; cx.notify(); }); }
}

/// The field's box: its top-left at whole device pixels, its width, and
/// what is left to its place (`TextSpec::shift`). Its rows' alignment point
/// is the text's (`anchor`).
fn place(l: &EditorLayout, scale: f32) -> (Point<Pixels>, Pixels, Point<Pixels>) {
    let p = &l.placement;
    let z = p.zoom as f32;
    // room for the caret past the last glyph: an unwrapped field keeps the
    // caret 8pt inside its box (`hscroll`) and would scroll the text left
    let w = (((p.width as f32 * z).max(1.) + 10.) * scale).ceil() / scale;
    let ratio = match l.text_align { TextAlign::Left => 0., TextAlign::Center => 0.5, TextAlign::Right => 1. };
    let at = point(p.anchor[0] as f32 - w * ratio, p.anchor[1] as f32);
    let snapped = point((at.x * scale).floor() / scale, (at.y * scale).floor() / scale);
    (point(px(snapped.x), px(snapped.y)), px(w), point(px(at.x - snapped.x), px(at.y - snapped.y)))
}

/// An alt-press on the field (`onPointerDown`): the edit ends as by the
/// keyboard (the text stays selected) and the press goes to the canvas as a
/// press on the text, or its container, for an alt-drag to duplicate.
fn hand_over(me: &mut BoardView, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<BoardView>) {
    let cmd = if cfg!(target_os = "macos") { ev.modifiers.platform } else { ev.modifiers.control };
    if !ev.modifiers.alt || cmd || !matches!(me.app.active_tool.ty, ToolType::Selection | ToolType::Lasso) { return; }
    let Some(id) = me.text.as_ref().map(|t| t.session.element_id.clone()) else { return };
    cx.stop_propagation();
    submit(me, true, window, cx);
    me.pointer = ev.position;
    let p = me.scene_point(ev.position);
    super::tools::selection::down_handed_over(me, p, super::canvas::Mods::of(&ev.modifiers), &id, cx);
}

thread_local! {
    /// The modifiers of the last key pressed (a keystroke interceptor, which runs before the
    /// bindings: `Window::modifiers` only follows modifier and mouse events).
    static LAST_KEY_MODS: std::cell::Cell<Modifiers> = std::cell::Cell::default();
}

/// Starts recording `LAST_KEY_MODS` (once).
pub fn watch_keys(cx: &mut App) {
    cx.intercept_keystrokes(|ev, _, _| LAST_KEY_MODS.with(|m| m.set(ev.keystroke.modifiers))).detach();
}

/// The key that brought an action is upstream's `CtrlOrCmd` + a key, without ⌥.
fn ctrl_or_cmd(_: &Window) -> bool {
    let m = LAST_KEY_MODS.with(|m| m.get());
    (if cfg!(target_os = "macos") { m.platform } else { m.control }) && !m.alt
}

/// The field, placed over the text (relative to the board view, which the
/// canvas fills).
pub fn element(me: &BoardView, window: &Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let t = me.text.as_ref()?;
    let l = t.layout.as_ref()?;
    let (at, w, _) = place(l, window.scale_factor());
    Some(div().key_context("BoardText").absolute().left(at.x).top(at.y).w(w).min_h(px(l.height as f32 * l.placement.zoom as f32))
        .capture_any_mouse_down(cx.listener(|me, ev: &MouseDownEvent, window, cx| if ev.button == MouseButton::Left { hand_over(me, ev, window, cx) }))
        // ⌘] / ⌘[ and ⌘= / ⌘- / ⌘0 are also the window's (back / forward, the note's text size),
        // bound without a context, which outranks `BoardText`'s: taken here, on their way down, but
        // only as upstream's CtrlOrCmd keys (back / forward are also alt-← / alt-→ off the Mac, and
        // the keys can be changed in the settings): anything else goes on to the window
        .capture_action(cx.listener(|me, _: &crate::nav_history::GoForward, w, cx| if ctrl_or_cmd(w) { cx.stop_propagation(); indent_lines(me, false, cx) }))
        .capture_action(cx.listener(|me, _: &crate::nav_history::GoBack, w, cx| if ctrl_or_cmd(w) { cx.stop_propagation(); indent_lines(me, true, cx) }))
        .capture_action(cx.listener(|me, _: &crate::zoom::ZoomInText, w, cx| if ctrl_or_cmd(w) { cx.stop_propagation(); super::keys::text_zoom(me, super::viewport::zoom_in, w, cx) }))
        .capture_action(cx.listener(|me, _: &crate::zoom::ZoomOutText, w, cx| if ctrl_or_cmd(w) { cx.stop_propagation(); super::keys::text_zoom(me, super::viewport::zoom_out, w, cx) }))
        .capture_action(cx.listener(|me, _: &crate::zoom::ResetTextZoom, w, cx| if ctrl_or_cmd(w) { cx.stop_propagation(); super::keys::text_zoom(me, super::viewport::reset_zoom, w, cx) }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(div().flex().w_full().child(t.field.clone()))
        .into_any_element())
}
