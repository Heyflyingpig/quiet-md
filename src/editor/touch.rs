//! Touch editing (docs/design/mobile.md 3.1), laid out as Feishu's iOS editor
//! lays it out: handles on both ends of a selection and one edit menu hung
//! over it (no format toolbar floating there too); a bar docked on the
//! keyboard (格式 Aa, 插入, the block's menu, 图片, 待办, indents, undo / redo,
//! the keyboard away), its Aa opening the formats over it; and a tap that
//! shows a block's handle where a mouse would hover, only where the margin
//! has room for it (never over the text: a phone's page has none). Drawn by
//! GPUI, except the edit menu on iOS: the system's (UIEditMenuInteraction,
//! `Window::show_edit_menu`), whose 粘贴 reads the clipboard without iOS
//! asking 允许粘贴 every time; elsewhere it is drawn too.
//!
//! A finger on a block's handle drags the block as the mouse does (the same
//! drop line and edge scrolling); let go without moving, it opens the menu.
//!
//! Touch mode starts with a touch (a long press, a touch drag) or on iOS, and
//! ends when the mouse moves. Out of it nothing here draws or changes, so the
//! desktop stays as it is.

use super::core::{self, Pos, Selection};
use super::keymap as k;
use super::overlays::at;
use super::view::{BlockSub, Editor, Menu};
use crate::design::toolbar::TOOLBAR_H;
use crate::design::{Button, ButtonSize, Toolbar};
use crate::feishu_theme::Theme;
use crate::model::BlockId;
use gpui::*;

/// A handle's bar and the dot on its outer end.
const BAR_W: f32 = 2.;
const DOT: f32 = 10.;
/// The handle takes a finger this far beyond its dot (with the half line nearer it, a ~40pt target).
const GRAB: f32 = 14.;
/// ... and this far to either side of it.
const GRAB_SIDE: f32 = 14.;
/// The edit menu floats this far above what it points at.
const MENU_GAP: f32 = 8.;
/// A block handle (42 × 26) takes a finger this much further round it.
const GRAB_BLOCK: f32 = 9.;
/// The bar docked on the keyboard: its height (a UIToolbar's).
pub(super) const KEY_BAR_H: f32 = 44.;

pub struct Touch {
    pub on: bool,
    /// The end of the selection a finger is dragging, and how far the finger
    /// sits from that end's line (so the text under the dot isn't what counts).
    pub(super) grab: Option<(End, Point<Pixels>)>,
    /// The block whose handle a finger holds (dragging it, or a tap if it never moves).
    pub(super) block: Option<BlockId>,
    /// The edit menu shows: after a long press, a handle let go, a tap on the caret.
    pub menu: bool,
    /// The block a tap showed the handle of.
    pub handle: Option<BlockId>,
    /// On for good, the mouse notwithstanding: scripts (`FDL_TOUCH=1`, devtools
    /// builds) drive touch mode with mouse clicks.
    pub pinned: bool,
    /// What the last frame showed (focus, handle block, text drag, typing), for
    /// the diagnostic log: only changes are written.
    seen: Option<(bool, Option<BlockId>, bool, bool)>,
    /// The keyboard bar's 格式 (Aa) panel is open over it.
    pub format: bool,
    /// The Aa button's window bounds, as last drawn: the panel hangs from it.
    aa: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// A tap has put the caret down in this note (the one it opened with was not).
    pub tapped: bool,
    /// The bar's 插入 (+) and block (⠿) buttons' window bounds, as last drawn: what
    /// they open hangs from them.
    plus: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    grip: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The open slash or block menu came from the bar: it hangs over its button, clear
    /// of the keyboard whatever its height (facekee, 九宫格: the + and ⠿ menus opened
    /// at the caret, under the keyboard).
    pub from_bar: bool,
    /// The edit menu showing is the system's (iOS: its 粘贴 reads the clipboard without the
    /// 允许粘贴 prompt), and the selection it was closed over without a choice (it stays closed
    /// until the selection changes).
    system: std::rc::Rc<std::cell::Cell<bool>>,
    hushed: std::rc::Rc<std::cell::Cell<Option<(fdl_core::editor::core::Selection, bool)>>>,
    /// The system put its menu away (no choice): where the page was then, and where it was last
    /// frame. UIKit closes it on any touch, a finger scrolling the page too: once the page has moved
    /// and rests again, the menu comes back (it stayed away after a scroll).
    moved: std::rc::Rc<std::cell::Cell<Option<(gpui::ListOffset, gpui::ListOffset)>>>,
}

impl Default for Touch {
    fn default() -> Self {
        let pinned = cfg!(feature = "devtools") && std::env::var_os("FDL_TOUCH").is_some();
        Touch { on: cfg!(mobile) || pinned, grab: None, block: None, menu: false, handle: None, pinned, seen: None, format: false, aa: Default::default(), tapped: false, plus: Default::default(), grip: Default::default(), from_bar: false, system: Default::default(), hushed: Default::default(), moved: Default::default() }
    }
}

