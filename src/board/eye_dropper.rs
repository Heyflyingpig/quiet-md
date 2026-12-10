//! The eye dropper, after Excalidraw `components/EyeDropper.tsx`, its
//! openers (`App.tsx` `openEyeDropper`: I and ⇧G for the background, ⇧S for
//! the stroke; the color picker's button, I and held ⌥ (`ColorPicker.tsx`
//! `onEyeDropperToggle`, `keyboardNavHandlers.ts`); the bucket fill's held ⌥,
//! `App.bucketFill.ts` `openTemporaryEyeDropper`) and `LayerUI.tsx`'s
//! `onChange` / `onSelect` @ 3a317b5. While it is open a backdrop over the
//! board (the color picker's popover stays above it, as upstream's z-order)
//! takes the pointer: a preview disc beside the pointer shows the color under
//! it (`positionElementBesideCursor`, 7 apart); held down, the color goes live
//! onto the selection (or the defaults), ⌥ swapping stroke and background;
//! released, it is picked (one undo step) and the dropper closes unless ⌥ is
//! held and it was opened to stay (`keepOpenOnAlt`). Esc cancels.
//!
//! Reading the canvas: upstream takes the pixel from the static canvas
//! (`getImageData`); GPUI can't read the screen, so `render::Painter::sample`
//! draws the elements under the pointer with the vello backend into one
//! device pixel over the canvas color, the same paths and colors the board
//! shows (dark mode included; the pick is mapped back with
//! `removeDarkModeFilter`, as upstream). Not sampled: the grid and the overlay
//! (upstream's grid is on the static canvas). Differs: the pointer is the
//! crosshair (no image cursors in GPUI); the window losing focus doesn't
//! cancel it.

use super::BoardView;
use super::action::BoardAction;
use super::color::{Rgba, remove_dark_mode_filter, rgb_to_hex};
use gpui::*;

/// What a pick does (`EyeDropperProperties.onSelect`).
#[derive(Clone, Copy, Debug)]
pub enum OnSelect {
    /// `openEyeDropper`: the stroke (true) or background; ⌥ picks the other.
    Keys { stroke: bool },
    /// A color picker's own change (its action).
    Picker(fn(String) -> BoardAction),
    /// The bucket fill's color (`actionChangeBucketFillBackgroundColor`).
    Bucket,
}

#[derive(Clone, Debug)]
pub struct EyeDropper {
    pub on_select: OnSelect,
    /// `colorPickerType`: Some(true) the stroke, Some(false) a background, None
    /// the canvas (no live change).
    pub stroke: Option<bool>,
    pub keep_open_on_alt: bool,
    pub swap_preview_on_alt: bool,
    /// The bucket's ⌥: shut when ⌥ comes up.
    pub temporary: bool,
    /// The pointer is down: picks go live.
    pub holding: bool,
    /// The color under the pointer as shown.
    pub shown: Rgba,
}

impl EyeDropper {
    pub fn new(on_select: OnSelect, stroke: Option<bool>, keep_open_on_alt: bool) -> Self {
        EyeDropper { on_select, stroke, keep_open_on_alt, swap_preview_on_alt: matches!(on_select, OnSelect::Keys { .. }), temporary: false, holding: false, shown: Rgba::rgb(255, 255, 255) }
    }
}

/// `getColorToApply`: the shown color as the element's (dark mode undone).
pub(crate) fn to_apply(c: Rgba) -> String { rgb_to_hex(if crate::theme::dark() { remove_dark_mode_filter(c) } else { c }) }

thread_local! {
    /// The boards with one open, for the chrome (drawn while the board is borrowed).
    static OPEN: std::cell::RefCell<rustc_hash::FxHashSet<EntityId>> = Default::default();
}

pub(crate) fn open_for(board: EntityId) -> bool { OPEN.with(|o| o.borrow().contains(&board)) }

fn set(me: &mut BoardView, d: Option<EyeDropper>, cx: &Context<BoardView>) {
    let id = cx.entity_id();
    OPEN.with(|o| { if d.is_some() { o.borrow_mut().insert(id); } else { o.borrow_mut().remove(&id); } });
    me.eye_dropper = d;
}

