//! The board's keyboard, after Excalidraw `actions/shortcuts.ts`, the
//! actions' `keyTest`s (`actions/manager.tsx` runs them) and `App.tsx`'s
//! `onKeyDown` / `onKeyUp` (tool keys, Q, arrows, page keys, Enter, Escape)
//! @ 3a317b5. Bindings
//! live in the `Board` context, outside text fields, so they win over the
//! document's while the board is open; window-level keys (⌘W, ⌘Q) aren't
//! bound here and still work. Tool letters and digits come as key-down
//! events (any binding would shadow typing elsewhere).

use super::BoardView;
use super::action::{BoardAction, End, Layer, Tool};
use super::align::{Axis, Position};
use super::app_state::ToolType;
use super::consts::{ELEMENT_SHIFT_TRANSLATE_AMOUNT, ELEMENT_TRANSLATE_AMOUNT};
use super::history::CaptureUpdateAction;
use super::selection::{SelectedOpts, get_selected_elements};
use super::Hooks;
use gpui::*;

actions!(board, [
    Escape, Enter, Undo, Redo, SelectAll, Delete, Duplicate, Copy, Cut, Paste, PastePlain, CopyStyles, PasteStyles, Group, Ungroup,
    BringForward, SendBackward, BringToFront, SendToBack, FlipH, FlipV, ToggleLock, ToggleGrid, ToggleSnap, ZoomIn, ZoomOut, ResetZoom,
    ZoomToFit, ZoomToSelection, ZoomToFitSelection, CopyAsPng, DistributeH, DistributeV, PageUp, PageDown, PageLeft, PageRight, Help, AlignTop, AlignBottom, AlignLeft, AlignRight, FontBigger, FontSmaller, SubmitText,
    NudgeLeft, NudgeRight, NudgeUp, NudgeDown, NudgeLeftBig, NudgeRightBig, NudgeUpBig, NudgeDownBig,
    FlowLeft, FlowRight, FlowUp, FlowDown, NavLeft, NavRight, NavUp, NavDown,
    TextIndent, TextOutdent, TextZoomIn, TextZoomOut, TextResetZoom, ToggleZenMode, ToggleViewMode, ToggleStats, ToggleTheme, Link,
    FindOnCanvas, CommandPalette, ExportImage, SaveToDisk,
]);

