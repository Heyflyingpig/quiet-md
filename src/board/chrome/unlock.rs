//! The unlock popup, after Excalidraw `UnlockPopup.tsx` / `UnlockPopup.scss`
//! @ 3a317b5: a click on a locked element (App.tsx's pointer up, setting
//! `activeLockedId` to it or its outermost group) floats a button 12 px over
//! the top left of its bounds; clicked, it selects those elements and unlocks
//! them (`actions::action_unlock_popup`). Looks: a one-button
//! `design::Toolbar` with a ghost `Button` and the open lock (Nucleo's, as
//! board-parity.md asks; the tool lock's), tooltip 解除锁定, where upstream draws an island around its
//! filled lock. It moves with the view, inside the board.

use super::*;
use super::tip::ExTip;
use crate::board::actions::{action_unlock_popup, unlock_popup_elements};
use crate::board::bounds::get_common_bounds;
use crate::design::toolbar::TOOLBAR_H;
use crate::design::{Button, ButtonSize};
use crate::settings::tr;

pub(crate) fn render(me: &BoardView, cx: &mut Context<BoardView>) -> Option<Div> {
    let id = me.app.active_locked_id.clone()?;
    let els = unlock_popup_elements(me.elements(), &id);
    if els.is_empty() { return None; }
    let [x, y, ..] = get_common_bounds(els.iter().copied(), &me.scene);
    let (p, o) = (me.view().to_screen([x, y]), me.bounds.get().origin);
    let b = bar("board-unlock-bar").child(Button::ghost("board-unlock").sized(ButtonSize::Sm).icon("lock-open").ex_tip(tr("解除锁定", "Unlock"), None)
        .on_click(cx.listener(move |me, _, _, cx| { let r = action_unlock_popup(me.elements(), &me.app, &id); me.apply(r, cx); })));
    Some(div().absolute().left(p.x - o.x).top(p.y - o.y - px(12. + TOOLBAR_H)).child(b))
}
