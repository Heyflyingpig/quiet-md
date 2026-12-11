//! Keyboard focus, as Radix has it: a control shows its ring only when the keyboard put the focus
//! there (`:focus-visible`), Tab and ⇧Tab walk the window's controls in order, a dialog or a menu
//! keeps them inside itself while it is open (`FocusScope`'s trap) and hands the focus back to
//! whoever had it when it closes. See docs/design/FOCUS.md.
//!
//! ```ignore
//! // the window's root: Tab / ⇧Tab, and when rings show
//! focus::root(div().id("workspace").track_focus(&self.focus))
//! // a layer that holds the keyboard while open, kept in the view
//! self.layer.sync(open, window, cx);
//! Dialog::new("x").keys(&self.layer, …)
//! ```
//!
//! A pointer click doesn't move the focus onto a button (macOS, and Safari): the caret stays in the
//! document while the header's buttons are used; the keyboard reaches them with Tab.

use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::{Cell, RefCell};

thread_local! {
    /// The last key or click was a key: a focused control shows its ring. GPUI's own modality
    /// (`last_input_was_keyboard`) turns with every mouse move; a browser's `:focus-visible` keeps
    /// the ring until the pointer clicks.
    static VISIBLE: Cell<bool> = const { Cell::new(false) };
    /// Controls asking to be focused when the layer around them opens (`autofocus`), this frame.
    static AUTOFOCUS: RefCell<Vec<WeakFocusHandle>> = const { RefCell::new(Vec::new()) };
    /// Layers that took the focus without a `Scope` to give it back (a menu: it just stops being
    /// drawn), each with whom it took it from, latest last.
    static RETURN: RefCell<Vec<(WeakFocusHandle, WeakFocusHandle)>> = const { RefCell::new(Vec::new()) };
    /// A key-down taken by a handler that isn't the focused control's: the release of the same
    /// ↩ / space doesn't click that control too (`eat_key_up`).
    static EAT_UP: Cell<bool> = const { Cell::new(false) };
    /// The roving group (`Roving`) being laid out: its members check in (`member`).
    static GROUP: RefCell<Option<Group>> = const { RefCell::new(None) };
}

/// The keyboard moved the focus last: focused controls show their ring.
pub fn visible() -> bool { VISIBLE.with(|v| v.get()) }

/// The keyboard just moved the focus (F6, a menu's arrows): its ring shows.
pub fn show(window: &mut Window) { set_visible(true, window) }

fn set_visible(on: bool, window: &mut Window) {
    if VISIBLE.with(|v| v.replace(on)) != on { window.refresh(); }
}

/// The focus ring (shadcn's `focus-visible:ring-[3px] focus-visible:ring-ring/50`): a 3pt `ring/50`
/// band just outside a box with corners `r`, drawn as a hollow overlay so a control without a fill
/// (ghost, link) shows a ring, not a blot (a spread shadow under a clear box fills it). Its parent
/// must be positioned (`relative` or `absolute`).
pub fn ring(r: f32) -> Div {
    let w = RING_W;
    div().absolute().top(px(-w)).left(px(-w)).right(px(-w)).bottom(px(-w)).rounded(px(r + w)).border(px(w)).border_color(super::color::focus_ring())
}
/// The ring's width (`ring-[3px]`).
pub const RING_W: f32 = 3.;

