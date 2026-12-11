//! The color picker, after Excalidraw `components/ColorPicker/*`
//! (`ColorPicker.tsx`, `TopPicks.tsx`, `Picker.tsx`, `PickerColorList.tsx`,
//! `ShadeList.tsx`, `ColorInput.tsx`, `ColorPicker.scss`) and
//! `PropertiesPopover.tsx` @ 3a317b5: the five top picks, a separator and the
//! active-color trigger; the trigger opens a picker beside the panel: "Colors"
//! (the 5×3 palette at the active shade), "Shades" (the hue's five) and the
//! hex input. Swatches show the color as the canvas draws it (dark mode
//! mapped), with their hotkey labels; above them the scene's most used custom
//! colors (1–5). Looks: `design::Swatch`es (the current one ringed), the
//! picker a `design::Popover` with `text-xs` headings, the hex input a small
//! `design::Field`, its error under it (`ColorInput.tsx`).
//!
//! The keyboard (`keyboardNavHandlers.ts`): the picker takes the keys when it
//! opens (`key_context("ColorPicker")`, the board's own keys give way) and
//! hands them back when it shuts (`focus::took`). Tab / ⇧Tab go round its
//! sections (custom, colors, shades, hex), the arrows move in one (wrapping,
//! 5 a row) and pick at once, as upstream; the palette's q…b at the active
//! shade, ⇧1–5 the shades, 1–5 the custom colors; Esc shuts it. The swatch
//! picked has the focus (ringed when the keys moved it). Top picks
//! (`TopPicks.tsx`, `colorTopPicksDnD.ts`, `TopPicksTip.tsx`): a color dragged
//! from the picker or its trigger onto a pick replaces it (one already there
//! can't be dropped), a pick dragged onto another moves there; the strip's
//! right-click menu and the picker's tip reset them. Kept per device in the
//! preferences (upstream: the browser's `appState.colorTopPicks`).
//! The eye dropper (`eye_dropper.rs`): the button beside the hex input, I,
//! and ⌥ held while the picker has the keys. Differs: a drop lands on the
//! pick under the pointer, not the nearest; the canvas background's picker
//! (inside the main menu) is reached by the pointer only.

use super::*;
use super::colors;
use super::tip::ExTip;
use crate::board::action::BoardAction;
use crate::design::{self, Field, FieldSize, Swatch};
use crate::board::utils::is_transparent;
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;