pub fn bind_keys(cx: &mut App) {
    super::text_editor::watch_keys(cx);
    // the chrome's keyboard menus and dialogs keep their keys (Esc, ↩, the arrows, letters); a
    // focused control in the chrome (a tool, an option, a colour, the opacity) its ↩, Esc and
    // arrows (`nav`), an open colour picker its ⇧1–5 (`pick`)
    let c = Some("Board && !TextField && !Menu && !Dialog");
    let nav = Some("Board && !TextField && !Menu && !Dialog && !Button && !Slider && !ColorPicker && !IconPicker");
    let pick = Some("Board && !TextField && !Menu && !Dialog && !ColorPicker");
    // view mode (`ViewMode`) keeps the keys of the actions upstream marks
    // `viewMode: true` (the zoom, the grid, the modes, help) and the page keys
    let e = Some("Board && !TextField && !Menu && !Dialog && !ViewMode");
    let nav_e = Some("Board && !TextField && !Menu && !Dialog && !Button && !Slider && !ColorPicker && !IconPicker && !ViewMode");
    // Written for the Mac; `shortcuts::pc_binding` turns cmd into ctrl elsewhere.
    cx.bind_keys([
        KeyBinding::new("escape", Escape, nav),
        KeyBinding::new("enter", Enter, nav_e),
        KeyBinding::new("cmd-enter", Enter, nav_e),
        KeyBinding::new("cmd-z", Undo, e),
        KeyBinding::new("cmd-shift-z", Redo, e),
        KeyBinding::new("cmd-y", Redo, e),
        KeyBinding::new("cmd-a", SelectAll, e),
        KeyBinding::new("backspace", Delete, e),
        KeyBinding::new("delete", Delete, e),
        KeyBinding::new("cmd-d", Duplicate, e),
        KeyBinding::new("cmd-c", Copy, e),
        KeyBinding::new("cmd-x", Cut, e),
        KeyBinding::new("cmd-v", Paste, e),
        KeyBinding::new("cmd-shift-v", PastePlain, e),
        KeyBinding::new("cmd-alt-c", CopyStyles, e),
        KeyBinding::new("cmd-alt-v", PasteStyles, e),
        KeyBinding::new("cmd-g", Group, e),
        KeyBinding::new("cmd-shift-g", Ungroup, e),
        KeyBinding::new("cmd-]", BringForward, e),
        KeyBinding::new("cmd-[", SendBackward, e),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-alt-]" } else { "cmd-shift-]" }, BringToFront, e),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-alt-[" } else { "cmd-shift-[" }, SendToBack, e),
        KeyBinding::new("shift-h", FlipH, e),
        KeyBinding::new("shift-v", FlipV, e),
        KeyBinding::new("cmd-shift-l", ToggleLock, e),
        KeyBinding::new("cmd-'", ToggleGrid, c),
        KeyBinding::new("alt-s", ToggleSnap, e),
        KeyBinding::new("alt-z", ToggleZenMode, c),
        KeyBinding::new("alt-r", ToggleViewMode, c),
        KeyBinding::new("alt-/", ToggleStats, c),
        KeyBinding::new("shift-alt-d", ToggleTheme, c),
        KeyBinding::new("cmd-=", ZoomIn, c),
        KeyBinding::new("cmd-+", ZoomIn, c),
        KeyBinding::new("shift-=", ZoomIn, c),
        KeyBinding::new("cmd--", ZoomOut, c),
        KeyBinding::new("shift--", ZoomOut, c),
        KeyBinding::new("cmd-0", ResetZoom, c),
        KeyBinding::new("shift-0", ResetZoom, pick),
        KeyBinding::new("shift-1", ZoomToFit, pick),
        KeyBinding::new("shift-!", ZoomToFit, pick),
        KeyBinding::new("shift-2", ZoomToSelection, pick),
        KeyBinding::new("shift-@", ZoomToSelection, pick),
        KeyBinding::new("shift-3", ZoomToFitSelection, pick),
        KeyBinding::new("shift-#", ZoomToFitSelection, pick),
        KeyBinding::new("shift-alt-c", CopyAsPng, e),
        // `actionChangeExportScale`'s dialog and `actionSaveFileToDisk` (both `viewMode: true`)
        KeyBinding::new("cmd-shift-e", ExportImage, c),
        KeyBinding::new("cmd-shift-s", SaveToDisk, c),
        KeyBinding::new("alt-h", DistributeH, e),
        KeyBinding::new("alt-v", DistributeV, e),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("shift-pageup", PageLeft, c),
        KeyBinding::new("shift-pagedown", PageRight, c),
        KeyBinding::new("shift-?", Help, c),
        KeyBinding::new("?", Help, c),
        KeyBinding::new("cmd-k", Link, e),
        KeyBinding::new("cmd-shift-up", AlignTop, e),
        KeyBinding::new("cmd-shift-down", AlignBottom, e),
        KeyBinding::new("cmd-shift-left", AlignLeft, e),
        KeyBinding::new("cmd-shift-right", AlignRight, e),
        KeyBinding::new("cmd-shift-.", FontBigger, e),
        KeyBinding::new("cmd-shift->", FontBigger, e),
        KeyBinding::new("cmd-shift-,", FontSmaller, e),
        KeyBinding::new("cmd-shift-<", FontSmaller, e),
        KeyBinding::new("left", NudgeLeft, nav_e),
        KeyBinding::new("right", NudgeRight, nav_e),
        KeyBinding::new("up", NudgeUp, nav_e),
        KeyBinding::new("down", NudgeDown, nav_e),
        KeyBinding::new("shift-left", NudgeLeftBig, nav_e),
        KeyBinding::new("shift-right", NudgeRightBig, nav_e),
        KeyBinding::new("shift-up", NudgeUpBig, nav_e),
        KeyBinding::new("shift-down", NudgeDownBig, nav_e),
        KeyBinding::new("cmd-left", FlowLeft, e),
        KeyBinding::new("cmd-right", FlowRight, e),
        KeyBinding::new("cmd-up", FlowUp, e),
        KeyBinding::new("cmd-down", FlowDown, e),
        KeyBinding::new("alt-left", NavLeft, e),
        KeyBinding::new("alt-right", NavRight, e),
        KeyBinding::new("alt-up", NavUp, e),
        KeyBinding::new("alt-down", NavDown, e),
        // in the text editor (`textWysiwyg`'s `onkeydown`): the zoom about the caret, the
        // font size, ⌘] / ⌘[ indenting as Tab / ⇧Tab (while the window's own keys are bound,
        // its actions on these keys are taken by the editor instead: `text_editor::element`)
        KeyBinding::new("cmd-enter", SubmitText, Some("BoardText")),
        KeyBinding::new("cmd-]", TextIndent, Some("BoardText")),
        KeyBinding::new("cmd-[", TextOutdent, Some("BoardText")),
        KeyBinding::new("cmd-=", TextZoomIn, Some("BoardText")),
        KeyBinding::new("cmd-+", TextZoomIn, Some("BoardText")),
        KeyBinding::new("cmd--", TextZoomOut, Some("BoardText")),
        KeyBinding::new("cmd-0", TextResetZoom, Some("BoardText")),
        KeyBinding::new("cmd-shift-.", FontBigger, Some("BoardText")),
        KeyBinding::new("cmd-shift->", FontBigger, Some("BoardText")),
        KeyBinding::new("cmd-shift-,", FontSmaller, Some("BoardText")),
        KeyBinding::new("cmd-shift-<", FontSmaller, Some("BoardText")),
    ]);
}