/// The focus handle of the control `id` (a tab stop), kept while it is drawn.
pub fn handle(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    window.use_keyed_state((id.clone(), "focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone()
}

/// A control's focus: in the tab order, the ring (corners `r`) while the keyboard put the focus on
/// it (`visible`), `bordered` controls with a `ring` border too, and no focus from a pointer click
/// (the click still runs; ↩ and space click it from the keyboard, GPUI's own). `autofocus` asks
/// for the focus when the layer around it opens. Needs the element's id.
pub fn control(mut e: Stateful<Div>, r: f32, bordered: bool, autofocus: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let Some(id) = e.interactivity().element_id.clone() else { return e };
    let h = handle(&id, window, cx);
    control_with(e, h, r, bordered, autofocus, window)
}

/// `control` with a handle its owner keeps (a group whose arrows move the focus, Radix's
/// `RovingFocusGroup`: the owner says which member is the tab stop, `FocusHandle::tab_stop`).
pub fn control_with(e: Stateful<Div>, h: FocusHandle, r: f32, bordered: bool, autofocus: bool, window: &mut Window) -> Stateful<Div> {
    if autofocus { self::autofocus(&h); }
    let shown = visible() && h.is_focused(window);
    let mut e = e.track_focus(&h).key_context("Button")
        // runs before the element's own focus-on-press (same element, later listener, bubble phase)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
    if !shown { return e }
    let positioned = e.style().position.is_some();
    // a button that shows on hover only (a row's 「…」 and "+") shows while it has the keys
    e.when(!positioned, |d| d.relative()).opacity(1.).when(bordered, |d| d.border_color(super::color::ring())).child(ring(r))
}

/// Whether the control `id` (`control`) has the keys with its ring showing.
pub fn showing(id: &ElementId, window: &mut Window, cx: &mut App) -> bool { visible() && handle(id, window, cx).is_focused(window) }

/// A click handler for a control that answers the pointer on press (a menu's trigger opens on mouse
/// down): it runs only for the keyboard's click (↩ or space on it), so the press isn't answered twice.
pub fn keyboard_click(f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |ev, window, cx| if matches!(ev, ClickEvent::Keyboard(_)) { f(ev, window, cx) }
}

/// A control that still answers the pointer but leaves the tab order (disabled, or one of a group
/// the arrow keys move through).
pub fn skip<E: InteractiveElement>(e: E) -> E { e.tab_stop(false) }

/// The keyboard is on a button (`control`): ↩ is that button's, not the dialog's default. A dialog's
/// or a view's ↩ handler asks first and lets the key through (`cx.propagate()`), so GPUI clicks it.
pub fn on_button(window: &Window) -> bool { window.context_stack().iter().any(|c| c.contains("Button")) }

/// A window's root: Tab and ⇧Tab step through the tab stops when nothing inside took them (the
/// editor indents, a table moves between cells, a field with `tab_events` moves its own way), a key
/// shows the focused control's ring, a click hides it.
pub fn root<E: InteractiveElement>(e: E) -> E {
    e.capture_key_down(|_, window, _| { EAT_UP.with(|x| x.set(false)); set_visible(true, window) })
        .capture_key_up(|ev, window, _| if EAT_UP.with(|x| x.replace(false)) && matches!(ev.keystroke.key.as_str(), "enter" | "space") { window.prevent_default() })
        .capture_any_mouse_down(|_, window, _| set_visible(false, window))
        .on_key_down(|ev, window, cx| {
            if ev.keystroke.key != "tab" || ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control || ev.keystroke.modifiers.alt { return }
            step(!ev.keystroke.modifiers.shift, None, window, cx);
            cx.stop_propagation();
        })
}

/// A handler further out took this ↩ / space (a dropdown's own keys picked a row): its release
/// mustn't click the focused control, which a key's release does (GPUI's keyboard click).
pub fn eat_key_up() { EAT_UP.with(|x| x.set(true)) }

/// The next (or previous) of `stops` after `at`, round the end; the first (or last) when `at` isn't
/// one of them.
pub fn pick<T: PartialEq>(stops: &[T], at: Option<&T>, forward: bool) -> Option<usize> {
    let n = stops.len();
    if n == 0 { return None }
    Some(match at.and_then(|a| stops.iter().position(|s| s == a)) {
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if forward => 0,
        None => n - 1,
    })
}

/// The tab stops last drawn inside `scope` (all of them without one), in tab order.
pub fn stops(scope: Option<&FocusHandle>, window: &mut Window) -> Vec<FocusHandle> {
    let all = window.tab_stops();
    match scope { Some(s) => all.into_iter().filter(|h| h != s && s.contains(h, window)).collect(), None => all }
}

/// Moves the focus to the next (`forward`) or previous tab stop, kept inside `scope` (a trap) if
/// given. False when there is none.
pub fn step(forward: bool, scope: Option<&FocusHandle>, window: &mut Window, cx: &mut App) -> bool {
    let stops = stops(scope, window);
    let at = window.focused(cx);
    let Some(i) = pick(&stops, at.as_ref(), forward) else { return false };
    window.focus(&stops[i], cx);
    set_visible(true, window);
    true
}

/// Marks a control the focus goes to when the layer around it opens (Radix's `autoFocus`; the
/// primary button of a confirmation, the field of a form). Call while it renders.
pub fn autofocus(handle: &FocusHandle) {
    AUTOFOCUS.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|h| h.upgrade().is_some());
        if a.len() > 64 { a.clear(); }
        a.push(handle.downgrade());
    });
}