thread_local! {
    /// The color triggers' window bounds at the last layout.
    static TRIGGER: RefCell<HashMap<(EntityId, Pop), Bounds<Pixels>>> = RefCell::default();
    /// The open picker's hex field.
    static HEX: RefCell<HashMap<EntityId, (Pop, Entity<TextField>, Subscription)>> = RefCell::default();
    /// The open picker, for its hotkeys: which one, its custom colors (taken
    /// when it opened, like upstream's `useState`), the current color, the
    /// active shade and the action.
    static OPEN: RefCell<HashMap<EntityId, Open>> = RefCell::default();
    /// The open picker's keyboard: its own handle, its swatches', the section the keys are in.
    static KEYS: RefCell<HashMap<EntityId, Keys>> = RefCell::default();
    /// The top picks' right-click menu: whose and where.
    static PICKS_MENU: RefCell<HashMap<EntityId, (&'static str, Point<Pixels>)>> = RefCell::default();
}

/// `activeColorPickerSectionAtom`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Section { Custom, Base, Shades, Hex }

struct Keys { p: Pop, root: FocusHandle, base: Vec<FocusHandle>, shades: Vec<FocusHandle>, custom: Vec<FocusHandle>, section: Option<Section> }

fn section(id: EntityId) -> Option<Section> { KEYS.with(|k| k.borrow().get(&id).and_then(|k| k.section)) }
fn set_section(id: EntityId, s: Section) { KEYS.with(|k| if let Some(k) = k.borrow_mut().get_mut(&id) { k.section = Some(s) }); }

#[derive(Clone)]
struct Open { p: Pop, customs: Vec<String>, current: Option<String>, shade: usize, action: fn(String) -> BoardAction }

/// `isCustomColor`: not one of the palette's values.
fn is_custom(c: &str) -> bool { !(c == colors::TRANSPARENT || c == colors::BLACK || c == colors::WHITE || colors::HUES.iter().any(|(_, s)| s.contains(&c))) }

/// `getMostUsedCustomColors`: the five most used custom stroke / background
/// colors in the scene.
fn most_used_custom(elements: &[crate::board::types::Element], p: Pop) -> Vec<String> {
    let mut counts: Vec<(String, usize)> = vec![];
    for e in elements.iter().filter(|e| !e.is_deleted) {
        let c = if p == Pop::Stroke { &e.stroke_color } else { &e.background_color };
        if is_transparent(c) || !is_custom(c) { continue; }
        match counts.iter_mut().find(|(x, _)| x == c) { Some(n) => n.1 += 1, None => counts.push((c.clone(), 1)) }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    counts.into_iter().take(5).map(|c| c.0).collect()
}

/// `colorPickerKeyNavHandler`'s hotkeys while a picker is open (and its hex
/// field isn't focused). True if the key was the picker's.
pub(crate) fn hotkey(me: &mut BoardView, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<BoardView>) -> bool {
    let Some(p) = pop(cx).filter(|p| matches!(p, Pop::Stroke | Pop::Background)) else { return false };
    let Some(o) = OPEN.with(|m| m.borrow().get(&cx.entity_id()).cloned()).filter(|o| o.p == p) else { return false };
    if hex_focused(window, cx) { return false; }
    let m = &ev.keystroke.modifiers;
    if m.platform || m.control || m.alt { return false; }
    let Some((c, s)) = hotkey_pick(&o, ev) else { return false };
    set_section(cx.entity_id(), s);
    me.run((o.action)(c), window, cx);
    true
}

/// `hotkeyHandler`: the color a key picks and the section it moves to.
fn hotkey_pick(o: &Open, ev: &KeyDownEvent) -> Option<(String, Section)> {
    let (key, shift) = (ev.keystroke.key.as_str(), ev.keystroke.modifiers.shift);
    let digit = key.parse::<usize>().ok().filter(|d| (1..=5).contains(d));
    if let Some(d) = digit && shift {
        o.current.as_deref().and_then(colors::find).map(|(h, _)| (colors::HUES[h].1[d - 1].to_string(), Section::Shades))
    } else if let Some(d) = digit {
        o.customs.get(d - 1).map(|c| (c.clone(), Section::Custom))
    } else {
        HOTKEYS.iter().position(|k| *k == key).filter(|_| !shift).map(|i| (colors::grid(o.shade)[i].to_string(), Section::Base))
    }
}

fn hex_focused(window: &Window, cx: &Context<BoardView>) -> bool {
    HEX.with(|h| h.borrow().get(&cx.entity_id()).is_some_and(|(_, f, _)| f.read(cx).focus_handle(cx).is_focused(window)))
}

/// `arrowHandler`: the index an arrow moves `at` to among `len` swatches 5 a row, wrapping.
fn arrow(key: &str, at: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 { return None; }
    let (at, len, row) = (at.map_or(-1, |a| a as isize), len as isize, 5isize);
    let rows = (len + row - 1) / row;
    let to = match key {
        "left" => if at - 1 < 0 { len - 1 } else { at - 1 },
        "right" => (at + 1) % len,
        "down" => if at + row >= len { at % row } else { at + row },
        "up" => { let p = at - row; let n = if p < 0 { row * rows + p } else { p }; if n >= len { return None } n }
        _ => return None,
    };
    usize::try_from(to).ok()
}

/// Where `color` sits in the palette grid (`Object.keys(palette)`), any shade.
fn base_index(color: &str) -> Option<usize> {
    let c = color.to_ascii_lowercase();
    if is_transparent(&c) { return Some(0); }
    if c == colors::WHITE { return Some(1); }
    if c == colors::BLACK { return Some(3); }
    colors::find(&c).map(|(h, _)| match h { 0 => 2, 1 => 4, h => h + 3 })
}

/// `colorPickerKeyNavHandler` on the open picker (its hex field aside, whose keys are its own). True if the key was the picker's.
fn nav(me: &mut BoardView, p: Pop, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<BoardView>) -> bool {
    let (key, m) = (ev.keystroke.key.as_str(), &ev.keystroke.modifiers);
    if m.platform || m.control || hex_focused(window, cx) { return false; }
    // Esc shuts the eye dropper first (`onEscape`)
    if key == "escape" { if me.eye_dropper.is_some() { crate::board::eye_dropper::close(me, cx) } else { close(p, cx) } return true; }
    let id = cx.entity_id();
    let o = OPEN.with(|m| m.borrow().get(&id).cloned()).filter(|o| o.p == p);
    // I toggles the eye dropper (⌥ held: `eye_alt`)
    if key == "i" && !m.alt && !m.shift && let Some(o) = &o { crate::board::eye_dropper::toggle(me, None, o.action, eye_kind(p), window, cx); return true; }
    if key == "tab" && !m.alt { tab(me, p, o.as_ref(), m.shift, window, cx); return true; }
    let Some(o) = o else { return false };
    if m.alt { return false; }
    if let Some((c, s)) = hotkey_pick(&o, ev) { set_section(id, s); me.run((o.action)(c), window, cx); return true; }
    let current = o.current.clone().unwrap_or_default();
    let to = match section(id) {
        Some(Section::Shades) => colors::find(&current).and_then(|(h, s)| arrow(key, Some(s), 5).map(|i| colors::HUES[h].1[i].to_string())),
        Some(Section::Base) => base_index(&current).and_then(|i| arrow(key, Some(i), 15)).map(|i| colors::grid(o.shade)[i].to_string()),
        Some(Section::Custom) => arrow(key, o.customs.iter().position(|c| *c == current).or(o.current.is_none().then_some(0)), o.customs.len()).map(|i| o.customs[i].clone()),
        _ => None,
    };
    let Some(c) = to else { return false };
    me.run((o.action)(c), window, cx);
    true
}

/// The eye dropper's `colorPickerType` for a picker: the stroke, a
/// background, or (the canvas's) none.
fn eye_kind(p: Pop) -> Option<bool> { match p { Pop::Stroke => Some(true), Pop::Background => Some(false), _ => None } }

/// Tab / ⇧Tab: the next section; into the custom colors picks the first, into the palette black
/// unless the color is one of it, into the hex the field takes the keys.
fn tab(me: &mut BoardView, p: Pop, o: Option<&Open>, back: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    let id = cx.entity_id();
    let mut secs = vec![];
    if let Some(o) = o {
        if !o.customs.is_empty() { secs.push(Section::Custom); }
        secs.push(Section::Base);
        if o.current.as_deref().and_then(colors::find).is_some() { secs.push(Section::Shades); }
    }
    secs.push(Section::Hex);
    let n = secs.len() as isize;
    let at = section(id).and_then(|s| secs.iter().position(|x| *x == s)).map_or(-1, |i| i as isize);
    let next = secs[(at + if back { -1 } else { 1 }).rem_euclid(n).min(n - 1) as usize];
    let next = if at < 0 && back { secs[n as usize - 1] } else { next };
    set_section(id, next);
    match (next, o) {
        (Section::Custom, Some(o)) => me.run((o.action)(o.customs[0].clone()), window, cx),
        (Section::Base, Some(o)) => if o.current.as_deref().is_none_or(is_custom) { me.run((o.action)(colors::BLACK.into()), window, cx) },
        (Section::Hex, _) => if let Some(f) = HEX.with(|h| h.borrow().get(&id).filter(|(q, _, _)| *q == p).map(|(_, f, _)| f.clone())) { f.read(cx).focus_handle(cx).focus(window, cx) },
        _ => {}
    }
    cx.notify();
}

/// Shut the picker (the canvas background's goes back to the main menu under it); the keys go
/// back to whoever had them (`focus::restore`).
fn close(p: Pop, cx: &mut Context<BoardView>) { if pop(cx) == Some(p) { set_pop((p == Pop::CanvasBackground).then_some(Pop::MainMenu), cx) } }

/// `colorPickerHotkeyBindings`.
const HOTKEYS: [&str; 15] = ["q", "w", "e", "r", "t", "a", "s", "d", "f", "g", "z", "x", "c", "v", "b"];

/// `HotkeyLabel`: bottom right, 10px monospace, light on dark colors (it's
/// drawn on the color, as the canvas shows it).
fn hotkey_label(color: &str, label: String) -> Div {
    // (from the swatch's outer edge: its hairline is drawn over it)
    div().absolute().right(px(4.)).bottom(px(2.)).font_family(crate::theme::MONO_FONT).text_size(px(10.)).line_height(px(12.))
        .text_color(if is_dark(color, 160.) { gpui::white().opacity(0.85) } else { gpui::black().opacity(0.6) }).child(label)
}

/// A popup opened or closed: the hex field goes with its picker.
pub(crate) fn popup_changed(p: Option<Pop>, cx: &mut Context<BoardView>) {
    let id = cx.entity_id();
    HEX.with(|h| { let mut h = h.borrow_mut(); if h.get(&id).is_some_and(|(q, _, _)| Some(*q) != p) { h.remove(&id); } });
    KEYS.with(|k| { let mut k = k.borrow_mut(); if k.get(&id).is_some_and(|k| Some(k.p) != p) { k.remove(&id); } });
    PICKS_MENU.with(|m| { m.borrow_mut().remove(&id); });
}

/// `customizableTopPicks`: the `appState.colorTopPicks` slot a picker's picks are kept in (the canvas
/// background's aren't customizable).
fn slot(p: Pop, picks: [&str; 5]) -> Option<&'static str> {
    match p {
        Pop::Stroke => Some("elementStroke"),
        Pop::Background if picks == colors::STICKY_BACKGROUND_PICKS => Some("stickyNoteBackground"),
        Pop::Background if picks == crate::board::bucket_fill::BUCKET_FILL_BACKGROUND_PICKS => Some("bucketFill"),
        Pop::Background => Some("elementBackground"),
        _ => None,
    }
}

/// The picks pinned in `slot`, if any.
fn pinned(slot: &str) -> Option<Vec<String>> { crate::settings::prefs().board_top_picks.get(slot).filter(|v| v.len() == 5).cloned() }

/// Pin `picks` in `slot` (`None`: back to the defaults).
fn pin(slot: &'static str, picks: Option<Vec<String>>, cx: &mut Context<BoardView>) {
    let mut p = crate::settings::prefs();
    match picks { Some(v) => { p.board_top_picks.insert(slot.into(), v); } None => { p.board_top_picks.remove(slot); } }
    if let Err(e) = crate::settings::save(&p) { cx.emit(crate::board::BoardEvent::Toast(design::ToastTone::Error, format!("{}: {e}", tr("设置保存失败", "Saving settings failed")))); }
    cx.notify();
}

/// A color on its way to the top picks (`colorTopPicksDnD`): from the picker or its trigger
/// (`from: None`), or a pick being moved.
#[derive(Clone)]
struct PickDrag { board: EntityId, slot: &'static str, color: String, from: Option<usize> }
impl Render for PickDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(20.)).rounded(px(design::geo().menu_row_r)).bg(display(&self.color)).border_1().border_color(design::color::border()).shadow(design::shadow::toast())
    }
}

