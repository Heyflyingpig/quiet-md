//! 画板的界面外壳, after Excalidraw's `LayerUI.tsx` @ 3a317b5: the main menu
//! (top left, `MainMenu`), the tool bar (top center, `Toolbar.tsx`; its
//! `HintViewer` line, off unless 显示提示, is drawn by the board view:
//! `hints`), the styles panel (left,
//! `SelectedShapeActions`), the footer (zoom, undo / redo, help), the stats
//! panel (top right, `Stats`), the context menu and the help dialog; zen mode
//! (⌥Z) leaves the tool bar, the zoom level and its way out, view mode (⌥R)
//! the zoom and its way out (top right; upstream's desktop has none). Upstream decides what each piece contains, when
//! it shows and in what order; the looks are the app's design system
//! (`crate::design`, docs/design/DESIGN_SYSTEM.md): every floating piece is a
//! `Toolbar` or a `Popover` (the popover's face and edge), tools and options
//! `Toggle`s, actions ghost or outline `Button`s, the icons Nucleo's
//! (`assets/icons/`), but for the style options' pictures of what they draw
//! (fill, stroke, sloppiness, arrowheads …), which stay upstream's
//! (`assets/icons/excalidraw/`). The canvas itself keeps upstream's look
//! (`style.rs`). Differs: no collaboration, AI, socials,
//! minimap, compact or mobile layouts (the library's sidebar is `board::library`, beside find on canvas); the main menu adds 退出,
//! and the top left keeps room for the window's traffic lights. Everything here
//! only reads `BoardView` and dispatches `BoardAction`s / `set_tool`.
//!
//! The keyboard (docs/design/FOCUS.md): Tab walks the chrome's controls (the
//! tools are one stop, the arrows move among them and pick, as upstream's
//! radio buttons), the menus are `Popover::keyboard` menus, the help and the
//! clear-canvas confirmation trap the focus (`Dialog::keys`), and Esc on a
//! control closes the open popup, else goes back to the board. The board's
//! own keys give way meanwhile (`keys::bind_keys`).

pub(crate) mod charts;
pub(crate) mod color_picker;
pub mod colors;
mod context_menu;
mod controls;
pub(crate) mod convert;
pub(crate) mod export;
mod help;
pub(crate) mod hints;
mod menu;
pub(crate) mod mermaid;
pub(crate) mod palette;
mod properties;
pub(crate) mod stats;
pub mod style;
pub(crate) mod tip;
mod toolbar;
pub(crate) mod unlock;
mod welcome;


use super::BoardView;
use crate::design;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// The chrome's open popup (upstream `appState.openPopup` / `openMenu`; one
/// at a time).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pop { Stroke, Background, StartArrowhead, EndArrowhead, Font, ExtraTools, MainMenu, CanvasBackground, ClearCanvas, Preferences,
    /// The library's … menu and its 移除 / 重置库 confirmation (`board::library`).
    LibraryMenu, LibraryRemove }

thread_local! {
    /// Chrome-only state, per board view: which popup is open.
    static POP: RefCell<HashMap<EntityId, Pop>> = RefCell::default();
}

pub(crate) fn pop(cx: &Context<BoardView>) -> Option<Pop> { pop_of(cx.entity_id()) }
/// The popup open on `board` (for scripted checks).
#[cfg(feature = "devtools")]
pub(crate) fn pop_of_board(board: &Entity<BoardView>, _: &App) -> Option<Pop> { pop_of(board.entity_id()) }
fn pop_of(board: EntityId) -> Option<Pop> { POP.with(|p| p.borrow().get(&board).copied()) }

pub(crate) fn set_pop(p: Option<Pop>, cx: &mut Context<BoardView>) {
    let id = cx.entity_id();
    POP.with(|m| match p { Some(p) => { m.borrow_mut().insert(id, p); } None => { m.borrow_mut().remove(&id); } });
    color_picker::popup_changed(p, cx);
    properties::font_popup_changed(p == Some(Pop::Font), cx);
    cx.notify();
}