/// ⌘F finds on the canvas, not under a dialog (`openDialog`); ⌘/ and ⇧⌘P open or close the
/// command palette; not while a text is edited. Bound after the window's keys, as `bind_keys`
/// is (`main::init_app`): those have no context (they match as deep as anything) and the later
/// binding wins a tie, so the app's 文档内查找 (⌘F) and 查看快捷键 (⌘/) wait while the board is open.
pub fn bind_late_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-f", FindOnCanvas, Some("Board && !BoardText && !Dialog")),
        KeyBinding::new("cmd-/", CommandPalette, Some("Board && !BoardText")),
        KeyBinding::new("cmd-shift-p", CommandPalette, Some("Board && !BoardText")),
    ]);
}

macro_rules! on {
    ($d:expr, $cx:expr, $($a:ident => $b:expr),* $(,)?) => {
        $d$(.on_action($cx.listener(|me, _: &$a, window, cx| { let f: fn(&mut BoardView, &mut Window, &mut Context<BoardView>) = $b; f(me, window, cx) })))*
    };
}

fn run(a: BoardAction) -> impl Fn(&mut BoardView, &mut Window, &mut Context<BoardView>) { move |me, window, cx| me.run(a.clone(), window, cx) }

pub fn listeners(d: Stateful<Div>, cx: &mut Context<BoardView>) -> Stateful<Div> {
    let d = on!(d, cx,
        Escape => escape,
        Enter => enter,
        SubmitText => |me, window, cx| super::text_editor::submit(me, true, window, cx),
        TextIndent => |me, _, cx| super::text_editor::indent_lines(me, false, cx),
        TextOutdent => |me, _, cx| super::text_editor::indent_lines(me, true, cx),
        TextZoomIn => |me, w, cx| text_zoom(me, super::viewport::zoom_in, w, cx),
        TextZoomOut => |me, w, cx| text_zoom(me, super::viewport::zoom_out, w, cx),
        TextResetZoom => |me, w, cx| text_zoom(me, super::viewport::reset_zoom, w, cx),
        NudgeLeft => |me, w, cx| nudge(me, [-1., 0.], false, w, cx),
        NudgeRight => |me, w, cx| nudge(me, [1., 0.], false, w, cx),
        NudgeUp => |me, w, cx| nudge(me, [0., -1.], false, w, cx),
        NudgeDown => |me, w, cx| nudge(me, [0., 1.], false, w, cx),
        NudgeLeftBig => |me, w, cx| nudge(me, [-1., 0.], true, w, cx),
        NudgeRightBig => |me, w, cx| nudge(me, [1., 0.], true, w, cx),
        NudgeUpBig => |me, w, cx| nudge(me, [0., -1.], true, w, cx),
        NudgeDownBig => |me, w, cx| nudge(me, [0., 1.], true, w, cx),
        FlowLeft => |me, _, cx| super::tools::flowchart::create(me, super::flowchart::LinkDirection::Left, cx),
        FlowRight => |me, _, cx| super::tools::flowchart::create(me, super::flowchart::LinkDirection::Right, cx),
        FlowUp => |me, _, cx| super::tools::flowchart::create(me, super::flowchart::LinkDirection::Up, cx),
        FlowDown => |me, _, cx| super::tools::flowchart::create(me, super::flowchart::LinkDirection::Down, cx),
        NavLeft => |me, _, cx| super::tools::flowchart::navigate(me, super::flowchart::LinkDirection::Left, cx),
        NavRight => |me, _, cx| super::tools::flowchart::navigate(me, super::flowchart::LinkDirection::Right, cx),
        NavUp => |me, _, cx| super::tools::flowchart::navigate(me, super::flowchart::LinkDirection::Up, cx),
        NavDown => |me, _, cx| super::tools::flowchart::navigate(me, super::flowchart::LinkDirection::Down, cx),
    );
    let d = d
        .on_action(cx.listener(|me, _: &Undo, w, cx| run(BoardAction::Undo)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Redo, w, cx| run(BoardAction::Redo)(me, w, cx)))
        .on_action(cx.listener(|me, _: &SelectAll, w, cx| run(BoardAction::SelectAll)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Delete, w, cx| run(BoardAction::Delete)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Duplicate, w, cx| run(BoardAction::Duplicate)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Copy, w, cx| run(BoardAction::Copy)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Cut, w, cx| run(BoardAction::Cut)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Paste, w, cx| run(BoardAction::Paste)(me, w, cx)))
        .on_action(cx.listener(|me, _: &PastePlain, w, cx| super::run::paste(me, true, w, cx)))
        .on_action(cx.listener(|me, _: &CopyStyles, w, cx| run(BoardAction::CopyStyles)(me, w, cx)))
        .on_action(cx.listener(|me, _: &PasteStyles, w, cx| run(BoardAction::PasteStyles)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Group, w, cx| run(BoardAction::Group)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Ungroup, w, cx| run(BoardAction::Ungroup)(me, w, cx)))
        .on_action(cx.listener(|me, _: &BringForward, w, cx| run(BoardAction::Layer(Layer::Forward))(me, w, cx)))
        .on_action(cx.listener(|me, _: &SendBackward, w, cx| run(BoardAction::Layer(Layer::Backward))(me, w, cx)))
        .on_action(cx.listener(|me, _: &BringToFront, w, cx| run(BoardAction::Layer(Layer::Front))(me, w, cx)))
        .on_action(cx.listener(|me, _: &SendToBack, w, cx| run(BoardAction::Layer(Layer::Back))(me, w, cx)))
        .on_action(cx.listener(|me, _: &FlipH, w, cx| run(BoardAction::FlipHorizontal)(me, w, cx)))
        .on_action(cx.listener(|me, _: &FlipV, w, cx| run(BoardAction::FlipVertical)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleLock, w, cx| run(BoardAction::ToggleLock)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleGrid, w, cx| run(BoardAction::ToggleGrid)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleSnap, w, cx| run(BoardAction::ToggleSnap)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleZenMode, w, cx| run(BoardAction::ToggleZenMode)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleViewMode, w, cx| run(BoardAction::ToggleViewMode)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleStats, w, cx| run(BoardAction::ToggleStats)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ToggleTheme, w, cx| run(BoardAction::ToggleAppearance)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ZoomIn, w, cx| run(BoardAction::ZoomIn)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ZoomOut, w, cx| run(BoardAction::ZoomOut)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ResetZoom, w, cx| run(BoardAction::ResetZoom)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ZoomToFit, w, cx| run(BoardAction::ZoomToFit)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ZoomToSelection, w, cx| run(BoardAction::ZoomToSelection)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ZoomToFitSelection, w, cx| run(BoardAction::ZoomToFitSelection)(me, w, cx)))
        .on_action(cx.listener(|me, _: &CopyAsPng, w, cx| run(BoardAction::CopyAsPng)(me, w, cx)))
        .on_action(cx.listener(|me, _: &ExportImage, w, cx| run(BoardAction::ExportImage)(me, w, cx)))
        .on_action(cx.listener(|me, _: &SaveToDisk, w, cx| run(BoardAction::SaveToDisk)(me, w, cx)))
        .on_action(cx.listener(|me, _: &DistributeH, w, cx| run(BoardAction::Distribute(Axis::X))(me, w, cx)))
        .on_action(cx.listener(|me, _: &DistributeV, w, cx| run(BoardAction::Distribute(Axis::Y))(me, w, cx)))
        .on_action(cx.listener(|me, _: &PageUp, _, cx| page(me, false, false, cx)))
        .on_action(cx.listener(|me, _: &PageDown, _, cx| page(me, true, false, cx)))
        .on_action(cx.listener(|me, _: &PageLeft, _, cx| page(me, false, true, cx)))
        .on_action(cx.listener(|me, _: &PageRight, _, cx| page(me, true, true, cx)))
        .on_action(cx.listener(|me, _: &Help, w, cx| run(BoardAction::ShowHelp)(me, w, cx)))
        .on_action(cx.listener(|me, _: &Link, w, cx| run(BoardAction::Link)(me, w, cx)))
        .on_action(cx.listener(|me, _: &FindOnCanvas, _, cx| super::find::toggle(me, cx)))
        .on_action(cx.listener(|me, _: &CommandPalette, w, cx| super::chrome::palette::toggle(me, w, cx)))
        .on_action(cx.listener(|me, _: &AlignTop, w, cx| run(BoardAction::Align(Axis::Y, Position::Start))(me, w, cx)))
        .on_action(cx.listener(|me, _: &AlignBottom, w, cx| run(BoardAction::Align(Axis::Y, Position::End))(me, w, cx)))
        .on_action(cx.listener(|me, _: &AlignLeft, w, cx| run(BoardAction::Align(Axis::X, Position::Start))(me, w, cx)))
        .on_action(cx.listener(|me, _: &AlignRight, w, cx| run(BoardAction::Align(Axis::X, Position::End))(me, w, cx)))
        .on_action(cx.listener(|me, _: &FontBigger, w, cx| super::run::font_step(me, true, w, cx)))
        .on_action(cx.listener(|me, _: &FontSmaller, w, cx| super::run::font_step(me, false, w, cx)));
    let _ = End::Start;
    d.on_key_down(cx.listener(key_down))
}