impl Touch {
    /// A touch came in. True when that turned touch mode on.
    pub fn touched(&mut self) -> bool { !std::mem::replace(&mut self.on, true) }
    /// The mouse moved: touch mode ends and takes its handles and menu with it.
    /// True when there was something to take.
    /// A gesture asked for the menu: one closed over the same selection before comes back.
    pub(super) fn hushed_clear(&self) { self.hushed.set(None); self.moved.set(None) }

    pub fn moused(&mut self) -> bool {
        if !self.on || self.pinned { return false }
        // (a system menu showing is still put away at the next frame)
        *self = Touch { on: false, grab: None, block: None, menu: false, handle: None, pinned: false, seen: None, format: false, aa: Default::default(), tapped: false, plus: Default::default(), grip: Default::default(), from_bar: false, system: self.system.clone(), hushed: Default::default(), moved: Default::default() };
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End { Start, End }

/// The selection while `end` of it (`ordered`: start, end in document order)
/// is dragged: the other end stays put, the dragged one moves, as a
/// shift-click moves the head. Dragged past the other end, it just keeps going.
pub fn grab((s, e): (Pos, Pos), end: End) -> Selection {
    match end { End::Start => Selection { anchor: e, head: s }, End::End => Selection { anchor: s, head: e } }
}

/// What letting go of a held block handle does: drop the blocks where the
/// line shows, or (it never moved) open the handle's menu, as a click would;
/// a cancelled touch does neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release { Drop, Menu, Cancel }

pub fn release(phase: TouchPhase, started: bool) -> Release {
    match (phase, started) {
        (TouchPhase::Ended, true) => Release::Drop,
        (TouchPhase::Ended, false) => Release::Menu,
        _ => Release::Cancel,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item { Cut, Copy, Paste, Select, SelectAll, Delete, Comment }

/// What the edit menu offers over whole blocks picked out (a text block's: pictures,
/// files and tables have bars of their own).
pub fn block_items(read_only: bool) -> &'static [Item] {
    if read_only { &[Item::Copy, Item::Comment] } else { &[Item::Cut, Item::Copy, Item::Comment, Item::Delete] }
}

/// What the edit menu offers: a caret has nothing to cut or copy, a
/// read-only page nothing to change (a comment is not a change).
pub fn items(read_only: bool, caret: bool) -> &'static [Item] {
    match (read_only, caret) {
        (true, true) => &[Item::SelectAll],
        (true, false) => &[Item::Copy, Item::Comment, Item::SelectAll],
        (false, true) => &[Item::Paste, Item::Select, Item::SelectAll],
        (false, false) => &[Item::Cut, Item::Copy, Item::Paste, Item::Comment, Item::SelectAll],
    }
}

impl Item {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Item::Cut => crate::settings::text("剪切"),
            Item::Copy => crate::settings::text("复制"),
            Item::Paste => crate::settings::text("粘贴"),
            Item::Select => crate::settings::tr("选择", "Select"),
            Item::SelectAll => crate::settings::text("全选"),
            Item::Delete => crate::settings::text("删除"),
            Item::Comment => crate::settings::text("评论"),
        }
    }
}

/// A tap on a block menu row that opens its submenu `s`, which a mouse opens
/// by hovering. Out of touch mode it does nothing and lets the press through.
pub(super) fn tap_sub(cx: &Context<Editor>, s: BlockSub) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |e: &mut Editor, _: &MouseDownEvent, _, cx| {
        if !e.touch.on { return }
        cx.stop_propagation();
        if let Some(Menu::Block { sub, .. }) = &mut e.menu { *sub = Some(s); cx.notify() }
    })
}

impl Editor {
    /// A touch came in (any phase of a long press, a touch drag starting).
    pub(super) fn touched(&mut self, cx: &mut Context<Self>) {
        if self.touch.touched() { cx.notify() }
    }

    /// The selection's two handles: (which end, window bounds of its bar).
    fn sel_bars(&self) -> Option<[(End, Bounds<Pixels>); 2]> {
        if !self.touch.on || self.core.sel.is_collapsed() || self.core.cell_sel.is_some() || self.core.in_block_mode() { return None }
        let (s, e) = self.core.ordered();
        let (sp, slh) = self.point_of(s)?;
        let (ep, elh) = self.point_of(e)?;
        Some([(End::Start, Bounds::new(sp, size(px(BAR_W), slh))), (End::End, Bounds::new(ep, size(px(BAR_W), elh)))])
    }