fn draggable(s: Swatch, board: EntityId, slot: Option<&'static str>, color: &str, from: Option<usize>) -> Swatch {
    match slot { Some(slot) => s.on_drag(PickDrag { board, slot, color: color.into(), from }, |d, _, _, cx| cx.new(|_| d.clone())), None => s }
}

/// `isColorDark` (YIQ below `threshold`; transparent isn't dark).
fn is_dark(color: &str, threshold: f64) -> bool {
    if is_transparent(color) { return false; }
    let c = crate::board::color::color_or_black(color);
    (c.r as f64 * 299. + c.g as f64 * 587. + c.b as f64 * 114.) / 1000. < threshold
}

/// The color as the canvas shows it (`applyDarkModeFilter`).
fn display(color: &str) -> Hsla { crate::board::render::color(crate::board::color::color_or_black(color), 1.) }

/// A `design::Swatch` of `color` as the canvas shows it; no color (transparent)
/// as the checker pattern.
fn swatch(id: impl Into<ElementId>, color: &str, size: f32, active: bool) -> Swatch {
    if !is_transparent(color) { return Swatch::new(id, display(color)).sized(size).selected(active); }
    // 8pt squares at 8% of the text color, clipped to the corners
    let mut cells = div().absolute().inset_0().rounded(px(design::geo().menu_row_r)).overflow_hidden();
    let n = (size / 8.).ceil() as i32;
    for i in 0..n { for j in 0..n {
        if (i + j).rem_euclid(2) == 0 { cells = cells.child(div().absolute().left(px(i as f32 * 8.)).top(px(j as f32 * 8.)).size(px(8.)).bg(design::alpha(design::color::foreground(), 0.08))); }
    } }
    Swatch::new(id, design::color::background()).sized(size).selected(active).child(cells)
}