/// Opens it (another one open is replaced), the preview at the pointer.
pub(crate) fn open(me: &mut BoardView, d: EyeDropper, window: &mut Window, cx: &mut Context<BoardView>) {
    set(me, Some(d), cx);
    let at = me.pointer;
    sample(me, at, window);
    cx.notify();
}

/// `onCancel` (Esc, the picker clicked elsewhere): closed, a live change kept as one step.
pub(crate) fn close(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.eye_dropper.is_some() {
        set(me, None, cx);
        me.end_slider(cx);
        cx.notify();
    }
}

/// `onEyeDropperToggle(force)` of a color picker.
pub(crate) fn toggle(me: &mut BoardView, force: Option<bool>, action: fn(String) -> BoardAction, stroke: Option<bool>, window: &mut Window, cx: &mut Context<BoardView>) {
    match force {
        Some(true) => match &mut me.eye_dropper {
            Some(d) => d.keep_open_on_alt = true,
            None => open(me, EyeDropper::new(OnSelect::Picker(action), stroke, true), window, cx),
        },
        Some(false) => close(me, cx),
        None if me.eye_dropper.is_some() => close(me, cx),
        None => open(me, EyeDropper::new(OnSelect::Picker(action), stroke, false), window, cx),
    }
}

/// ⌥ went down or up: with the bucket on, its eye dropper opens while held
/// (not over one already open); up, the one it opened shuts.
pub(crate) fn bucket_alt(me: &mut BoardView, alt: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    if alt && me.app.active_tool.ty == super::app_state::ToolType::BucketFill && me.eye_dropper.is_none() && me.gesture.is_none() {
        open(me, EyeDropper { temporary: true, ..EyeDropper::new(OnSelect::Bucket, Some(false), true) }, window, cx);
    } else if !alt && me.eye_dropper.as_ref().is_some_and(|d| d.temporary) {
        close(me, cx);
    }
}

/// The color under window point `at`, as the board shows it.
fn sample(me: &mut BoardView, at: Point<Pixels>, window: &mut Window) {
    if me.eye_dropper.is_none() { return; }
    let bg = super::render::color(super::color::color_or_black(&me.app.view_background_color), 1.);
    let c = me.painter.borrow_mut().sample(&me.scene, &me.files, bg, &me.faded, me.view(), at, window);
    if let Some(d) = &mut me.eye_dropper { d.shown = c; }
}

/// The live change while held (`LayerUI`'s `onChange`): the selection's
/// stroke or background (⌥ swapping when `swapPreviewOnAlt`), or the defaults.
fn change(me: &mut BoardView, alt: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(d) = me.eye_dropper.clone() else { return };
    let Some(stroke) = d.stroke else { return };
    let stroke = if alt && d.swap_preview_on_alt { !stroke } else { stroke };
    let c = to_apply(d.shown);
    me.run(if stroke { BoardAction::StrokeColor(c) } else { BoardAction::BackgroundColor(c) }, window, cx);
}

/// `onSelect`: what the opener does with the pick.
fn select(me: &mut BoardView, d: &EyeDropper, alt: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    let c = to_apply(d.shown);
    let a = match d.on_select {
        // `(background && alt) || (stroke && !alt)` picks the stroke
        OnSelect::Keys { stroke } => if stroke != alt { BoardAction::StrokeColor(c) } else { BoardAction::BackgroundColor(c) },
        OnSelect::Picker(f) => f(c),
        OnSelect::Bucket => BoardAction::BucketFillColor(c),
    };
    me.run(a, window, cx);
}

fn down(me: &mut BoardView, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<BoardView>) {
    cx.stop_propagation();
    let Some(d) = &mut me.eye_dropper else { return };
    d.holding = true;
    me.pointer = ev.position;
    // the live changes and the pick become one undo step (`end_slider`)
    me.begin_slider();
    sample(me, ev.position, window);
    change(me, ev.modifiers.alt, window, cx);
}