/// Once the layer `scope` (just focused) is drawn, the focus goes to the control marked `autofocus`
/// inside it: for a layer that keeps its own handle rather than a `Scope`.
pub fn enter_later(scope: &FocusHandle, window: &mut Window) {
    let scope = scope.clone();
    window.on_next_frame(move |window, cx| if scope.contains_focused(window, cx) { enter(&scope, false, window, cx) });
}

/// Where the focus goes as `scope` opens: an `autofocus` control inside it, else its first tab stop
/// (`first`), else the scope itself.
fn enter(scope: &FocusHandle, first: bool, window: &mut Window, cx: &mut App) {
    let marked = AUTOFOCUS.with(|a| a.borrow().iter().filter_map(|h| h.upgrade()).find(|h| h.is_rendered(window) && scope.contains(h, window)));
    let target = marked.or_else(|| if first { stops(Some(scope), window).into_iter().next() } else { None });
    if let Some(t) = target { window.focus(&t, cx); }
}

/// A layer that holds the keyboard while it is open (a dialog, a popover, a menu): `sync` it with
/// whether it is open each time the window draws. Opening, it takes the focus from whoever had it,
/// then (once drawn) gives it to the control marked `autofocus` inside, else its first control (as
/// Radix's Dialog; not with `stay`); closing, it gives the focus back, unless something else took it meanwhile (a page opened
/// by 确定). Its handle goes on the layer's container (`trap`).
pub struct Scope { pub handle: FocusHandle, prev: Option<FocusHandle>, open: bool, first: bool }
impl Scope {
    pub fn new(cx: &mut App) -> Self { Scope { handle: cx.focus_handle(), prev: None, open: false, first: true } }
    /// Opening, the focus stays on the layer itself unless a control is marked `autofocus` (a layer
    /// whose keys are its own: ↑ ↓ through a list, typing into a search).
    pub fn stay(mut self) -> Self { self.first = false; self }
    pub fn is_open(&self) -> bool { self.open }
    pub fn sync(&mut self, open: bool, window: &mut Window, cx: &mut App) {
        if open == self.open { return }
        self.open = open;
        if open {
            self.prev = window.focused(cx).filter(|f| *f != self.handle);
            window.focus(&self.handle, cx);
            let (scope, first) = (self.handle.clone(), self.first);
            window.on_next_frame(move |window, cx| if scope.contains_focused(window, cx) { enter(&scope, first, window, cx) });
        } else if let Some(p) = self.prev.take() && (self.handle.contains_focused(window, cx) || window.focused(cx).is_none()) {
            window.focus(&p, cx);
        }
    }
}

/// `layer` took the focus from `back`: when it closes with the focus inside, `restore` gives it back.
pub fn took(layer: &FocusHandle, back: Option<FocusHandle>, window: &Window) {
    let Some(back) = back.filter(|b| b != layer) else { return };
    RETURN.with(|r| {
        let mut r = r.borrow_mut();
        // layers no longer drawn here, or whose owner is gone, have closed without needing it
        r.retain(|(l, b)| b.upgrade().is_some() && l.upgrade().is_some_and(|l| l.is_rendered(window) || !b.upgrade().is_some_and(|b| b.is_rendered(window))));
        r.push((layer.downgrade(), back.downgrade()));
    });
}