/// Tool keys (`findShapeByKey`) and Q (tool lock), with no modifiers but
/// Shift for digits' symbols, on the board itself or one of its chrome's
/// buttons and sliders (upstream's keys are the document's; not while a text
/// field, a menu, a dialog or a picker has them).
fn key_down(me: &mut BoardView, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<BoardView>) {
    let chrome = || !window.context_stack().iter().any(|c| ["TextField", "Menu", "Dialog", "ColorPicker", "IconPicker"].iter().any(|k| c.contains(k)));
    let in_convert = super::chrome::convert::has_keys(window);
    if !(me.focus.is_focused(window) || chrome() || in_convert) || me.text.is_some() { return; }
    if super::chrome::color_picker::hotkey(me, ev, window, cx) { cx.stop_propagation(); return; }
    let m = &ev.keystroke.modifiers;
    let key = ev.keystroke.key.as_str();
    let cmd = crate::shortcuts::secondary(m);
    // view mode: of the tools only the hand and the laser (`onKeyDown`:
    // `viewModeEnabled` takes no shape keys but theirs)
    if me.app.view_mode_enabled && !(matches!(key, "h" | "k") && !cmd && !m.alt && !m.control && !m.shift) { return; }
    // the eye dropper (`onKeyDown`'s end): ⇧S the stroke, I or ⇧G the background
    if !cmd && !m.control && !m.alt && !ev.is_held && me.gesture.is_none() && (key == "s" && m.shift || key == "i" && !m.shift || key == "g" && m.shift) {
        super::eye_dropper::open(me, super::eye_dropper::EyeDropper::new(super::eye_dropper::OnSelect::Keys { stroke: key == "s" }, Some(key == "s"), false), window, cx);
        cx.stop_propagation();
        return;
    }
    // `onKeyDown`: ⌘⌫ asks to reset the canvas; G / S open the background /
    // stroke picker and ⇧F the font list, for the selection or the tool
    if cmd && !m.alt && matches!(key, "backspace" | "delete") { super::chrome::set_pop(Some(super::chrome::Pop::ClearCanvas), cx); cx.stop_propagation(); return; }
    if !cmd && !m.alt && !m.control && !ev.is_held && (matches!(key, "g" | "s") && !m.shift || key == "f" && m.shift) {
        use super::utils::has_background;
        let tool = me.app.active_tool.ty;
        let sel: Vec<_> = me.selected_elements().into_iter().cloned().collect();
        if tool == ToolType::Selection && sel.is_empty() { return; }
        let tool_ty = super::types::ElementType::parse(tool.as_str());
        let pop = match key {
            "g" if tool_ty.is_some_and(has_background) || sel.iter().any(|e| has_background(e.ty())) => Some(super::chrome::Pop::Background),
            "s" => Some(super::chrome::Pop::Stroke),
            "f" if tool == ToolType::Text || sel.iter().any(|e| e.is_text() || e.bound_text_id().is_some()) => Some(super::chrome::Pop::Font),
            _ => None,
        };
        if let Some(p) = pop { super::chrome::set_pop(Some(p), cx); cx.stop_propagation(); }
        return;
    }
    // Tab / ⇧Tab on the board or the shape-switch popup: switch the shapes'
    // type (App.tsx's "Shape switching"); with nothing to switch the focus walks on
    if key == "tab" && !cmd && !m.alt && !m.control && (me.focus.is_focused(window) || in_convert) && !me.gesture.as_ref().is_some_and(|g| !matches!(g, super::canvas::Gesture::Pan { .. })) {
        if super::chrome::convert::tab(me, m.shift, window, cx) { cx.stop_propagation(); }
        return;
    }
    // ⇧X: draw to shape (`TOOLS.autoshape`: X with Shift; X alone is the pen's)
    if key == "x" && m.shift && !m.platform && !m.control && !m.alt && !ev.is_held && !me.gesture.as_ref().is_some_and(|g| !matches!(g, super::canvas::Gesture::Pan { .. })) {
        me.set_tool(Tool::Autoshape, window, cx);
        cx.stop_propagation();
        return;
    }
    if m.platform || m.control || m.alt || m.shift || ev.is_held { return; }
    // not while something is being drawn, boxed or dragged (`newElement`,
    // `selectionElement`, `selectedElementsAreBeingDragged`); a pan is fine
    if me.gesture.as_ref().is_some_and(|g| !matches!(g, super::canvas::Gesture::Pan { .. })) { return; }
    if key == "q" { me.run(BoardAction::ToggleToolLock, window, cx); cx.stop_propagation(); return; }
    // `actionToggleWrap`: something selected
    if key == "w" {
        if super::actions::can_toggle_wrap(me.elements(), &me.app) { me.run(BoardAction::ToggleWrap, window, cx); cx.stop_propagation(); }
        return;
    }
    // the pen also takes X (`letterKey: [P, X]`)
    let key = if key == "x" { "p" } else { key };
    let tools = [Tool::Selection, Tool::Rectangle, Tool::Diamond, Tool::Ellipse, Tool::Arrow, Tool::Line, Tool::FreeDraw, Tool::Text, Tool::Image, Tool::Eraser, Tool::Hand, Tool::Frame, Tool::StickyNote, Tool::Laser, Tool::BucketFill];
    let hit = tools.into_iter().find(|t| t.shortcut().is_some_and(|(l, n)| l == key || n.is_some_and(|n| n.to_string() == key)));
    if let Some(t) = hit {
        // toggle tools go back when pressed again
        if t == Tool::Image {
            me.run(BoardAction::InsertImage, window, cx);
        } else if t == Tool::Arrow && me.tool() == Tool::Arrow {
            // the arrow tool again: the next arrow type (sharp → round → elbow)
            me.app.current_item_arrow_type = me.app.current_item_arrow_type.next();
            me.commit(None, cx);
            super::chrome::hints::arrow_type_cycled(me, cx);
        } else if t == Tool::BucketFill && me.tool() == Tool::BucketFill {
            // B again: the bucket's next color (`cycleBackgroundColor`)
            super::tools::bucket::cycle(me, window, cx);
        } else if t == Tool::Selection {
            // V / 1: whichever selection tool is preferred
            me.set_tool(super::tool_of(me.app.preferred_selection_tool.ty), window, cx);
        } else if matches!(t, Tool::Hand | Tool::Eraser) && me.tool() == t {
            let back = me.app.active_tool.last_active_tool.map(super::tool_of).unwrap_or(Tool::Selection);
            me.set_tool(back, window, cx);
        } else {
            me.set_tool(t, window, cx);
            // `cursorHints.onToolShortcut`
            if matches!(t, Tool::Arrow | Tool::Line) { super::chrome::hints::tool_shortcut(me, t == Tool::Line, key.chars().all(|c| c.is_ascii_digit()), cx); }
        }
        cx.stop_propagation();
    }
}

