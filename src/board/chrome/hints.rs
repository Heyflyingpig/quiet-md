//! The hint line under the tool bar and the hint by the cursor, after
//! Excalidraw `HintViewer.tsx` / `HintViewer.scss` and `CursorHint.tsx` /
//! `CursorHint.scss` @ 3a317b5. Both show only with `appState.showHints`,
//! which is off unless 显示提示 is ticked in the main menu (the user's
//! call, docs/design/board-parity.md §六; upstream shows them by default,
//! and its cursor hints don't ask `showHints`).
//!
//! The line: `getHints` in upstream's order, the text centered in `text-xs`
//! `muted-foreground` with each shortcut a `design::Kbd`; strings are
//! upstream's `hints.*` (en / zh-CN). Drawn by the board view itself, not the
//! cached chrome: it follows the gesture (a resize, a box selection) and the
//! line editor's hovered point. Differs: no search, sidebar, alt-click
//! cycling (no cycling selection yet), embed or draw-to-shape hints.
//!
//! The cursor hint: the new arrow type (A again with the arrow tool) or the
//! arrow / line picked by its key, in a small box 16 px beside the pointer
//! (flipped at the board's edges), for 700 ms; a press hides it at once. A
//! tool's letter key hints only after 30 s without one (`CURSOR_HINT_COOLDOWN`),
//! its digit always. Looks: the tooltip's (`primary` face,
//! `primary-foreground` icon) where upstream uses its dark island colors.

use super::*;
use crate::board::action::Tool;
use crate::board::app_state::ArrowType;
use crate::board::canvas::Gesture;
use crate::board::handles::HandleType;
use crate::settings::tr;
use std::time::Duration;

