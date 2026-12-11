//! The footer, after Excalidraw `footer/Footer.tsx`, `Actions.tsx`
//! (`ZoomActions`, `UndoRedoActions`) and `HelpButton.tsx` @ 3a317b5: bottom
//! left, 16 in, the zoom bar (zoom out, the zoom level, zoom in) and the
//! undo / redo bar 8 to its right; bottom right the help button. Looks: each a
//! `design::Toolbar` of ghost sm `Button`s (Nucleo's icons; the level 56 wide),
//! those that can't act now disabled, help `selected` while its dialog is
//! open. Differs: no minimap toggle or zen-mode exit.
//!
//! Between them, while no element is on screen (`scrolledOutside`), the
//! 滚动回到内容 button (`LayerUI.tsx`'s `.scroll-back-to-content`, a
//! labelled ghost button on its own bar here).

use super::*;
use super::tip::ExTip;
use crate::board::action::BoardAction;
use crate::design::{Button, ButtonSize};
use crate::settings::tr;

pub(crate) fn footer(me: &BoardView, cx: &mut Context<BoardView>) -> impl IntoElement {
    let pct = format!("{}%", (me.viewport().zoom * 100.).round() as i64);
    let run = |a: BoardAction| cx.listener(move |me: &mut BoardView, _: &ClickEvent, window, cx| me.run(a.clone(), window, cx));
    let btn = |id: &'static str| Button::ghost(id).sized(ButtonSize::Sm);
    let (zen, view) = (me.app.zen_mode_enabled, me.app.view_mode_enabled);
    // zen mode keeps only the zoom level (`.zen-mode .zoom-actions`), view mode has no undo / redo
    let zoom = bar("board-zoom")
        .when(!zen, |d| d.child(btn("board-zoom-out").icon("minus").ex_tip_up(tr("缩小", "Zoom out"), Some(&shortcut("CtrlOrCmd+-"))).on_click(run(BoardAction::ZoomOut))))
        .child(btn("board-zoom-reset").label(pct).w(px(56.)).ex_tip_up(tr("重置缩放", "Reset zoom"), None).on_click(run(BoardAction::ResetZoom)))
        .when(!zen, |d| d.child(btn("board-zoom-in").icon("plus").ex_tip_up(tr("放大", "Zoom in"), Some(&shortcut("CtrlOrCmd++"))).on_click(run(BoardAction::ZoomIn))));
    let (u, r) = (me.can_undo(), me.can_redo());
    let undo = bar("board-history")
        .child(btn("board-undo").icon("arrow-undo").disabled(!u).when(u, |d| d.ex_tip_up(tr("撤销", "Undo"), Some(&shortcut("CtrlOrCmd+Z"))).on_click(run(BoardAction::Undo))))
        .child(btn("board-redo").icon("arrow-redo").disabled(!r).when(r, |d| d.ex_tip_up(tr("重做", "Redo"), Some(&shortcut("CtrlOrCmd+Shift+Z"))).on_click(run(BoardAction::Redo))));
    let open = me.help_open();
    let help = bar("board-help-bar").child(btn("board-help").icon("circle-question").has_popup().selected(open)
        // no tooltip over the open dialog
        .when(!open, |d| d.ex_tip_up(tr("帮助", "Help"), Some("?")))
        .on_click(cx.listener(|me, _, _, cx| { let open = !me.help_open(); me.set_help_open(open, cx) })));
    // In an agent's panel, elements selected: 问 Codex beside help (`crate::agent_panel`; the desktop has none)
    let ask = (crate::agent_panel::available() && !zen && !me.app_state().selected_element_ids.is_empty()).then(|| bar("board-ask-bar")
        .child(crate::agent_panel::ask_button("board-ask", crate::agent_panel::host_name()).on_click(cx.listener(|me, _, _, cx| { let items = ask_items(me); if !items.is_empty() { cx.emit(crate::board::BoardEvent::Ask(items)); } }))));
    // `ExitZenModeButton`: bottom right, where help was (`Footer.tsx`)
    let exit_zen = Button::outline("board-exit-zen").sized(ButtonSize::Sm).label(tr("退出禅模式", "Exit zen mode")).on_click(run(BoardAction::ToggleZenMode));
    div().absolute().left(px(style::PADDING)).right(px(style::PADDING)).bottom(px(style::PADDING)).flex().items_center().gap(px(8.))
        .child(zoom).when(!zen && !view, |d| d.child(undo)).child(div().flex_1()).when_some(ask, |d, a| d.child(a)).map(|d| if zen { d.child(div().relative().children(crate::devtools::anchor_probe("board-exit-zen")).child(exit_zen)) } else { d.child(help) })
}

/// `.scroll-back-to-content`: bottom center, in line with the footer's bars.
pub(crate) fn scroll_back(cx: &mut Context<BoardView>) -> impl IntoElement {
    let b = bar("board-scroll-back-bar").child(Button::ghost("board-scroll-back").sized(ButtonSize::Sm).label(tr("滚动回到内容", "Scroll back to content"))
        .on_click(cx.listener(|me, _, _, cx| me.scroll_back_to_content(cx))));
    div().absolute().left_0().right_0().bottom(px(style::PADDING)).flex().justify_center().child(b)
}

/// The selection as 问 Codex quotes it: each element's kind and id, and its words (a text's, the
/// label bound to a shape or an arrow, a frame's name).
pub(crate) fn ask_items(me: &BoardView) -> Vec<crate::agent_panel::BoardItem> {
    use crate::board::selection::{get_selected_elements, SelectedOpts};
    let elements = me.elements();
    get_selected_elements(elements, &me.app_state().selected_element_ids, SelectedOpts::default()).into_iter().map(|e| {
        let label = || e.bound_elements.iter().flatten().filter_map(|b| me.scene.get_element(&b.id)).find(|x| !x.is_deleted && x.is_text()).and_then(|x| x.text()).map(|t| t.text.clone());
        let text = e.text().map(|t| t.text.clone()).or_else(|| e.frame_name().map(str::to_string)).or_else(label).unwrap_or_default();
        crate::agent_panel::BoardItem { id: e.id.clone(), kind: e.ty().as_str().to_string(), text }
    }).collect()
}