/// Escape: finish or cancel what's going on, then leave a group or the
/// selection, then the tool; with nothing left, close the board.
fn escape(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    // an open eye dropper is cancelled, nothing else
    if me.eye_dropper.is_some() { return super::eye_dropper::close(me, cx); }
    // the shape-switch popup closes, and Esc goes on (App.tsx)
    super::chrome::convert::close(me, cx);
    if super::tools::flowchart::cancel(me, cx) { return; }
    // the element link dialog's Esc (a window key upstream): cancelled
    if me.links.dialog.is_some() { return super::links::close_dialog(me, window, cx); }
    if super::tools::crop::finish(me, cx) { return; }
    if me.menu.is_some() { me.menu = None; cx.notify(); return; }
    if super::chrome::pop(cx).is_some() { super::chrome::set_pop(None, cx); return; }
    if me.help { me.help = false; cx.notify(); return; }
    // the search panel (upstream's sidebar closes on Esc anywhere but in a dialog or popup)
    if me.search.is_some() { return super::find::close(me, cx); }
    // the library's tab (its own field's Esc clears its selection, then its search, first)
    if me.library.is_some() { return super::library::escape_canvas(me, cx); }
    // a tool dragged out of the tool bar: dropped without a trace
    if matches!(me.gesture, Some(super::canvas::Gesture::ToolDrag(_))) { me.gesture = None; cx.notify(); return; }
    // a pending center click goes with the tool (`AppTextTool.cancel`)
    if matches!(me.gesture, Some(super::canvas::Gesture::TextPending(_))) { me.gesture = None; me.text_tool_hover = None; }
    if me.gesture.is_some() { return; }
    if me.multi.is_some() { super::tools::linear::finalize(me, cx); return; }
    if me.linear.as_ref().is_some_and(|l| l.is_editing) {
        // `actionFinalize`
        let m = me.m.clone();
        let hooks = Hooks(&*m);
        let le = me.linear.clone().unwrap();
        let ctx = crate::board::lctx(&me.app, &hooks, false);
        let (_, next) = super::linear::finalize_element(&le.element_id, Some(&le), &Default::default(), &mut me.scene, &ctx);
        me.set_linear(next.map(|l| super::linear::LinearElementEditor { is_editing: false, ..l }));
        me.commit(Some(CaptureUpdateAction::Immediately), cx);
        return;
    }
    let tool = me.app.active_tool.ty;
    if !me.app.selected_element_ids.is_empty() || me.app.editing_group_id.is_some() || tool != ToolType::Selection {
        me.run(BoardAction::Deselect, window, cx);
        return;
    }
    me.close(window, cx);
}