/// The focus fell off the window (what had it is no longer drawn: a menu closed): back to whoever
/// the latest closed layer took it from, if that is still drawn in this window. A window's root calls
/// it from `on_focus_lost`; false leaves the choice to it.
pub fn restore(window: &mut Window, cx: &mut App) -> bool {
    let back = RETURN.with(|r| {
        let mut r = r.borrow_mut();
        let i = r.iter().rposition(|(l, b)| !l.upgrade().is_some_and(|l| l.is_rendered(window)) && b.upgrade().is_some_and(|b| b.is_rendered(window)))?;
        let (_, b) = r.remove(i);
        b.upgrade()
    });
    match back { Some(b) => { window.focus(&b, cx); true } None => false }
}

/// A layer's container: tracks `scope`'s handle and keeps Tab and ⇧Tab among the controls inside.
pub fn trap<E: InteractiveElement>(e: E, scope: &FocusHandle) -> E {
    let s = scope.clone();
    e.track_focus(scope).on_key_down(move |ev, window, cx| {
        if ev.keystroke.key != "tab" || ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control || ev.keystroke.modifiers.alt { return }
        step(!ev.keystroke.modifiers.shift, Some(&s), window, cx);
        cx.stop_propagation();
    })
}

/// A focusable wrapper for a clickable box that draws a control the caller's box takes the click for
/// (a `Switch`, a checkbox row): in the tab order, ↩ / space click it, the ring round it (`control`).
#[derive(IntoElement)]
pub struct Focusable { base: Stateful<Div>, r: f32, on: bool, off: bool, pick: Option<Pick> }
use super::base::element;
element!(Focusable, parent);
/// `e` with the focus of a control, corners `r` for its ring.
pub fn focusable(e: Stateful<Div>, r: f32) -> Focusable { Focusable { base: e, r, on: false, off: false, pick: None } }
impl Focusable {
    /// The picked one of a `Roving` group (a radio that is on): its tab stop.
    pub fn picked(mut self, on: bool) -> Self { self.on = on; self }
    /// Out of the tab order and the arrows' way (its click is the caller's to leave off).
    pub fn disabled(mut self, off: bool) -> Self { self.off = off; self }
    /// Its click, which the arrow keys also run when they land on it in a group that picks.
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let f: Pick = std::rc::Rc::new(f);
        let g = f.clone();
        self.base = self.base.on_click(move |ev, window, cx| g(ev, window, cx));
        self.pick = Some(f);
        self
    }
}
impl RenderOnce for Focusable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement { member(self.base, self.r, self.on, self.off, self.pick, window, cx) }
}

/// What a member's click does, for a group that picks as the focus moves (`Roving::picks`).
pub type Pick = std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
struct Member { handle: FocusHandle, on: bool, off: bool, pick: Option<Pick> }
#[derive(Default)]
struct Members { now: Vec<Member>, picks: bool, had_on: bool, had_focus: bool }
type Group = std::rc::Rc<RefCell<Members>>;

/// A group with one tab stop that the arrow keys move through (Radix's roving focus, as in
/// `RadioGroup`, `ToggleGroup` and `Tabs`): Tab reaches its picked member (else the first), ← → ↑ ↓
/// go to the previous or next member that isn't disabled, round the end, Home and End to the first
/// and last. With `picks` the member the keys land on is picked as well (Tabs' and RadioGroup's
/// automatic activation); without, ↩ / space pick (ToggleGroup). Its members are the controls
/// inside (`member`: a `Segment`, a `Focusable`).
pub struct Roving { id: ElementId, child: AnyElement, picks: bool }
impl Roving {
    pub fn new(id: impl Into<ElementId>, child: impl IntoElement) -> Self { Roving { id: id.into(), child: child.into_any_element(), picks: false } }
    pub fn picks(mut self) -> Self { self.picks = true; self }
}
impl Element for Roving {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { Some(self.id.clone()) }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let g: Group = window.with_element_state(id.unwrap(), |s: Option<Group>, _| { let g = s.unwrap_or_default(); (g.clone(), g) });
        {
            let mut m = g.borrow_mut();
            m.had_on = m.now.iter().any(|x| x.on && !x.off);
            m.had_focus = m.now.iter().any(|x| x.handle.is_focused(window));
            m.picks = self.picks;
            m.now.clear();
        }
        let prev = GROUP.with(|c| c.replace(Some(g)));
        let l = self.child.request_layout(window, cx);
        GROUP.with(|c| *c.borrow_mut() = prev);
        (l, ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) { self.child.prepaint(window, cx); }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) { self.child.paint(window, cx) }
}