/// The active-color trigger (`ColorPickerTrigger`): its color, ringed while
/// its picker is open; no color (a mixed selection) shows the slash.
fn trigger(id: &'static str, color: Option<&str>, open: bool) -> Swatch {
    let s = swatch((id, 900usize), color.unwrap_or(colors::TRANSPARENT), 28., open);
    if color.is_none() { s.child(div().absolute().inset_0().flex().items_center().justify_center().child(picture("slash", 18., design::color::muted_foreground()))) } else { s }
}

fn heading(t: &'static str) -> Div { legend(t) }

/// `getColorNameAndShadeFromColor` for a hue (shaded colors only).
fn same(a: &str, b: &str) -> bool { a.eq_ignore_ascii_case(b) }

/// Upstream's `colors.*` name of a palette entry.
fn palette_name(i: usize) -> &'static str {
    match i { 0 => tr("透明", "Transparent"), 1 => tr("白", "White"), 3 => tr("黑", "Black"), _ => colors::name(colors::grid(0)[i]) }
}

/// One color control: the heading, the top picks and the trigger with its
/// picker. `action` turns a color into the `BoardAction`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn color_picker(id: &'static str, title: Option<&'static str>, p: Pop, current: Option<String>, picks: [&'static str; 5], action: fn(String) -> BoardAction, elements: &[crate::board::types::Element], window: &mut Window, cx: &mut Context<BoardView>) -> Div {
    let open = pop(cx) == Some(p);
    let eid = cx.entity_id();
    if open && p != Pop::CanvasBackground {
        let found = current.as_deref().and_then(colors::find);
        let shade = found.map(|f| f.1).unwrap_or(if p == Pop::Stroke { colors::STROKE_SHADE } else { colors::BACKGROUND_SHADE });
        OPEN.with(|m| {
            let mut m = m.borrow_mut();
            let customs = m.get(&eid).filter(|o| o.p == p).map(|o| o.customs.clone()).unwrap_or_else(|| most_used_custom(elements, p));
            m.insert(eid, Open { p, customs, current: current.clone(), shade, action });
        });
    } else if pop(cx).is_none_or(|q| !matches!(q, Pop::Stroke | Pop::Background)) {
        OPEN.with(|m| { m.borrow_mut().remove(&eid); });
    }
    let slot = slot(p, picks);
    let mine = slot.and_then(pinned);
    let shown: Vec<String> = mine.clone().unwrap_or_else(|| picks.iter().map(|c| c.to_string()).collect());
    let mut top = div().id((id, 800usize)).flex().items_center().justify_between()
        .when_some(slot, |d, slot| d.on_mouse_down(MouseButton::Right, cx.listener(move |_, ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            PICKS_MENU.with(|m| { m.borrow_mut().insert(cx.entity_id(), (slot, ev.position)); });
            cx.notify();
        })));
    for (i, c) in shown.iter().enumerate() {
        let on = current.as_deref().is_some_and(|x| same(x, c));
        let col = c.clone();
        let s = swatch((id, i), c, 20., on).ex_tip(c, None).on_click(cx.listener(move |me, _, window, cx| me.run(action(col.clone()), window, cx)));
        let s = draggable(s, eid, slot, c, Some(i));
        top = top.child(match slot {
            Some(slot) => {
                let have = shown.clone();
                let mut s = s.drag_over::<PickDrag>(|st, _, _, _| st.border_2().border_color(design::color::ring()));
                s.interactivity().can_drop(move |v, _, _| v.downcast_ref::<PickDrag>().is_some_and(|d| d.board == eid && d.slot == slot && (d.from.is_some() || !have.iter().any(|h| same(h, &d.color)))));
                let have = shown.clone();
                s.on_drop(cx.listener(move |_, d: &PickDrag, _, cx| {
                    let mut next = have.clone();
                    match d.from {
                        None if !next.iter().any(|h| same(h, &d.color)) => next[i] = d.color.clone(),
                        Some(from) if from != i => { let m = next.remove(from); next.insert(i, m); }
                        _ => return,
                    }
                    pin(slot, Some(next), cx);
                }))
            }
            None => s,
        });
    }
    let picks_menu = slot.and_then(|slot| PICKS_MENU.with(|m| m.borrow().get(&eid).copied()).filter(|(s, _)| *s == slot)).map(|(slot, at)| {
        let board = cx.entity().downgrade();
        let shut = move |_: &mut Window, cx: &mut App| { let _ = board.update(cx, |_, cx| { PICKS_MENU.with(|m| { m.borrow_mut().remove(&cx.entity_id()); }); cx.notify(); }); };
        let menu = eat(design::Popover::new((id, 801usize)).menu().w(px(design::menu_w::SM)))
            .keyboard(shut)
            .on_mouse_down_out(cx.listener(|_, _, _, cx| { PICKS_MENU.with(|m| { m.borrow_mut().remove(&cx.entity_id()); }); cx.notify(); }))
            .child(design::MenuItem::new((id, 802usize)).label(tr("恢复默认常用颜色", "Reset to default top picks")).disabled(mine.is_none())
                .on_click(cx.listener(move |_, _, _, cx| { PICKS_MENU.with(|m| { m.borrow_mut().remove(&cx.entity_id()); }); pin(slot, None, cx); })));
        deferred(anchored().position(at).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(4)
    });
    let at = TRIGGER.with(|t| t.borrow().get(&(eid, p)).copied());
    let label = if p == Pop::Stroke { tr("显示描边颜色选择器", "Show stroke color picker") } else { tr("显示背景颜色选择器", "Show background color picker") };
    let trig = draggable(trigger(id, current.as_deref(), open), eid, slot, current.as_deref().unwrap_or(colors::TRANSPARENT), None)
        .child(canvas(move |b, _, _| TRIGGER.with(|t| { t.borrow_mut().insert((eid, p), b); }), |_, _, _, _| {}).absolute().size_full())
        .when(!open, |d| d.ex_tip(label, None))
        .on_click(cx.listener(move |_, _, _, cx| { let open = pop(cx) == Some(p); set_pop(if !open { Some(p) } else if p == Pop::CanvasBackground { Some(Pop::MainMenu) } else { None }, cx) }));
    let popup = at.filter(|_| open).map(|b| picker(id, p, current.as_deref(), action, slot.map(|s| (s, mine.is_some())), b, window, cx));
    div().flex().flex_col()
        .when_some(title, |d, t| d.child(legend(t)))
        // `.color-picker-container`: the picks, a rule, the trigger
        .child(div().flex().items_center().child(div().flex_1().child(top)).child(rule()).child(trig))
        .children(popup).children(picks_menu)
}