/// Enter: edit the selected text or label,
/// open the line editor (⌘ for arrows), rename a frame.
fn enter(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    if me.links.dialog.is_some() { return super::links::confirm(me, window, cx); }
    if me.multi.is_some() { super::tools::linear::finalize(me, cx); return; }
    if super::tools::crop::finish(me, cx) { return; }
    let sel: Vec<_> = me.selected_elements().into_iter().cloned().collect();
    let [e] = sel.as_slice() else { return };
    if e.is_image() { super::tools::crop::start(me, &e.id, cx); return; }
    let mods = window.modifiers();
    let cmd = crate::shortcuts::secondary(&mods);
    if cmd || e.is_line() {
        if e.is_linear() && !me.linear.as_ref().is_some_and(|l| l.is_editing && l.element_id == e.id) && !e.is_elbow_arrow() {
            me.store.schedule_capture();
            me.run(BoardAction::ToggleLinearEditor, window, cx);
        }
    } else if e.is_text() || super::text::is_valid_text_container(e.ty()) {
        let c = super::text::get_container_center(e, &me.scene);
        let container = (!e.is_text()).then(|| e.id.clone());
        super::tools::text::start_editing(me, c, container, true, None, window, cx);
    } else if e.is_frame_like() {
        super::frame_name::begin(me, &e.id, window, cx);
    }
}