/// The member a key moves to from `at` (`next_row`'s rules: `step` 1, -1, `i32::MIN`, `i32::MAX`).
fn rove(key: &str) -> Option<i32> {
    Some(match key { "right" | "down" => 1, "left" | "up" => -1, "home" => i32::MIN, "end" => i32::MAX, _ => return None })
}

/// A control's focus (`control`), or inside a `Roving` group one of its members: a tab stop only
/// when picked (`on`; else the group's first, unless another member has the keys), the arrows
/// moving on. `pick` is its click, for a group that picks as the keys move.
pub fn member(mut e: Stateful<Div>, r: f32, on: bool, off: bool, pick: Option<Pick>, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let Some(group) = GROUP.with(|c| c.borrow().clone()) else { return if off { e } else { control(e, r, false, false, window, cx) } };
    let Some(id) = e.interactivity().element_id.clone() else { return e };
    let h = handle(&id, window, cx);
    let at = { let mut g = group.borrow_mut(); g.now.push(Member { handle: h.clone(), on, off, pick }); g.now.len() - 1 };
    // the stop: this one when picked; from the last frame's members, the first when none is (a
    // member with the keys keeps them, so Tab out and back returns to it)
    let stop = !off && {
        let g = group.borrow();
        let focused = h.is_focused(window);
        if g.had_focus { focused } else { on || (at == 0 && !g.had_on) }
    };
    let h = h.tab_stop(stop);
    if off { return e }
    let shown = visible() && h.is_focused(window);
    let g2 = group.clone();
    let mut e = e.track_focus(&h).key_context("Button")
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            if k.modifiers.modified() { return }
            let Some(step) = rove(k.key.as_str()) else { return };
            let g = g2.borrow();
            let on: Vec<bool> = g.now.iter().map(|m| !m.off).collect();
            let at = g.now.iter().position(|m| m.handle.is_focused(window));
            let Some(to) = super::menu::next_row(&on, at, step) else { return };
            let m = &g.now[to];
            window.focus(&m.handle, cx);
            show(window);
            if g.picks && let Some(p) = &m.pick {
                let ev = ClickEvent::Keyboard(KeyboardClickEvent { button: KeyboardButton::Enter, bounds: Bounds::default() });
                p(&ev, window, cx);
            }
            cx.stop_propagation();
        });
    if !shown { return e }
    let positioned = e.style().position.is_some();
    e.when(!positioned, |d| d.relative()).child(ring(r))
}

#[cfg(test)]
mod tests {
    use super::pick;

    #[test]
    fn tab_wraps_round() {
        let s = ["a", "b", "c"];
        assert_eq!(pick(&s, Some(&"a"), true), Some(1));
        assert_eq!(pick(&s, Some(&"c"), true), Some(0), "past the last: the first");
        assert_eq!(pick(&s, Some(&"a"), false), Some(2), "before the first: the last");
        assert_eq!(pick(&s, Some(&"b"), false), Some(0));
    }

    #[test]
    fn from_outside_the_first_or_last() {
        let s = ["a", "b", "c"];
        assert_eq!(pick(&s, None, true), Some(0));
        assert_eq!(pick(&s, Some(&"z"), true), Some(0), "the trap's own container: its first control");
        assert_eq!(pick(&s, Some(&"z"), false), Some(2));
        assert_eq!(pick::<&str>(&[], None, true), None);
        assert_eq!(pick(&["a"], Some(&"a"), true), Some(0), "one stop keeps it");
    }
}