/// A swatch's click: the color, and the keys move to its section.
fn set(c: String, s: Section, action: fn(String) -> BoardAction, cx: &Context<BoardView>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |me: &mut BoardView, _: &ClickEvent, window, cx| { set_section(cx.entity_id(), s); me.run(action(c.clone()), window, cx) })
}

/// An eye dropper is open (the board is being drawn: its own flag, `eye_dropper::open_for`).
fn me_dropping(cx: &Context<BoardView>) -> bool { crate::board::eye_dropper::open_for(cx.entity_id()) }

/// `ColorInput`'s check: the color a typed value is (`normalizeInputColor`: a bare hex gets its `#`),
/// else why not.
fn hex_value(t: &str) -> Result<Option<String>, &'static str> {
    let v = t.trim().to_ascii_lowercase();
    if v.is_empty() { return Ok(None); }
    let bare = v.trim_start_matches('#');
    let hexy = !bare.is_empty() && bare.chars().all(|c| c.is_ascii_hexdigit());
    let c = if hexy { format!("#{bare}") } else { v.clone() };
    if crate::board::color::parse_color(&c).is_some() { return Ok(Some(c)); }
    Err(if hexy { tr("十六进制值必须为 3、4、6 或 8 个字符", "Hex code must be 3, 4, 6, or 8 characters") } else { tr("不是有效的颜色", "Not a valid color") })
}