/// The chrome as its own view, so GPUI keeps its layout and paint from the
/// last frame (`AnyView::cached`) while only the drawing changes: on a
/// pointer move that hovers or drags the selection (`BoardView::chrome_quiet`)
/// with the app state and the selected elements as they were (moves aside:
/// `BoardView::scope_unchanged`), it isn't told to redraw; every other
/// change to the board redraws it.
pub(crate) struct ChromeView {
    board: WeakEntity<BoardView>,
    /// The selection scope and app state it last redrew for.
    seen: Option<(super::ScopeStamp, super::app_state::AppState)>,
    /// Where the keys go while the help or a confirmation (clear canvas, the library's) is open.
    dialog: design::DialogFocus,
    _watch: Subscription,
}

impl ChromeView {
    pub(crate) fn new(board: &Entity<BoardView>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(board, |me, board, cx| {
            let b = board.read(cx);
            let quiet = b.chrome_quiet.replace(false);
            // (the stats panel shows where things are: any change redraws it)
            let same = me.seen.as_ref().is_some_and(|(s, a)| *a == b.app && b.scope_unchanged(s) && !(b.app.stats.open && s.content != b.scene.content_nonce()));
            if quiet && same { return; }
            if !same { me.seen = Some((b.scope_stamp(), b.app.clone())); }
            cx.notify();
        });
        ChromeView { board: board.downgrade(), seen: None, dialog: design::DialogFocus::new(cx), _watch: watch }
    }
}

impl Render for ChromeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(board) = self.board.upgrade() else { return div().into_any_element() };
        let open = board.read(cx).help_open() || matches!(pop_of(board.entity_id()), Some(Pop::ClearCanvas | Pop::LibraryRemove));
        self.dialog.sync(open, window, cx);
        let dialog = &self.dialog;
        board.update(cx, |me, cx| render(me, dialog, window, cx).into_any_element())
    }
}

pub(crate) fn render(me: &BoardView, dialog: &design::DialogFocus, window: &mut Window, cx: &mut Context<BoardView>) -> impl IntoElement {
    let panel = properties::render(me, window, cx);
    if panel.is_none() && matches!(pop(cx), Some(Pop::Stroke | Pop::Background | Pop::StartArrowhead | Pop::EndArrowhead | Pop::Font)) { set_pop(None, cx); }
    div().absolute().top_0().left_0().size_full().font_family(crate::theme::ui_family()).text_size(px(design::geo().text)).text_color(design::color::foreground())
        // Esc on a control (the board's own Esc gives way to it): the open popup closes, else the keys go back to the board
        .on_key_down(cx.listener(|me, ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key != "escape" || ev.keystroke.modifiers.modified() { return; }
            cx.stop_propagation();
            if pop(cx).is_some() { set_pop(None, cx); } else { me.focus(window, cx); }
        }))
        .child(menu::main_menu(me, window, cx))
        .children(toolbar::render(me, crate::theme::compact(f32::from(window.viewport_size().width)), cx))
        .when_some(panel, |d, p| d.child(p))
        // the sidebar's trigger, top right over the stats (`DefaultSidebarTriggerTunnel`)
        .children(crate::board::library::trigger(me, cx))
        .children(stats::render(me, window, cx))
        // after the top bar in the Tab order, as upstream's `WelcomeScreenCenterTunnel` in `LayerUI`
        .when_some(welcome::render(me, cx), |d, w| d.child(w))
        .child(controls::footer(me, cx))
        .when(me.scrolled_outside && me.text.is_none(), |d| d.child(controls::scroll_back(cx)))
        .when_some(context_menu::render(me, window, cx), |d, m| d.child(m))
        .when(me.help_open(), |d| d.child(help::render(dialog, window, cx)))
        .when(pop(cx) == Some(Pop::ClearCanvas), |d| d.child(help::clear_canvas(dialog, window, cx)))
        .when(pop(cx) == Some(Pop::LibraryRemove), |d| { let dl = crate::board::library::confirm_remove(me, dialog, cx); d.child(help::modal("board-lib-remove-dialog", dl, false, |_, cx| set_pop(None, cx), cx)) })
}