    /// The handle a touch starting at `p` takes, if any.
    fn handle_under(&self, p: Point<Pixels>) -> Option<(End, Point<Pixels>)> {
        // round the dot's end only, as Android's and iOS's own handles: the whole line and more round
        // it took a long press on the word beside the selection or on the line under it (nothing
        // happened, the handle held still: one of the times there was no menu)
        self.sel_bars()?.into_iter()
            .filter(|(end, b)| {
                let half = b.size.height / 2.;
                let (top, bottom) = match end { End::Start => (b.top() - px(GRAB), b.top() + half), End::End => (b.bottom() - half, b.bottom() + px(GRAB)) };
                Bounds::from_corners(point(b.left() - px(GRAB_SIDE), top), point(b.right() + px(GRAB_SIDE), bottom)).contains(&p)
            })
            .min_by(|(_, a), (_, b)| (a.center() - p).magnitude().total_cmp(&(b.center() - p).magnitude()))
            .map(|(end, b)| (end, b.center() - p))
    }

    /// A finger on a selection handle: its end follows the finger (the page
    /// scrolls at its edges, as a text drag does), and letting go brings the menu.
    pub(super) fn on_touch_drag(&mut self, ev: &TouchDragEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.phase {
            TouchPhase::Started => {
                self.touched(cx);
                let under = self.handle_under(ev.start_position);
                let block = under.is_none().then(|| self.block_handle_under(ev.start_position)).flatten();
                log::info!("touch: drag starts {:?} on handle {:?}, block handle {:?}", ev.start_position, under.map(|(e, _)| e), block);
                if let Some(id) = block {
                    self.press_handle(id, ev.start_position);
                    // Columns and grids have a handle but don't move.
                    if self.block_drag.is_none() { return }
                    self.touch.block = Some(id);
                    self.touch.menu = false;
                    window.prevent_default();
                    cx.stop_propagation();
                    return cx.notify();
                }
                let Some((end, off)) = under else { return };
                self.core.sel = grab(self.core.ordered(), end);
                self.touch.grab = Some((end, off));
                self.touch.menu = false;
                self.dragging = true;
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
            TouchPhase::Moved if self.touch.block.is_some() => self.block_drag_move(ev.position, true, window, cx),
            TouchPhase::Moved => if let Some((_, off)) = self.touch.grab { self.drag_to(ev.position + off, cx) },
            TouchPhase::Ended | TouchPhase::Cancelled if self.touch.block.is_some() => {
                let Some(id) = self.touch.block.take() else { return };
                let started = self.block_drag.as_ref().is_some_and(|d| d.started);
                log::info!("touch: block handle let go {:?}: {:?}", ev.phase, release(ev.phase, started));
                match release(ev.phase, started) {
                    Release::Drop => self.end_block_drag(Some(ev.position), window, cx),
                    Release::Menu => { self.block_drag = None; self.toggle_block_menu(id, false, window, cx) }
                    Release::Cancel => { self.block_drag = None; self.toolbar_hidden = false; cx.notify() }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if let Some((_, off)) = self.touch.grab.take() {
                    if ev.phase == TouchPhase::Ended { self.drag_to(ev.position + off, cx) }
                    self.end_drag(None, cx);
                    self.touch.menu = true;
                    self.touch.hushed.set(None);
                    cx.notify();
                }
            }
        }
    }

    /// The shown block handle a finger landing at `p` holds (not the one of an
    /// empty line, which only adds).
    fn block_handle_under(&self, p: Point<Pixels>) -> Option<BlockId> {
        let id = self.handle_block()?;
        if self.is_empty_line(id) { return None }
        self.handle_rect(id, false).is_some_and(|r| r.dilate(px(GRAB_BLOCK)).contains(&p)).then_some(id)
    }

    /// A tap coming down in touch mode, before anything can return early:
    /// the block under it (or right of it, a tap in the margin) shows its
    /// handle, as a pointer arriving there would; the pointer "moved", so a
    /// past edit no longer hides it; and the keyboard is asked for, from
    /// within the gesture as UIKit wants.
    pub(super) fn touch_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.touch.on { return }
        self.typing = false;
        self.touch.handle = self.hover_target(ev.position);
        if !self.read_only { window.request_virtual_keyboard(); }
        log::info!("touch: down {:?} x{} focused={:?} handle={:?} of {} targets", ev.position, ev.click_count, window.focused(cx), self.touch.handle, self.handle_targets.len());
    }

    /// The tap placed the caret or selected: a tap on the caret where it
    /// already was (`was`: the caret before, while it showed) and where an earlier
    /// tap put it, or a double or triple tap's word or line, brings the menu. The
    /// caret a note opens with (its start, the first tap landing there) is not one
    /// the person put down: no menu (facekee: 「每次进点去，都有这个菜单」).
    pub(super) fn touch_tap(&mut self, was: Option<Pos>, taps: usize, window: &Window, cx: &App) {
        if !self.touch.on { return }
        let caret = self.core.sel.is_collapsed();
        self.touch.menu = if caret { self.touch.tapped && was.is_some() && Some(self.core.sel.head) == was } else { taps >= 2 };
        if self.touch.menu { self.touch.hushed.set(None) }
        self.touch.tapped = true;
        log::info!("touch: placed {:?} menu={} focused={:?} dragging={}", self.core.sel, self.touch.menu, window.focused(cx), self.dragging);
    }

    /// The tap's release reached the editor.
    pub(super) fn touch_up(&mut self, ev: &MouseUpEvent, window: &Window, cx: &App) {
        if self.touch.on { log::info!("touch: up {:?} focused={:?}", ev.position, window.focused(cx)) }
    }

    /// Diagnostic log (iOS bring-up): each frame whose focus, shown handle,
    /// text drag or typing differs from the last one's, with who has focus.
    pub(super) fn touch_frame(&mut self, focused: bool, window: &Window, cx: &App) {
        if !self.touch.on { return }
        let now = (focused, self.handle_block(), self.dragging, self.typing);
        if self.touch.seen != Some(now) {
            self.touch.seen = Some(now);
            log::info!("touch: frame focused={} (window: {:?}) handle={:?} (tapped {:?}) dragging={} typing={}", now.0, window.focused(cx), now.1, self.touch.handle, now.2, now.3);
        }
    }

    /// 选择: the word at the caret, as a long press would.
    fn select_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let h = self.core.sel.head;
        let text = self.core.text_of(h.block).map(|t| t.text.clone()).unwrap_or_default();
        if text.is_empty() { return }
        let r = core::word_at(&text, h.offset);
        self.set_caret(Pos::new(h.block, r.start), false);
        self.core.sel.head = Pos::new(h.block, r.end);
        self.touch.menu = true;
        self.touch.hushed.set(None);
        self.restart_blink(window, cx);
    }

