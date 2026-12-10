//! The shape-switch popup, after Excalidraw `ConvertElementTypePopup.tsx`,
//! `actionToggleShapeSwitch.tsx` and App.tsx's Tab branch of `onKeyDown`
//! @ 3a317b5. Tab on the board (or on the popup) with shapes, lines or
//! arrows selected opens it; open, Tab and ⇧Tab switch the selection to the
//! next / previous type of its family (core `convert_element_types`), as do
//! its buttons. Esc, a press on the canvas, an empty selection or one of
//! another family close it. It hangs 8 left of and 18 × zoom under the
//! bottom left of the selection, moving with the view, inside the board.
//! Looks: a `design::Toolbar` holding one `ToggleGroup` (the current type
//! pressed) with the tool bar's icons for the shapes and the line and
//! upstream's arrow-type pictures (the properties panel's) for the arrows,
//! where upstream draws an island of icon buttons. The keyboard: the group
//! is one tab stop whose arrows switch the type, as the tool bar's; Tab
//! keeps cycling the type while the popup is open, as upstream.
//! Differs: Tab with nothing to switch walks the focus on (upstream keeps
//! it on the canvas), so the chrome stays reachable (docs/design/FOCUS.md).

use super::*;
use super::tip::ExTip;
use crate::board::action::{BoardAction, Tool};
use crate::board::actions::{ConversionCache, ConversionType, ConvertibleType, conversion_panel, get_conversion_type_from_elements};
use crate::design::{Toggle, ToggleGroup};
use crate::settings::tr;

const GAP_HORIZONTAL: f32 = 8.;
const GAP_VERTICAL: f32 = 10.;

/// The open popup: the family it opened for (`elementsCategoryRef`) and the
/// conversion caches, which live as long as it is open.
pub(crate) struct Open { kind: ConversionType, pub(crate) cache: ConversionCache }

/// The `useEffect`s: closes when the selection is gone or changed family,
/// else records what the caches don't have yet.
fn sync(me: &mut BoardView) {
    let Some(open) = &me.convert else { return };
    let kind = open.kind;
    let sel = me.selected_elements();
    if get_conversion_type_from_elements(&sel) != Some(kind) { me.convert = None; return; }
    let mut cache = std::mem::take(&mut me.convert.as_mut().unwrap().cache);
    cache.remember(&me.selected_elements(), &me.scene);
    me.convert.as_mut().unwrap().cache = cache;
}

/// Tab / ⇧Tab on the board or the popup: switches the type while open, then
/// opens it for a selection that has a family. False (the key goes on) when
/// there is nothing to switch.
pub(crate) fn tab(me: &mut BoardView, back: bool, window: &mut Window, cx: &mut Context<BoardView>) -> bool {
    let kind = get_conversion_type_from_elements(&me.selected_elements());
    let was_open = me.convert.is_some();
    if was_open {
        me.run(BoardAction::SwitchShape(None, back), window, cx);
    }
    if let Some(kind) = kind.filter(|_| me.convert.is_none()) {
        let mut cache = ConversionCache::default();
        cache.remember(&me.selected_elements(), &me.scene);
        me.convert = Some(Open { kind, cache });
        cx.notify();
    }
    was_open || kind.is_some()
}

/// Closes it (Esc, a press on the canvas).
pub(crate) fn close(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.convert.take().is_some() { cx.notify(); }
}

/// Whether the keys are in the popup.
pub(crate) fn has_keys(window: &Window) -> bool { window.context_stack().iter().any(|c| c.contains("BoardConvert")) }

fn label(t: ConvertibleType) -> &'static str {
    match t {
        ConvertibleType::Rectangle => tr("矩形", "Rectangle"),
        ConvertibleType::Diamond => tr("菱形", "Diamond"),
        ConvertibleType::Ellipse => tr("椭圆", "Ellipse"),
        ConvertibleType::Line => tr("线条", "Line"),
        ConvertibleType::SharpArrow => tr("直箭头", "Sharp arrow"),
        ConvertibleType::CurvedArrow => tr("曲线箭头", "Curved arrow"),
        ConvertibleType::ElbowArrow => tr("拐角箭头", "Elbow arrow"),
    }
}

fn button(t: ConvertibleType, on: bool, cx: &Context<BoardView>) -> Toggle {
    let b = Toggle::new(SharedString::from(format!("board-convert-{}", t.as_str()))).pressed(on).ex_tip(label(t), None);
    let b = match t {
        ConvertibleType::Rectangle => b.icon(super::toolbar::tool_icon_name(Tool::Rectangle)),
        ConvertibleType::Diamond => b.icon(super::toolbar::tool_icon_name(Tool::Diamond)),
        ConvertibleType::Ellipse => b.icon(super::toolbar::tool_icon_name(Tool::Ellipse)),
        ConvertibleType::Line => b.icon(super::toolbar::tool_icon_name(Tool::Line)),
        ConvertibleType::SharpArrow => b.child(picture("arrow-sharp", 16., design::color::foreground())),
        ConvertibleType::CurvedArrow => b.child(picture("arrow-round", 16., design::color::foreground())),
        ConvertibleType::ElbowArrow => b.child(picture("arrow-elbow", 16., design::color::foreground())),
    };
    // picking the type it is already does nothing
    b.on_click(cx.listener(move |me, _, window, cx| if !on { me.run(BoardAction::SwitchShape(Some(t), false), window, cx) }))
}

pub(crate) fn render(me: &mut BoardView, cx: &mut Context<BoardView>) -> Option<Div> {
    sync(me);
    me.convert.as_ref()?;
    let p = conversion_panel(&me.selected_elements(), &me.scene)?;
    let (at, o, zoom) = (me.view().to_screen(p.anchor), me.bounds.get().origin, me.app.zoom as f32);
    let types = p.types.clone();
    let board = cx.entity().downgrade();
    let group = ToggleGroup::new("board-convert-types").children(p.types.iter().map(|&t| button(t, p.current == Some(t), cx)))
        .on_move(move |i, window, cx| {
            let t = types[i];
            let _ = board.update(cx, |me, cx| me.run(BoardAction::SwitchShape(Some(t), false), window, cx));
        });
    // Esc on its buttons closes it, the keys back on the board
    let b = bar("board-convert").key_context("BoardConvert").child(group)
        .on_key_down(cx.listener(|me, ev: &KeyDownEvent, window, cx| if ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified() { cx.stop_propagation(); close(me, cx); me.focus(window, cx); }));
    Some(div().absolute().left(at.x - o.x - px(GAP_HORIZONTAL)).top(at.y - o.y + px((GAP_VERTICAL + 8.) * zoom)).child(b))
}