/// One hint: upstream's template ("{{shortcut}} …") and its shortcuts.
struct Hint(&'static str, Vec<String>);

fn k(s: &str) -> String { shortcut(s) }
/// `getTaggedShortcutKey([…])`: a combination in one key cap, joined with " + ".
fn kk(keys: &[&str]) -> String { keys.iter().map(|s| shortcut(s)).collect::<Vec<_>>().join(" + ") }

/// `getHints`.
fn hints(me: &BoardView) -> Vec<Hint> {
    let a = me.app_state();
    let tool = me.tool();
    let one = |h: Hint| vec![h];
    // `isEraserActive`
    if tool == Tool::Eraser {
        return one(Hint(tr("按住{{shortcut}}反选被标记删除的元素", "Hold {{shortcut}} to revert the elements marked for deletion"), vec![k("Alt")]));
    }
    let sel = me.selected_elements();
    // creating or dragging an arrow's point
    if me.linear.as_ref().is_some_and(|l| l.is_dragging) && sel.first().is_some_and(|e| e.is_arrow()) {
        return one(Hint(tr("按住{{shortcut_1}}取消绑定，或按住{{shortcut_2}}绑定到固定点", "Hold {{shortcut_1}} to disable binding, or {{shortcut_2}} to bind at a fixed point"), vec![k("CtrlOrCmd"), k("Alt")]));
    }
    if matches!(tool, Tool::Arrow | Tool::Line) {
        if me.multi.is_some() {
            return one(Hint(tr("点击最后的点或按{{shortcut_1}}或{{shortcut_2}}完成", "Click on last point or press {{shortcut_1}} or {{shortcut_2}} to finish"), vec![k("Esc"), k("Enter")]));
        }
        if tool == Tool::Arrow {
            return one(Hint(tr("点击创建多个点，拖动创建直线。按 {{shortcut}} 切换箭头类型。", "Click to start multiple points, drag for single line. Press {{shortcut}} again to change arrow type."), vec!["A".into()]));
        }
        return one(Hint(tr("点击创建多个点 拖动创建直线", "Click to start multiple points, drag for single line"), vec![]));
    }
    match tool {
        Tool::FreeDraw => return one(Hint(tr("点击并拖动，完成时松开", "Click and drag, release when you're finished"), vec![])),
        Tool::Text => return one(Hint(tr("提示：您也可以使用选择工具双击任意位置来添加文字", "Tip: you can also add text by double-clicking anywhere with the selection tool"), vec![])),
        Tool::StickyNote => return one(Hint(tr("点击放置便签，或拖动调整大小", "Click to place a note, or drag to size it"), vec![])),
        // `hints.embeddable` (before the sticky note's upstream; they never meet), `hints.autoshape`
        Tool::Embeddable => return one(Hint(tr("点击并拖动以创建嵌入网页", "Click-drag to create a website embed"), vec![])),
        Tool::Autoshape => return one(Hint(tr("画出矩形、圆、菱形、直线或箭头", "Draw rectangles, circles, diamonds, lines and arrows"), vec![])),
        _ => {}
    }
    // `isResizing` / `isRotating` (the pointer is always a mouse here)
    let resize = match &me.gesture { Some(Gesture::Select(s)) => s.resize.as_ref().filter(|r| r.started).map(|r| r.handle), _ => None };
    if let (Some(h), [e]) = (resize, sel.as_slice()) && h != HandleType::Rotation {
        if e.is_linear() && e.linear().is_some_and(|l| l.points.len() == 2) {
            return one(Hint(tr("可以按住{{shortcut}}来约束角度", "You can constrain angle by holding {{shortcut}}"), vec![k("Shift")]));
        }
        // a note's corners keep its proportions unless Shift (its edges get the generic hint)
        let corner = matches!(h, HandleType::Nw | HandleType::Ne | HandleType::Sw | HandleType::Se);
        if e.is_sticky_note() && corner {
            return one(Hint(tr("按住{{shortcut_1}}可以自由缩放，按住{{shortcut_2}}可以从中间缩放", "hold {{shortcut_1}} to resize freely, {{shortcut_2}} to resize from the center"), vec![k("Shift"), k("Alt")]));
        }
        return one(if e.is_image() {
            Hint(tr("按住{{shortcut_1}}可以自由缩放， 按住{{shortcut_2}}可以从中间缩放", "You can resize freely by holding {{shortcut_1}}, hold {{shortcut_2}} to resize from the center"), vec![k("Shift"), k("Alt")])
        } else {
            Hint(tr("缩放时按住{{shortcut_1}}可以约束宽高比例， 按住{{shortcut_2}}可以从中间缩放", "You can constrain proportions by holding {{shortcut_1}} while resizing, hold {{shortcut_2}} to resize from the center"), vec![k("Shift"), k("Alt")])
        });
    }
    if resize == Some(HandleType::Rotation) {
        return one(Hint(tr("旋转时可以按住{{shortcut}}来约束角度", "You can constrain angles by holding {{shortcut}} while rotating"), vec![k("Shift")]));
    }
    if let [e] = sel.as_slice() && e.is_text() {
        return one(Hint(tr("双击或按{{shortcut}}编辑文本", "Double-click or press {{shortcut}} to edit text"), vec![k("Enter")]));
    }
    if me.text.is_some() {
        return one(Hint(tr("按{{shortcut_1}}或{{shortcut_2}}完成编辑", "Press {{shortcut_1}} or {{shortcut_2}} to finish editing"), vec![k("Esc"), kk(&["CtrlOrCmd", "Enter"])]));
    }
    if a.cropping_element_id.is_some() {
        return one(Hint(tr("点击图片以外的区域或按{{shortcut_1}}或{{shortcut_2}}完成裁剪", "Click outside the image or press {{shortcut_1}} or {{shortcut_2}} to finish cropping"), vec![k("Enter"), k("Esc")]));
    }
    if let [e] = sel.as_slice() && e.is_image() {
        return one(Hint(tr("双击图片或按{{shortcut}}开始裁剪", "Double click the image or press {{shortcut}} to crop the image"), vec![k("Enter")]));
    }
    if tool != Tool::Selection { return vec![]; }
    let editing_line = me.linear.as_ref().is_some_and(|l| l.is_editing);
    let dragging = matches!(&me.gesture, Some(Gesture::Select(s)) if s.dragged);
    if let Some(Gesture::Select(s)) = &me.gesture && s.rect.is_some() && sel.is_empty() && me.text.is_none() && !editing_line {
        return one(Hint(tr("按住{{shortcut}}深度选择，并避免拖拽", "Hold {{shortcut}} to deep select, and to prevent dragging"), vec![k("CtrlOrCmd")]));
    }
    if a.grid_mode_enabled && dragging {
        return one(Hint(tr("按住{{shortcut}}禁用吸附", "Hold {{shortcut}} to disable snapping"), vec![k("CtrlOrCmd")]));
    }
    if sel.is_empty() {
        return one(Hint(tr("要移动画布，请按住{{shortcut_1}}或{{shortcut_2}}同时拖拽鼠标，或使用抓手工具。", "To move canvas, hold {{shortcut_1}} or {{shortcut_2}} while dragging, or use the hand tool"), vec![tr("鼠标滚轮", "Scroll wheel").into(), k("Space")]));
    }
    let [e] = sel.as_slice() else { return vec![] };
    if e.is_linear() {
        let le = me.linear.as_ref().filter(|l| l.element_id == e.id);
        let n = e.linear().map(|l| l.points.len() as isize).unwrap_or(0);
        if e.is_arrow() && le.is_some_and(|l| l.hover_point_index == 0 || l.hover_point_index == n - 1) {
            return one(Hint(tr("双击切换箭头端点", "Double-click to toggle the arrowhead"), vec![]));
        }
        if let Some(l) = le.filter(|l| l.is_editing) {
            return one(if l.selected_points_indices.is_some() {
                Hint(tr("按{{shortcut_1}}移除点，按{{shortcut_2}}复制点，拖拽移动点", "Press {{shortcut_1}} to remove point(s), {{shortcut_2}} to duplicate, or drag to move"), vec![k("Delete"), kk(&["CtrlOrCmd", "D"])])
            } else {
                Hint(tr("选择要编辑的点 (按住{{shortcut_1}}选择多个)， 或按住{{shortcut_2}}并点击以添加新点", "Select a point to edit (hold {{shortcut_1}} to select multiple), or hold {{shortcut_2}} and click to add new points"), vec![k("Shift"), k("Alt")])
            });
        }
        return one(if e.is_line() {
            Hint(tr("双击或按{{shortcut}}编辑点", "Double-click or press {{shortcut}} to edit points"), vec![k("Enter")])
        } else {
            Hint(tr("按住{{shortcut_1}}双击，或者按{{shortcut_2}}编辑点", "Hold {{shortcut_1}} and Double-click or press {{shortcut_2}} to edit points"), vec![k("CtrlOrCmd"), kk(&["CtrlOrCmd", "Enter"])])
        });
    }
    // not while one is being drawn or the selection dragged
    let drawing = matches!(&me.gesture, Some(Gesture::Shape(_)));
    if !drawing && !dragging && e.is_text_bindable_container(false) {
        let bind = Hint(tr("按{{shortcut}}添加文本", "{{shortcut}} to add text"), vec![k("Enter")]);
        if e.is_flowchart_node() { return vec![bind, Hint(tr("按{{shortcut}}创建流程图", "{{shortcut}} to create a flowchart"), vec![kk(&["CtrlOrCmd", "↑↓"])])]; }
        return vec![bind];
    }
    vec![]
}

/// Text and `<kbd>` pieces, broken into words (CJK per character) so the
/// line wraps inside its width.
enum Piece { Word(String, bool), Kbd(String, bool) }

fn words(text: &str, space: &mut bool, out: &mut Vec<Piece>) {
    let mut buf = String::new();
    let flush = |buf: &mut String, space: &mut bool, out: &mut Vec<Piece>| if !buf.is_empty() { out.push(Piece::Word(std::mem::take(buf), *space)); *space = false; };
    for ch in text.chars() {
        if ch == ' ' { flush(&mut buf, space, out); *space = true; }
        else if ch > '\u{2e7f}' { flush(&mut buf, space, out); out.push(Piece::Word(ch.to_string(), *space)); *space = false; }
        else { buf.push(ch); }
    }
    flush(&mut buf, space, out);
}

fn pieces(hs: &[Hint]) -> Vec<Piece> {
    let mut out = vec![];
    let n = hs.len();
    let mut space = false;
    for (hi, Hint(t, keys)) in hs.iter().enumerate() {
        // several hints join with ", " without their final period
        let mut t = t.replace('\n', " ");
        if n > 1 { t = t.trim_end_matches(['.', '。']).to_string(); if hi + 1 < n { t.push_str(", "); } }
        let mut rest = t.as_str();
        while let Some(i) = rest.find("{{") {
            words(&rest[..i], &mut space, &mut out);
            let j = rest[i..].find("}}").map_or(rest.len(), |j| i + j + 2);
            let key = keys.get(if rest[i..j].contains("_2") { 1 } else { 0 }).cloned().unwrap_or_default();
            out.push(Piece::Kbd(key, space));
            space = false;
            rest = &rest[j..];
        }
        words(rest, &mut space, &mut out);
    }
    out
}

/// The hint line, under the tool bar (None: hints off, or nothing to say).
pub(crate) fn line(me: &BoardView) -> Option<Div> {
    // (it goes with the tool bar: not in zen or view mode)
    if !me.app.show_hints || me.app.zen_mode_enabled || me.app.view_mode_enabled { return None; }
    let hs = hints(me);
    if hs.is_empty() { return None; }
    let g = design::geo();
    // a line as tall as a key cap, so wrapped lines don't touch
    let mut line = div().max_w(px(HINT_W)).p(px(4.)).flex().flex_wrap().justify_center().items_center().text_size(px(g.text_xs)).line_height(px(20.)).text_color(design::color::muted_foreground());
    for p in pieces(&hs) {
        line = line.child(match p {
            Piece::Word(w, sp) => div().when(sp, |d| d.ml(px(3.))).child(w),
            Piece::Kbd(k, sp) => div().when(sp, |d| d.ml(px(3.))).mx(px(2.)).child(design::Kbd::new(k)),
        });
    }
    let top = style::TOP_PADDING + crate::design::toolbar::TOOLBAR_H + 4.;
    Some(div().absolute().top(px(top)).left(px(style::PADDING)).right(px(style::PADDING)).flex().justify_center().child(line))
}

/// How wide the line wraps (about the tool bar's width).
const HINT_W: f32 = 560.;

// ---------------------------------------------------------------------------
// the cursor hint
// ---------------------------------------------------------------------------

/// `CURSOR_HINT_DURATION`, `CURSOR_HINT_FADE_DURATION`, `CURSOR_HINT_GAP`,
/// `CURSOR_HINT_COOLDOWN`.
const DURATION: Duration = Duration::from_millis(700);
const FADE: Duration = Duration::from_millis(100);
const GAP: f32 = 16.;
const COOLDOWN: Duration = Duration::from_secs(30);

/// What a cursor hint shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CursorHint { Arrow(ArrowType), Line }

/// The cursor hint showing: what, its trigger (a new one restarts the
/// clock), and whether it is fading out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CursorHintShown { pub what: CursorHint, nonce: u64, fading: bool }

/// `CursorHints.show`: nothing before the pointer has been over the board.
fn show(me: &mut BoardView, what: CursorHint, cx: &mut Context<BoardView>) {
    if !me.app.show_hints || me.pointer == point(px(0.), px(0.)) { return; }
    me.cursor_hint_at = Some(web_time::Instant::now());
    let nonce = me.cursor_hint.map_or(0, |h| h.nonce + 1);
    me.cursor_hint = Some(CursorHintShown { what, nonce, fading: false });
    cx.notify();
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(DURATION).await;
        let _ = this.update(cx, |me, cx| if let Some(h) = &mut me.cursor_hint && h.nonce == nonce { h.fading = true; cx.notify(); });
        cx.background_executor().timer(FADE).await;
        let _ = this.update(cx, |me, cx| if me.cursor_hint.is_some_and(|h| h.nonce == nonce) { me.cursor_hint = None; cx.notify(); });
    }).detach();
}