    /// The handles and the edit menu, over the page (empty out of touch mode).
    pub(super) fn touch_layers(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if !self.touch.on || !self.focus.is_focused(window) { self.hide_system_menu(window); return out }
        // Under a menu (拼写's, held on a flagged word) the handles would draw over it.
        if let Some(bars) = self.sel_bars().filter(|_| self.menu.is_none()) {
            for (end, b) in bars {
                // The dot sits on the outer end: above the start, below the end.
                let dot = div().absolute().left(px((BAR_W - DOT) / 2.)).size(px(DOT)).rounded_full().bg(Theme::primary());
                let dot = if end == End::Start { dot.top(px(-DOT + 1.)) } else { dot.bottom(px(-DOT + 1.)) };
                let el = div().relative().w(px(BAR_W)).h(b.size.height).bg(Theme::primary()).child(dot);
                out.push(at(self.rel(b.origin), Anchor::TopLeft, el));
            }
        }
        out.extend(self.loupe(window));
        out.extend(self.touch_menu(window, cx));
        out.extend(self.key_bar(window, cx));
        out.extend(self.format_panel(window, cx));
        out
    }

    /// The keyboard bar's top, in window coordinates, while it shows: touch mode,
    /// this note being written in, the on-screen keyboard up (which covers the
    /// window's foot, `ime`, rather than shrinking it).
    pub(super) fn key_bar_top(&self, window: &Window) -> Option<Pixels> {
        let ime = window.insets().ime.bottom;
        (self.touch.on && !self.read_only && ime > px(0.) && self.focus.is_focused(window)).then(|| window.viewport_size().height - ime - px(KEY_BAR_H))
    }