/// ⌘= / ⌘- / ⌘0 in the text editor: the zoom about the caret
/// (`getCaretZoomAnchor`), the editor following.
pub(super) fn text_zoom(me: &mut BoardView, f: fn(super::viewport::Viewport, super::viewport::Canvas, Option<[f64; 2]>, Option<&super::viewport::ScrollConstraints>) -> super::viewport::Viewport, window: &mut Window, cx: &mut Context<BoardView>) {
    let at = super::text_editor::caret_anchor(me, window, cx);
    let v = f(me.viewport(), me.canvas(), at, None);
    me.set_viewport(v, cx);
}

/// PageUp / PageDown (⇧: left / right): a page (`maybeHandlePageScrollKeyDown`).
fn page(me: &mut BoardView, down: bool, shift: bool, cx: &mut Context<BoardView>) {
    let v = super::viewport::page_scroll(me.viewport(), me.canvas(), down, shift);
    me.set_viewport(v, cx);
}

/// A key comes up (`onKeyUp`): after arrow keys moved the selection, the
/// moved arrows' bindings settle (`bindOrUnbindBindingElements` and the fixed
/// points) and the moves become one undo step, however long the key was held.
pub fn key_up(me: &mut BoardView, ev: &KeyUpEvent, cx: &mut Context<BoardView>) {
    if !matches!(ev.keystroke.key.as_str(), "left" | "right" | "up" | "down") || !std::mem::take(&mut me.nudged) { return; }
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let ctx = super::binding::BindingCtx { hooks: &hooks, ..super::binding::BindingCtx::from_app(&me.app) };
    let sel: Vec<String> = me.selected_elements().iter().map(|e| e.id.clone()).collect();
    super::binding::rebind_after_nudge(&sel, &mut me.scene, &ctx);
    me.store.schedule_capture();
    me.commit(None, cx);
}