/// `onArrowTypeCycled`: always.
pub(crate) fn arrow_type_cycled(me: &mut BoardView, cx: &mut Context<BoardView>) { let t = me.app.current_item_arrow_type; show(me, CursorHint::Arrow(t), cx); }

/// `onToolShortcut`: a digit always, a letter after the cooldown.
pub(crate) fn tool_shortcut(me: &mut BoardView, line: bool, digit: bool, cx: &mut Context<BoardView>) {
    if digit || me.cursor_hint_at.is_none_or(|t| t.elapsed() >= COOLDOWN) {
        let what = if line { CursorHint::Line } else { CursorHint::Arrow(me.app.current_item_arrow_type) };
        show(me, what, cx);
    }
}

/// A press hides it (`onPointerDown`).
pub(crate) fn hide(me: &mut BoardView) { me.cursor_hint = None; }

/// The hint beside the pointer (`positionElementBesideCursor`): its side
/// flips where it would leave the board.
pub(crate) fn cursor(me: &BoardView) -> Option<Div> {
    let h = me.cursor_hint?;
    let icon = match h.what {
        CursorHint::Arrow(t) => picture(match t { ArrowType::Sharp => "arrow-sharp", ArrowType::Round => "arrow-round", ArrowType::Elbow => "arrow-elbow" }, 16., design::color::primary_foreground()).into_any_element(),
        CursorHint::Line => design::icon(super::toolbar::tool_icon_name(Tool::Line), 16., design::color::primary_foreground()).into_any_element(),
    };
    let b = me.bounds.get();
    let size = 16. + 2. * 6.;
    let axis = |at: f32, room: f32| { let p = if at + GAP + size > room { at - GAP - size } else { at + GAP }; p.clamp(0., (room - size).max(0.)) };
    let (x, y) = (axis(f32::from(me.pointer.x - b.origin.x), f32::from(b.size.width)), axis(f32::from(me.pointer.y - b.origin.y), f32::from(b.size.height)));
    Some(div().absolute().left(px(x)).top(px(y)).size(px(size)).flex().items_center().justify_center().rounded(px(design::geo().menu_row_r)).bg(design::color::primary())
        .when(h.fading, |d| d.opacity(0.)).child(icon))
}
