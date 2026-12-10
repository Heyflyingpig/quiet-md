//! The welcome screen, after Excalidraw `welcome-screen/WelcomeScreen.tsx`,
//! `WelcomeScreen.Center.tsx` and `WelcomeScreen.Hints.tsx` @ 3a317b5: on a
//! board that never had an element (`renderWelcomeScreen`: no elements, the
//! deleted counted; the selection tool), a column in the middle with
//! upstream's default heading, its tool bar hint and the help entry (帮助,
//! ?), all click-through but the entry. Looks: ours (`muted-foreground`
//! text, a ghost `Button` and a `design::Kbd`), no logo, no hand-drawn
//! arrows to the menu, tool bar and help (their words go in the column).
//! Differs: no 打开 (loading a file is P5's) or collaboration / Excalidraw+
//! entries, nothing over the network.

use super::*;
use crate::board::action::Tool;
use crate::design::{Button, ButtonSize, Kbd};
use crate::settings::tr;

pub(crate) fn render(me: &BoardView, cx: &mut Context<BoardView>) -> Option<Div> {
    // (not in zen or view mode: `LayerUI`'s `renderWelcomeScreen`)
    let show = me.elements().is_empty() && me.tool() == Tool::Selection && me.text.is_none() && !me.app.zen_mode_enabled && !me.app.view_mode_enabled;
    if !show { return None; }
    let g = design::geo();
    let muted = design::color::muted_foreground();
    let help = div().flex().items_center().gap(px(8.))
        .child(Button::ghost("board-welcome-help").sized(ButtonSize::Sm).icon("circle-question").label(tr("帮助", "Help"))
            .on_click(cx.listener(|me, _, _, cx| me.set_help_open(true, cx))))
        .child(Kbd::new("?"));
    Some(div().absolute().top(px(style::PADDING)).bottom(px(style::PADDING)).left(px(style::PADDING)).right(px(style::PADDING))
        .flex().flex_col().items_center().justify_center().gap(px(16.))
        .child(div().text_size(px(18.)).text_color(muted).child(tr("图，化繁为简。", "Diagrams. Made. Simple.")))
        .child(div().text_size(px(g.text_xs)).line_height(px(design::text::XS_LINE)).text_color(muted).child(tr("选择工具并开始绘图！", "Pick a tool & Start drawing!")))
        .child(help))
}