fn moved(me: &mut BoardView, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<BoardView>) {
    me.pointer = ev.position;
    sample(me, ev.position, window);
    if me.eye_dropper.as_ref().is_some_and(|d| d.holding) && ev.pressed_button == Some(MouseButton::Left) {
        change(me, ev.modifiers.alt, window, cx);
    } else {
        // the preview alone: the chrome stays as it was
        me.chrome_quiet.set(true);
        cx.notify();
        super::canvas::end_quiet(cx);
    }
}

fn up(me: &mut BoardView, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<BoardView>) {
    cx.stop_propagation();
    let Some(mut d) = me.eye_dropper.clone() else { return };
    if !d.holding { return; }
    d.holding = false;
    me.pointer = ev.position;
    sample(me, ev.position, window);
    let Some(d2) = me.eye_dropper.clone() else { return };
    let alt = ev.modifiers.alt;
    if d.keep_open_on_alt && alt { if let Some(e) = &mut me.eye_dropper { e.holding = false; } } else { set(me, None, cx); }
    select(me, &EyeDropper { holding: false, ..d2 }, alt, window, cx);
    me.end_slider(cx);
    me.focus(window, cx);
    cx.notify();
}

/// `positionAxis`: beside the pointer, flipped to the other side when it
/// wouldn't fit, kept inside.
fn beside(at: f32, size: f32, room: f32, gap: f32) -> f32 {
    let p = if at + gap + size > room { at - gap - size } else { at + gap };
    p.clamp(0., (room - size).max(0.))
}

/// The backdrop (`.excalidraw-eye-dropper-backdrop`) and the preview disc
/// (`.excalidraw-eye-dropper-preview`: 2rem, round, a 1px edge light on dark
/// colors, `2px 2px 0 #4949497c`).
pub(crate) fn render(me: &BoardView, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let d = me.eye_dropper.as_ref()?;
    let b = me.bounds.get();
    let (at, size) = (me.pointer - b.origin, 32.);
    let (x, y) = (beside(f32::from(at.x), size, f32::from(b.size.width), 7.), beside(f32::from(at.y), size, f32::from(b.size.height), 7.));
    let c = d.shown;
    let dark = (c.r as f64 * 299. + c.g as f64 * 587. + c.b as f64 * 114.) / 1000. < 160.;
    let fill = gpui::Rgba { r: c.r as f32 / 255., g: c.g as f32 / 255., b: c.b as f32 / 255., a: 1. };
    let disc = div().absolute().left(px(x)).top(px(y)).size(px(size)).rounded_full().bg(fill).border_1()
        .border_color(if dark { gpui::white() } else { Hsla::from(rgb(0x222222)) })
        .shadow(vec![BoxShadow { color: Hsla::from(gpui::Rgba { r: 0x49 as f32 / 255., g: 0x49 as f32 / 255., b: 0x49 as f32 / 255., a: 0x7c as f32 / 255. }), offset: point(px(2.), px(2.)), blur_radius: px(0.), spread_radius: px(0.), inset: false }]);
    let view = cx.entity().downgrade();
    // every move, wherever the pointer is (as `capture_layer`)
    let listen = canvas(|_, _, _| {}, move |_, _, window, _| {
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble { let _ = view.update(cx, |me, cx| moved(me, ev, window, cx)); }
        });
    }).absolute().size_full();
    Some(div().id("board-eye-dropper").absolute().inset_0().occlude().cursor(CursorStyle::Crosshair)
        .on_mouse_down(MouseButton::Left, cx.listener(down))
        .on_mouse_up(MouseButton::Left, cx.listener(up))
        .on_mouse_up_out(MouseButton::Left, cx.listener(up))
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(listen).child(disc).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn the_preview_flips_and_stays_inside() {
        assert_eq!(beside(100., 32., 800., 7.), 107.);
        // no room on the right: to the left of the pointer
        assert_eq!(beside(780., 32., 800., 7.), 741.);
        // no room either side: kept inside
        assert_eq!(beside(10., 32., 30., 7.), 0.);
    }
}