/// `Picker` in a `PropertiesPopover` beside the trigger `b`.
#[allow(clippy::too_many_arguments)]
fn picker(id: &'static str, p: Pop, current: Option<&str>, action: fn(String) -> BoardAction, pins: Option<(&'static str, bool)>, b: Bounds<Pixels>, window: &mut Window, cx: &mut Context<BoardView>) -> AnyElement {
    let found = current.and_then(colors::find);
    let shade = found.map(|f| f.1).unwrap_or(if p == Pop::Stroke { colors::STROKE_SHADE } else { colors::BACKGROUND_SHADE });
    let eid = cx.entity_id();
    let slot = pins.map(|p| p.0);
    let customs = OPEN.with(|m| m.borrow().get(&eid).map(|o| o.customs.clone())).unwrap_or_default();
    // the keys: opening, it takes them (from whoever had them, for when it shuts), the section as
    // upstream's first (custom, shades or the palette by the color; none for a custom one not listed)
    let fresh = KEYS.with(|k| k.borrow().get(&eid).is_none_or(|k| k.p != p));
    if fresh {
        let hs = |n: usize| (0..n).map(|_| cx.focus_handle().tab_stop(false)).collect::<Vec<_>>();
        let (base, shades, custom) = (hs(15), hs(5), hs(5));
        let custom_now = current.is_some_and(is_custom);
        let first = if p == Pop::CanvasBackground { None } else if custom_now { current.filter(|c| customs.iter().any(|x| x == c)).map(|_| Section::Custom) }
            else if found.is_some() { Some(Section::Shades) } else { Some(Section::Base) };
        let root = cx.focus_handle();
        design::focus::took(&root, window.focused(cx), window);
        window.focus(&root, cx);
        KEYS.with(|k| { k.borrow_mut().insert(eid, Keys { p, root, base, shades, custom, section: first }); });
    }
    let (root, hb, hs, hc, sec) = KEYS.with(|k| { let k = k.borrow(); let k = &k[&eid]; (k.root.clone(), k.base.clone(), k.shades.clone(), k.custom.clone(), k.section) });
    // the swatch picked has the focus while the picker has it (upstream focuses its button)
    let want = match sec {
        Some(Section::Base) => current.and_then(base_index).map(|i| hb[i].clone()),
        Some(Section::Shades) => found.map(|(_, s)| hs[s].clone()),
        Some(Section::Custom) => current.and_then(|c| customs.iter().position(|x| x == c)).map(|i| hc[i].clone()),
        _ => None,
    };
    let ours = |f: &FocusHandle| *f == root || hb.contains(f) || hs.contains(f) || hc.contains(f);
    if let Some(f) = window.focused(cx).filter(|f| ours(f)) && Some(&f) != want.as_ref() {
        window.focus(want.as_ref().unwrap_or(&root), cx);
        // (moved while drawing: the ring shows on the next frame)
        window.on_next_frame(|window, _| window.refresh());
    }
    // the 5×3 palette: 28pt swatches 4 apart
    let mut grid = div().flex().flex_wrap().gap(px(4.)).w(px(5. * 28. + 4. * 4.));
    for (i, c) in colors::grid(shade).into_iter().enumerate() {
        let on = current.is_some_and(|x| same(x, c)) || found.is_some_and(|(h, _)| colors::HUES[h].1.contains(&c));
        let tip = if c.starts_with('#') { format!("{} {c}", palette_name(i)) } else { palette_name(i).to_string() };
        let s = swatch((id, 100 + i), c, 28., on).focus(&hb[i], false).child(hotkey_label(c, HOTKEYS[i].into())).ex_tip(&format!("{tip} — {}", HOTKEYS[i].to_uppercase()), None).on_click(set(c.into(), Section::Base, action, cx));
        grid = grid.child(draggable(s, eid, slot, c, None));
    }
    let shades: AnyElement = match found {
        Some((h, s)) => {
            let mut r = div().flex().gap(px(4.));
            for (i, c) in colors::HUES[h].1.iter().enumerate() {
                let sw = swatch((id, 200 + i), c, 28., i == s).focus(&hs[i], false).child(hotkey_label(c, format!("⇧{}", i + 1))).ex_tip(&format!("{} - {}", colors::HUES[h].0, i + 1), None).on_click(set(c.to_string(), Section::Shades, action, cx));
                r = r.child(draggable(sw, eid, slot, c, None));
            }
            r.into_any_element()
        }
        None => div().h(px(28.)).flex().items_center().text_size(px(design::geo().text_xs)).text_color(design::color::muted_foreground()).child(tr("此颜色没有可用的明暗变化", "No shades available for this color")).into_any_element(),
    };
    // the hex input (`ColorInput`), made with the picker
    let field = HEX.with(|h| h.borrow().get(&eid).filter(|(q, _, _)| *q == p).map(|(_, f, _)| f.clone()));
    let field = field.unwrap_or_else(|| {
        // (Tab / ⇧Tab come back as events: the picker's sections go on round)
        let f = cx.new(|cx| { let mut t = TextField::new("", cx); t.size = 14.; t.line_height = 20.; t.max_len = Some(32); t.tab_events = true; t });
        let sub = cx.subscribe_in(&f, window, move |me, f, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Changed => if let Ok(Some(c)) = hex_value(&f.read(cx).text) { me.run(action(c), window, cx); },
            TextFieldEvent::Tab | TextFieldEvent::ShiftTab => {
                let o = OPEN.with(|m| m.borrow().get(&cx.entity_id()).cloned()).filter(|o| o.p == p);
                let root = KEYS.with(|k| k.borrow().get(&cx.entity_id()).map(|k| k.root.clone()));
                if let Some(r) = root { window.focus(&r, cx); }
                tab(me, p, o.as_ref(), matches!(ev, TextFieldEvent::ShiftTab), window, cx);
            }
            // ↩ and Esc leave the field for the picker (upstream: its eye dropper button); Esc again shuts it
            TextFieldEvent::Submit | TextFieldEvent::Cancel => if let Some(r) = KEYS.with(|k| k.borrow().get(&cx.entity_id()).map(|k| k.root.clone())) { window.focus(&r, cx) } else { me.focus(window, cx) },
            _ => {}
        });
        HEX.with(|h| h.borrow_mut().insert(eid, (p, f.clone(), sub)));
        f
    });
    let focused = field.read(cx).focus_handle(cx).is_focused(window);
    if focused { set_section(eid, Section::Hex); }
    let want = current.unwrap_or("").trim_start_matches('#').to_string();
    let text = field.read(cx).text.clone();
    if !focused && text != want { field.update(cx, |t, cx| t.set_text(&want, cx)); }
    // (shown while the field has the keys; leaving it, the field shows the color again)
    let error = if focused { hex_value(&text).err() } else { None };
    field.update(cx, |t, _| t.color = design::color::foreground());
    let hex = Field::new((id, 950usize)).sized(FieldSize::Sm).focused(focused).invalid(error.is_some()).w_full().gap(px(6.))
        .child(div().text_color(design::color::muted_foreground()).child("#"))
        .child(div().flex_1().child(field));
    // `ColorInput`'s eye dropper trigger: pressed while it is open
    let dropping = me_dropping(cx);
    let eye = design::Button::ghost((id, 970usize)).sized(design::ButtonSize::Sm).icon("excalidraw/eyedropper").selected(dropping)
        .ex_tip(tr("从画布上取色", "Pick color from canvas"), Some("I"))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |me, _, window, cx| crate::board::eye_dropper::toggle(me, None, action, eye_kind(p), window, cx)));
    let hex = div().flex().items_center().gap(px(4.)).child(div().flex_1().child(hex)).child(eye);
    // `.color-picker__error-message`: the app's field error, `text-xs` `destructive`
    let hex = div().flex().flex_col().gap(px(6.)).child(hex)
        .when_some(error, |d, e| d.child(div().text_size(px(design::geo().text_xs)).text_color(design::color::destructive()).child(e)));
    let custom = (!customs.is_empty()).then(|| {
        let mut r = div().flex().flex_wrap().gap(px(4.));
        for (i, c) in customs.iter().enumerate() {
            let on = current.is_some_and(|x| same(x, c));
            let s = swatch((id, 300 + i), c, 28., on).focus(&hc[i], false).child(hotkey_label(c, (i + 1).to_string())).ex_tip(c, None).on_click(set(c.clone(), Section::Custom, action, cx));
            r = r.child(draggable(s, eid, slot, c, None));
        }
        div().flex().flex_col().child(heading(tr("常用自定义颜色", "Most used custom colors"))).child(r)
    });
    // the canvas background has no palette (`palette={null}`): just the hex
    let palette = p != Pop::CanvasBackground;
    // `TopPicksTip`: how to pin, and the way back while pinned
    // (the tip in a box of its own, so it wraps within the picker's width)
    let tip = pins.map(|(slot, pinned)| div().w_full().flex().flex_wrap().items_center().gap_x(px(4.)).text_size(px(design::geo().text_xs)).text_color(design::color::muted_foreground())
        .child(div().min_w_0().max_w_full().child(tr("提示：把任意颜色拖到常用颜色上即可固定", "Tip: drag any color onto your top picks to pin it")))
        .when(pinned, |d| d.child("·").child(design::Button::link((id, 960usize)).sized(design::ButtonSize::Xs).label(tr("重置", "Reset")).ex_tip(tr("恢复默认常用颜色", "Reset to default top picks"), None)
            .on_click(cx.listener(move |_, _, _, cx| pin(slot, None, cx))))));
    let content = super::panel((id, 999usize)).padded().gap(px(12.)).w(px(5. * 28. + 4. * 4. + 2. * design::geo().popover_pad))
        .track_focus(&root).key_context("ColorPicker")
        .on_key_down(cx.listener(move |me, ev: &KeyDownEvent, window, cx| if nav(me, p, ev, window, cx) { cx.stop_propagation(); design::focus::show(window); }))
        // ⌥ down opens the eye dropper to stay while held, up shuts it (`onEyeDropperToggle(true / false)`)
        .on_modifiers_changed(cx.listener(move |me, ev: &ModifiersChangedEvent, window, cx| if !hex_focused(window, cx) {
            crate::board::eye_dropper::toggle(me, Some(ev.modifiers.alt), action, eye_kind(p), window, cx)
        }))
        // a press elsewhere in the picker cancels it (`useOutsideClick`)
        .on_mouse_down(MouseButton::Left, cx.listener(|me, _, _, cx| crate::board::eye_dropper::close(me, cx)))
        // (the main menu stays open under the canvas background's)
        .on_mouse_down_out(cx.listener(move |_, _, _, cx| close(p, cx)))
        .when(palette, |d| d.children(custom)
        .child(div().flex().flex_col().child(heading(tr("颜色", "Colors"))).child(grid))
        .child(div().flex().flex_col().child(heading(tr("色调明暗", "Shades"))).child(shades)))
        .child(div().flex().flex_col().child(heading(tr("十六进制值", "Hex code"))).child(hex))
        .children(tip);
    // beside the panel (or the main menu), its top level with the trigger
    super::properties::beside(b, content)
}