    /// The bar on the keyboard, as Feishu's: 格式 (Aa, the formats over it), 插入 (the
    /// slash menu at the caret), the caret block's menu, 待办, indent and outdent,
    /// undo and redo, and the keyboard put away at its right end. It scrolls sideways
    /// when the window is too narrow for it all.
    fn key_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let top = self.key_bar_top(window)?;
        let vw = window.viewport_size().width;
        let v = self.list.viewport_bounds();
        let (left, w) = (v.left(), (v.right() - v.left()).min(vw));
        let tool = |id: &'static str, icon: &'static str| Button::ghost(id).sized(ButtonSize::Tool).editor_icon(icon);
        let act = |a: Box<dyn Action>| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                e.touch.format = false;
                window.dispatch_action(a.boxed_clone(), cx);
                cx.notify();
            })
        };
        let aa = self.touch.aa.clone();
        let format = Button::ghost("kb-format").sized(ButtonSize::Tool).label("Aa").selected(self.touch.format).has_popup()
            .child(canvas(move |b, _, _| aa.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, cx.listener(|e: &mut Editor, _: &MouseDownEvent, _, cx| { cx.stop_propagation(); e.touch.format = !e.touch.format; cx.notify(); }));
        let bounds = |c: &std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>| { let c = c.clone(); canvas(move |b, _, _| c.set(Some(b)), |_, _, _, _| {}).absolute().inset_0() };
        let insert = tool("kb-insert", "plus").child(bounds(&self.touch.plus)).on_mouse_down(MouseButton::Left, cx.listener(|e: &mut Editor, _: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            e.touch.format = false;
            e.insert_slash(window, cx);
            e.touch.from_bar = e.slash.is_some();
        }));
        let block = tool("kb-block", "grip-vertical").child(bounds(&self.touch.grip)).on_mouse_down(MouseButton::Left, cx.listener(|e: &mut Editor, _: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            e.touch.format = false;
            let b = e.core.ordered().0.block;
            if b != core::TITLE { e.toggle_block_menu(b, false, window, cx); }
            e.touch.from_bar = e.menu.is_some();
        }));
        let away = tool("kb-hide", "keyboard").on_mouse_down(MouseButton::Left, cx.listener(|e: &mut Editor, _: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            e.touch.format = false;
            e.step_aside(window, cx);
            window.dismiss_virtual_keyboard();
        }));
        let tools = div().id("kb-tools").flex_1().min_w_0().h_full().flex().items_center().gap(px(2.)).overflow_x_scroll()
            .child(format)
            .child(insert)
            .child(block)
            // 图片 on the bar itself, used too often for the + menu (#636)
            .child(tool("kb-image", "image").on_mouse_down(MouseButton::Left, cx.listener(|e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                e.touch.format = false;
                e.pick_image(window, cx);
            })))
            .child(tool("kb-todo", "todo").on_mouse_down(MouseButton::Left, act(Box::new(k::TurnTodo))))
            .child(tool("kb-indent", "indent-increase").on_mouse_down(MouseButton::Left, act(Box::new(k::Tab))))
            .child(tool("kb-outdent", "indent-decrease").on_mouse_down(MouseButton::Left, act(Box::new(k::ShiftTab))))
            .child(tool("kb-undo", "undo").on_mouse_down(MouseButton::Left, act(Box::new(k::Undo))))
            .child(tool("kb-redo", "redo").on_mouse_down(MouseButton::Left, act(Box::new(k::Redo))));
        let bar = div().id("key-bar").w(w).h(px(KEY_BAR_H)).px(px(6.)).flex().items_center().gap(px(2.))
            .bg(crate::design::color::background()).border_t_1().border_color(crate::design::color::border()).occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(tools)
            .child(div().w(px(1.)).h(px(20.)).flex_none().bg(crate::design::color::border()))
            .child(away);
        Some(at(self.rel(point(left, top)), Anchor::TopLeft, bar))
    }

    /// The keyboard bar's 格式 panel, hung over its Aa (side top, as shadcn's popovers
    /// hang): the marks on the selection, then what the block is turned into. Each
    /// button runs the shortcut's action, on the selection or the caret's block.
    fn format_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.touch.format || self.key_bar_top(window).is_none() { return None }
        let b = self.touch.aa.get()?;
        let act = |a: Box<dyn Action>, keep: bool| {
            cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                // a mark stays open for the next one; turning the block into another closes it
                if !keep { e.touch.format = false; }
                window.dispatch_action(a.boxed_clone(), cx);
                cx.notify();
            })
        };
        let kind = self.core.kind_of(self.core.ordered().0.block).cloned();
        let mark = |id: &'static str, icon: &'static str, a: Box<dyn Action>, on: bool| crate::design::Toggle::new(id).editor_icon(icon).pressed(on).on_mouse_down(MouseButton::Left, act(a, true));
        let turn = |id: &'static str, icon: &'static str, a: Box<dyn Action>, on: bool| Button::ghost(id).sized(ButtonSize::Tool).editor_icon(icon).selected(on).on_mouse_down(MouseButton::Left, act(a, false));
        let is = |f: fn(&crate::model::BlockKind) -> bool| kind.as_ref().is_some_and(f);
        use crate::model::BlockKind as K;
        let marks = div().flex().items_center().gap(px(2.))
            .child(mark("kf-b", "bold", Box::new(k::Bold), self.mark_active(|m| m.bold)))
            .child(mark("kf-i", "italic", Box::new(k::Italic), self.mark_active(|m| m.italic)))
            .child(mark("kf-u", "underline", Box::new(k::Underline), self.mark_active(|m| m.underline)))
            .child(mark("kf-s", "strikethrough", Box::new(k::Strike), self.mark_active(|m| m.strike)))
            .child(mark("kf-code", "code", Box::new(k::InlineCode), self.mark_active(|m| m.code)))
            .child(mark("kf-link", "link", Box::new(k::Link), false));
        let heads = div().flex().items_center().gap(px(2.))
            .child(turn("kf-text", "type", Box::new(k::TurnText), is(|k| matches!(k, K::Text))))
            .child(turn("kf-h1", "heading-1", Box::new(k::TurnH1), is(|k| matches!(k, K::Heading { level: 1, .. }))))
            .child(turn("kf-h2", "heading-2", Box::new(k::TurnH2), is(|k| matches!(k, K::Heading { level: 2, .. }))))
            .child(turn("kf-h3", "heading-3", Box::new(k::TurnH3), is(|k| matches!(k, K::Heading { level: 3, .. }))));
        let lists = div().flex().items_center().gap(px(2.))
            .child(turn("kf-bullet", "list", Box::new(k::TurnBullet), is(|k| matches!(k, K::Bullet))))
            .child(turn("kf-ordered", "list-ordered", Box::new(k::TurnOrdered), is(|k| matches!(k, K::Ordered { .. }))))
            .child(turn("kf-todo", "todo", Box::new(k::TurnTodo), is(|k| matches!(k, K::Todo { .. }))))
            .child(turn("kf-quote", "quote", Box::new(k::TurnQuote), is(|k| matches!(k, K::Quote))))
            .child(turn("kf-code-block", "braces", Box::new(k::TurnCode), is(|k| matches!(k, K::Code { .. }))));
        let panel = crate::design::Popover::new("key-format").padded().occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex().flex_col().gap(px(6.)).child(marks).child(crate::design::MenuSeparator::new()).child(heads).child(lists));
        Some(at(self.rel(point(b.left(), b.top() - px(4.))), Anchor::BottomLeft, panel))
    }

    /// Where a menu the bar opened hangs: over its button (`grip`: ⠿, else +), side top
    /// as the Aa panel hangs, its bottom 4pt above the bar; and the height it has up to
    /// the window's top bar. None when the menu didn't come from the bar or the bar is down.
    pub(super) fn bar_hang(&self, grip: bool, window: &Window) -> Option<(Point<Pixels>, f32)> {
        if !self.touch.from_bar { return None }
        let top = self.key_bar_top(window)?;
        let b = if grip { self.touch.grip.get() } else { self.touch.plus.get() }?;
        let ceiling = f32::from(window.insets().safe_area.top) + 8.;
        Some((point(b.left(), top - px(4.)), (f32::from(top) - 4. - ceiling).max(0.)))
    }

    /// 插入: the slash menu at the caret, as typing "/" there opens it (after a space
    /// when the caret follows a word, which "/" alone would join).
    fn insert_slash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let h = self.core.sel.head;
        if h.block == core::TITLE || !self.core.sel.is_collapsed() { return }
        let before = self.core.text_of(h.block).map(|t| t.text[..h.offset.min(t.text.len())].to_string()).unwrap_or_default();
        let s = if before.is_empty() || before.ends_with(char::is_whitespace) { "/" } else { " /" };
        EntityInputHandler::replace_text_in_range(self, None, s, window, cx);
    }

    /// The loupe: while a finger drags a selection's end (a handle, or on from a long
    /// press) it covers the text it moves through, so the line shows again above it,
    /// larger, with the caret where the end is. GPUI cannot magnify what is drawn, so
    /// this is the line's plain text around the end rather than a lens over the page.
    fn loupe(&self, window: &Window) -> Option<AnyElement> {
        if self.touch.grab.is_none() && !self.long_press { return None }
        let head = self.core.sel.head;
        let (hp, lh) = self.point_of(head)?;
        let text = &self.core.text_of(head.block)?.text;
        if !text.is_char_boundary(head.offset.min(text.len())) { return None }
        let (before, after) = text.split_at(head.offset.min(text.len()));
        // A dozen characters each side, without the line breaks inside a block.
        let clean = |s: String| s.replace(['\n', '\u{2028}'], " ");
        let b: String = clean(before.chars().rev().take(14).collect::<Vec<_>>().into_iter().rev().collect());
        let a: String = clean(after.chars().take(14).collect());
        let (w, h) = (188., 44.);
        let size = (crate::editor_theme::body_size() * 1.2).round();
        let vw = f32::from(window.viewport_size().width);
        let x = (f32::from(hp.x) - w / 2.).clamp(8., (vw - w - 8.).max(8.));
        // Above the line, clear of the finger; under it when the line is at the top.
        let above = hp.y - px(h + 14.) >= self.list.viewport_bounds().top();
        let y = if above { hp.y - px(h + 14.) } else { hp.y + lh + px(28.) };
        let side = || div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().flex();
        let el = div().w(px(w)).h(px(h)).rounded_full().bg(crate::design::color::popover()).border_1().border_color(crate::design::color::border())
            .shadow(crate::design::shadow::popover()).overflow_hidden().flex().items_center().px(px(14.))
            .text_size(px(size)).text_color(Theme::text())
            .child(side().justify_end().child(crate::editor_ui::ui_text(b)))
            .child(div().flex_none().w(px(2.)).h(px(size + 6.)).mx(px(1.)).rounded_full().bg(Theme::primary()))
            .child(side().child(crate::editor_ui::ui_text(a)));
        Some(at(self.rel(point(px(x), y)), Anchor::TopLeft, el))
    }

    /// The edit menu hung over what is picked out (Feishu's: one menu, no format
    /// toolbar beside it; the formats are the keyboard bar's Aa): over a selection
    /// once it settles (not while a handle or a long press is dragging it), over
    /// whole text blocks picked out, over the caret when it is tapped again. Centred
    /// on what it points at, above it, below when there is no room above.
    fn touch_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let system = std::cell::Cell::new(false);
        let drawn = self.touch_menu_at(window, &system, cx);
        if !system.get() { self.hide_system_menu(window) }
        drawn
    }

    fn hide_system_menu(&self, window: &Window) {
        if self.touch.system.replace(false) { window.hide_edit_menu() }
    }

    fn touch_menu_at(&self, window: &Window, system: &std::cell::Cell<bool>, cx: &mut Context<Self>) -> Option<AnyElement> {
        // a menu closed over a selection (复制, or dismissed) stays closed only while that selection
        // does: any other, a caret too, ends it, before anything below returns early (it lasted
        // past a tap elsewhere, and a long press on the same word again brought no menu: facekee's
        // 「少部分情况会触发弹出菜单」)
        let here = (self.core.sel, self.core.in_block_mode() && !self.core.selected_blocks().is_empty());
        if self.touch.hushed.get().is_some_and(|h| h != here) { self.touch.hushed_clear() }
        if self.touch.grab.is_some() || self.long_press || self.dragging || self.menu.is_some() || self.slash.is_some() || self.touch.format { return None }
        let blocks = self.core.in_block_mode().then(|| self.core.selected_blocks()).filter(|b| !b.is_empty());
        // pictures, files and tables picked out have bars of their own
        if blocks.as_ref().is_some_and(|b| b.iter().any(|id| !self.core.kind_of(*id).is_some_and(|k| k.has_text()))) { return None }
        let caret = self.core.sel.is_collapsed() && blocks.is_none();
        if self.core.cell_sel.is_some() || (caret && !self.touch.menu) { return None }
        // closed over this selection without a choice: closed until it changes
        if self.touch.hushed.get() == Some(here) {
            let (at, last) = self.touch.moved.get()?;
            let top = self.list.logical_scroll_top();
            if top != at && top == last { self.touch.hushed_clear() } else {
                self.touch.moved.set(Some((at, top)));
                if top != at { window.request_animation_frame() }
                return None
            }
        }
        let (top, bottom, cx_x) = match &blocks {
            Some(ids) => {
                let (first, last) = (self.block_rect(ids[0])?, self.block_rect(*ids.last()?)?);
                (first.top(), last.bottom(), first.center().x)
            }
            None => {
                let (s, e) = self.core.ordered();
                let (sp, slh) = self.point_of(s)?;
                let (ep, elh) = self.point_of(e)?;
                // one line: the middle of the words; more: the middle of the page
                let v = self.list.viewport_bounds();
                let x = if (sp.y - ep.y).abs() < slh / 2. { (sp.x + ep.x) / 2. } else { v.center().x };
                (sp.y, ep.y + elh, x)
            }
        };
        let view_top = self.list.viewport_bounds().top();
        let view_bottom = self.key_bar_top(window).unwrap_or(self.list.viewport_bounds().bottom());
        let above = top - px(MENU_GAP + TOOLBAR_H) >= view_top;
        let (y, corner) = if above || bottom + px(MENU_GAP + TOOLBAR_H) > view_bottom { (top - px(MENU_GAP), Anchor::BottomCenter) } else { (bottom + px(MENU_GAP), Anchor::TopCenter) };
        let list = match &blocks { Some(_) => block_items(self.read_only), None => items(self.read_only, caret) };
        // the system's edit menu where there is one, over the top of what it points at (it goes
        // under by itself when there is no room); moved along each frame
        let entries = list.iter().map(|&it| gpui::EditMenuItem { label: it.label().into(), paste: it == Item::Paste }).collect();
        let this = cx.entity().downgrade();
        if window.show_edit_menu(point(cx_x, top), entries, move |i, window, cx| {
            this.update(cx, |e, cx| match i {
                Some(i) => e.touch_act(list[i], window, cx),
                None => {
                    let top = e.list.logical_scroll_top();
                    e.touch.menu = false; e.touch.hushed.set(Some(here)); e.touch.moved.set(Some((top, top))); cx.notify()
                }
            }).ok();
        }, cx) { self.touch.system.set(true); system.set(true); return None }
        let mut tb = Toolbar::new("touch-menu").on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for &it in list {
            tb = tb.child(Button::ghost(("touch-menu", it as usize)).sized(ButtonSize::Sm).label(it.label()).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |e: &mut Editor, _: &MouseDownEvent, window, cx| { cx.stop_propagation(); e.touch_act(it, window, cx) }),
            ));
        }
        // `at` keeps it in the window.
        Some(at(self.rel(point(cx_x, y)), corner, tb))
    }

    /// An edit menu item chosen: the shortcuts' actions, which act on blocks picked out as on text.
    fn touch_act(&mut self, it: Item, window: &mut Window, cx: &mut Context<Self>) {
        self.touch.menu = false;
        match it {
            Item::Cut => window.dispatch_action(Box::new(k::Cut), cx),
            // Copied: the menu goes, the words stay picked out (as the system's own text fields
            // do); it comes back once the selection changes or the words are tapped.
            Item::Copy => {
                window.dispatch_action(Box::new(k::Copy), cx);
                let blocks = self.core.in_block_mode() && !self.core.selected_blocks().is_empty();
                self.touch.hushed.set(Some((self.core.sel, blocks)));
            }
            Item::Paste => window.dispatch_action(Box::new(k::Paste), cx),
            Item::Delete => window.dispatch_action(Box::new(k::Backspace), cx),
            Item::SelectAll => { window.dispatch_action(Box::new(k::SelectAll), cx); self.touch.menu = true }
            Item::Select => self.select_word(window, cx),
            Item::Comment => self.start_comment(window, cx),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's `test` would shadow `#[test]`.
    use super::{End, Item, Release, Touch, block_items, grab, items, release};
    use gpui::TouchPhase;
    use super::core::{self, Pos, Selection};
    use crate::model::BlockId;

    fn p(b: u64, o: usize) -> Pos { Pos::new(BlockId(b), o) }

    #[test]
    fn touch_mode_starts_with_a_touch_and_ends_with_the_mouse() {
        let mut t = Touch { on: false, pinned: false, ..Touch::default() };
        assert!(!t.moused() && !t.on);
        assert!(t.touched() && t.on);
        assert!(!t.touched());
        t.menu = true;
        t.handle = Some(BlockId(3));
        assert!(t.moused());
        assert!(!t.on && !t.menu && t.handle.is_none() && t.grab.is_none());
        // Pinned on (scripts): the mouse doesn't end it.
        let mut t = Touch { on: true, pinned: true, ..Touch::default() };
        assert!(!t.moused() && t.on);
    }

    #[test]
    fn a_dragged_handle_moves_its_end_and_keeps_the_other() {
        // One block, 2..5: the end handle moves the head, the start stays.
        let s = grab((p(1, 2), p(1, 5)), End::End);
        assert_eq!((s.anchor, s.head), (p(1, 2), p(1, 5)));
        // The start handle: the end is the anchor now.
        let s = grab((p(1, 2), p(1, 5)), End::Start);
        assert_eq!((s.anchor, s.head), (p(1, 5), p(1, 2)));
        // Whichever way the selection was made.
        let mut c = core::Core::new(crate::docxml::parse("<title>t</title>\n<p>甲乙丙丁戊</p>\n<p>己庚辛</p>\n").unwrap());
        let ids: Vec<BlockId> = c.doc.blocks.iter().map(|b| b.id).collect();
        c.sel = Selection { anchor: Pos::new(ids[0], 9), head: Pos::new(ids[0], 3) };
        c.sel = grab(c.ordered(), End::End);
        assert_eq!((c.sel.anchor, c.sel.head), (Pos::new(ids[0], 3), Pos::new(ids[0], 9)));
        // Across blocks, then back past the other end: the anchor never moves.
        c.sel.head = Pos::new(ids[1], 6);
        assert_eq!(c.ordered(), (Pos::new(ids[0], 3), Pos::new(ids[1], 6)));
        c.sel = grab(c.ordered(), End::Start);
        assert_eq!(c.sel.anchor, Pos::new(ids[1], 6));
        c.sel.head = Pos::new(ids[1], 3);
        assert_eq!(c.ordered(), (Pos::new(ids[1], 3), Pos::new(ids[1], 6)));
        // The start handle dragged below the end: now it is the end that moves.
        c.sel = Selection { anchor: Pos::new(ids[0], 3), head: Pos::new(ids[0], 6) };
        c.sel = grab(c.ordered(), End::Start);
        c.sel.head = Pos::new(ids[1], 3);
        assert_eq!(c.ordered(), (Pos::new(ids[0], 6), Pos::new(ids[1], 3)));
    }

    #[test]
    fn the_menu_offers_what_applies() {
        assert_eq!(items(false, false), [Item::Cut, Item::Copy, Item::Paste, Item::Comment, Item::SelectAll]);
        assert_eq!(items(false, true), [Item::Paste, Item::Select, Item::SelectAll]);
        assert_eq!(items(true, false), [Item::Copy, Item::Comment, Item::SelectAll]);
        assert_eq!(items(true, true), [Item::SelectAll]);
        assert_eq!(block_items(false), [Item::Cut, Item::Copy, Item::Comment, Item::Delete]);
        assert_eq!(block_items(true), [Item::Copy, Item::Comment]);
    }

    #[test]
    fn a_held_block_handle_drops_once_moved_and_otherwise_opens_its_menu() {
        assert_eq!(release(TouchPhase::Ended, true), Release::Drop);
        assert_eq!(release(TouchPhase::Ended, false), Release::Menu);
        assert_eq!(release(TouchPhase::Cancelled, true), Release::Cancel);
        assert_eq!(release(TouchPhase::Cancelled, false), Release::Cancel);
    }
}