// ---------------------------------------------------------------------------
// shared pieces
// ---------------------------------------------------------------------------

/// For scripted checks (`board-state`): the tool, the popup, the dialogs and
/// menus open, and where the keys are (the board itself, or the key contexts
/// of what has them).
#[cfg(feature = "devtools")]
pub(crate) fn devtools_state(board: &Entity<BoardView>, window: &Window, cx: &App) -> String {
    let b = board.read(cx);
    let keys = if b.focus.is_focused(window) { "board".to_string() } else { window.context_stack().iter().map(|c| format!("{c:?}")).collect::<Vec<_>>().join(">") };
    format!("tool={:?} pop={:?} help={} menu={} opacity={} stroke={} background={} ring={} convert={} keys={keys}", b.tool(), pop_of(board.entity_id()), b.help_open(), b.context_menu().is_some(),
        b.app.current_item_opacity, b.app.current_item_stroke_color, b.app.current_item_background_color, design::focus::visible(), b.convert.is_some())
}

/// Presses on the chrome don't reach the canvas.
pub(crate) fn eat<E: InteractiveElement>(e: E) -> E {
    e.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

/// A floating bar (the tool bar, the corners' buttons): `design::Toolbar`, the popover's face and
/// edge, 40 tall.
pub(crate) fn bar(id: impl Into<ElementId>) -> design::Toolbar { eat(design::Toolbar::new(id)) }

/// A floating panel (the styles, a picker): `design::Popover`'s face and edge.
pub(crate) fn panel(id: impl Into<ElementId>) -> design::Popover { eat(design::Popover::new(id)) }

/// An upstream picture of what a style option draws (`assets/icons/excalidraw/`).
pub(crate) fn picture(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/excalidraw/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// A toolbar item's shortcut letter in its bottom right corner (upstream's
/// `.ToolIcon__keybinding`): 10pt `muted-foreground`.
pub(crate) fn keybinding(k: impl Into<SharedString>) -> Div {
    div().absolute().right(px(3.)).bottom(px(1.)).text_size(px(10.)).line_height(px(10.)).text_color(design::color::muted_foreground()).child(k.into())
}

/// Upstream's `ButtonSeparator` between a panel's groups (`.buttonList` gaps): the toolbar's rule
/// (`ButtonGroupSeparator`), 16 high, 8 either side.
pub(crate) fn rule() -> design::ButtonGroupSeparator { design::ButtonGroupSeparator::new().h(px(16.)).self_center().my(px(0.)).mx(px(design::geo().panel_gap)) }

/// A keyboard menu's `close` (`Popover::keyboard`): the board's popup shuts.
pub(crate) fn close_pop(cx: &Context<BoardView>) -> impl Fn(&mut Window, &mut App) + 'static {
    let board = cx.entity().downgrade();
    move |_, cx| { let _ = board.update(cx, |_, cx| set_pop(None, cx)); }
}

/// A panel's section title (`text-xs`, `muted-foreground`), `label_gap` above its controls.
pub(crate) fn legend(t: &'static str) -> Div {
    let g = design::geo();
    div().mb(px(g.label_gap)).text_size(px(g.text_xs)).line_height(px(design::text::XS_LINE)).text_color(design::color::muted_foreground()).child(t)
}

/// The key names upstream's `getShortcutKey` writes ("Cmd+Shift+Z").
pub(crate) fn shortcut(s: &str) -> String {
    use crate::settings::tr;
    let mac = cfg!(target_os = "macos");
    s.split('+').map(|k| match k {
        "CtrlOrCmd" => if mac { "Cmd" } else { "Ctrl" },
        "Alt" => if mac { "Option" } else { "Alt" },
        "Enter" => tr("回车键", "Enter"),
        "Space" => tr("空格", "Space"),
        k => k,
    }).collect::<Vec<_>>().join("+")
}