#[cfg(test)]
mod tests {
    use super::{arrow, base_index, colors, hex_value, tr};

    #[test]
    fn arrows_wrap_as_upstream() {
        // `arrowHandler` on the 15 palette colors, 5 a row
        assert_eq!(arrow("right", Some(14), 15), Some(0));
        assert_eq!(arrow("left", Some(0), 15), Some(14));
        assert_eq!(arrow("down", Some(12), 15), Some(2));
        assert_eq!(arrow("up", Some(2), 15), Some(12));
        // seven: up from the first row lands in the short second row, or nowhere past its end
        assert_eq!(arrow("up", Some(1), 7), Some(6));
        assert_eq!(arrow("up", Some(3), 7), None);
        assert_eq!(arrow("right", None, 3), Some(0));
        assert_eq!(arrow("x", Some(1), 3), None);
    }

    #[test]
    fn hex_input_says_why() {
        assert_eq!(hex_value("1e1e1e"), Ok(Some("#1e1e1e".into())));
        assert_eq!(hex_value(" #ABC "), Ok(Some("#abc".into())));
        assert_eq!(hex_value("red"), Ok(Some("red".into())));
        assert_eq!(hex_value(""), Ok(None));
        assert_eq!(hex_value("12345"), Err(tr("十六进制值必须为 3、4、6 或 8 个字符", "Hex code must be 3, 4, 6, or 8 characters")));
        assert_eq!(hex_value("zz"), Err(tr("不是有效的颜色", "Not a valid color")));
        assert_eq!(base_index(colors::BLACK), Some(3));
        assert_eq!(base_index("#846358"), Some(4));
        assert_eq!(base_index("#e03131"), Some(14));
    }
}