/// Arrow keys: move the selection one pixel (Shift: 5), or a grid step; the
/// step isn't an undo step yet (`key_up` makes it one).
fn nudge(me: &mut BoardView, dir: [f64; 2], big: bool, _: &mut Window, cx: &mut Context<BoardView>) {
    let grid = me.app.grid_mode_enabled.then_some(me.app.grid_size);
    let step = match grid { Some(g) => if big { ELEMENT_TRANSLATE_AMOUNT } else { g }, None => if big { ELEMENT_SHIFT_TRANSLATE_AMOUNT } else { ELEMENT_TRANSLATE_AMOUNT } };
    let (dx, dy) = (dir[0] * step, dir[1] * step);
    let els = me.scene.elements_including_deleted().to_vec();
    let sel: Vec<_> = get_selected_elements(&els, &me.app.selected_element_ids, SelectedOpts { include_bound_text_element: true, include_elements_in_frames: true });
    if sel.is_empty() { return; }
    let ids: rustc_hash::FxHashSet<String> = sel.iter().map(|e| e.id.clone()).collect();
    let frame_arrows = super::binding::get_frame_arrow_ids_to_reattach(&sel);
    let moved: Vec<String> = sel.iter().filter(|e| !e.is_binding_element(false) || frame_arrows.contains(&e.id) || !super::binding::is_bound_to_element_not_in(e, &ids)).map(|e| e.id.clone()).collect();
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let simul: rustc_hash::FxHashSet<String> = moved.iter().cloned().collect();
    for id in &moved {
        if frame_arrows.contains(id) { continue; }
        me.scene.mutate_element(id, true, |e| { e.x += dx; e.y += dy; });
        super::binding::update_bound_elements(id, &mut me.scene, &super::binding::UpdateBoundOpts { simultaneously_updated: Some(&simul), changed_elements: &[] }, &hooks);
    }
    super::binding::move_frame_arrows(&frame_arrows, [dx, dy], &mut me.scene, None, &hooks);
    super::frame::remove_arrows_without_end_in_frame(&moved, &mut me.scene);
    me.nudged = true;
    me.commit(None, cx);
}
