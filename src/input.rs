//! Single-line text field used for search, link URLs and the code language
//! picker. Rendering reuses the editor's rich text element.

use crate::editor::core::{next_word, prev_word};
use crate::editor::text::{LayoutCache, RichTextElement, TextSpec};
use crate::model::{Align, BlockId, RichText};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::Cell, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    field,
    [Backspace, DeleteToHome, Delete, Left, Right, SelectLeft, SelectRight, WordLeft, WordRight, SelectWordLeft, SelectWordRight, Home, End, SelectAll, Copy, Cut, Paste, Submit, ShiftSubmit, Cancel, Up, Down, Undo, Redo, Tab, ShiftTab]
);

/// `r` inside `s` on character boundaries: an input method's offsets can be stale (#505), and a
/// slice past the end panics in the window procedure, which can't unwind.
pub(crate) fn clamp_range(s: &str, r: Range<usize>) -> Range<usize> {
    let e = s.floor_char_boundary(r.end);
    s.floor_char_boundary(r.start).min(e)..e
}

pub fn bind_keys(cx: &mut App) {
    let c = Some("TextField");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("cmd-backspace", DeleteToHome, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        // ⌥← / ⌥→ move by word, ⌥⇧← / ⌥⇧→ select by word, as in any native field.
        KeyBinding::new("alt-left", WordLeft, c),
        KeyBinding::new("alt-right", WordRight, c),
        KeyBinding::new("alt-shift-left", SelectWordLeft, c),
        KeyBinding::new("alt-shift-right", SelectWordRight, c),
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("cmd-a", SelectAll, c),
        KeyBinding::new("cmd-c", Copy, c),
        KeyBinding::new("cmd-x", Cut, c),
        KeyBinding::new("cmd-v", Paste, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("shift-enter", ShiftSubmit, c),
        KeyBinding::new("escape", Cancel, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("ctrl-p", Up, c),
        KeyBinding::new("ctrl-n", Down, c),
        KeyBinding::new("tab", Tab, c),
        KeyBinding::new("shift-tab", ShiftTab, c),
        // the field's own typing, as any native field (飞书's cell editor too); `undo`
        KeyBinding::new("cmd-z", Undo, c),
        KeyBinding::new("cmd-shift-z", Redo, c),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    Changed,
    Submit,
    /// Shift+Enter (查找: previous match).
    ShiftSubmit,
    Cancel,
    Up,
    Down,
    /// Backspace with nothing to delete (an image caption selects its block).
    BackspaceEmpty,
    /// Left with a caret at the start / Right with a caret at the end.
    LeftEdge,
    RightEdge,
    /// Tab / Shift+Tab when `tab_events` is set (moving between fields).
    Tab,
    ShiftTab,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(u64::MAX - 1_000_000);

pub struct TextField {
    focus: FocusHandle,
    pub text: String,
    sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    placeholder: SharedString,
    cache: LayoutCache,
    id: BlockId,
    pub size: f32,
    pub line_height: f32,
    pub placeholder_color: Hsla,
    pub color: Hsla,
    pub align: Align,
    /// Wrap long text onto more lines instead of scrolling it.
    pub wrap: bool,
    /// Enter and pasted newlines insert line breaks; Up/Down move by line.
    pub multiline: bool,
    pub mono: bool,
    /// Fonts by run (`TextSpec::font_runs`).
    pub font_runs: Option<crate::editor::text::FontRuns>,
    /// A family of its own instead of the UI's (a table's cell: the text where the cell draws it).
    pub font: Option<&'static str>,
    /// Lines' ascent and descent (`TextSpec::metrics`).
    pub metrics: Option<(f32, f32)>,
    /// Where rows break (`TextSpec::breaks`).
    pub breaks: Option<crate::editor::text::Breaks>,
    /// `TextSpec::shift`.
    pub shift: Point<Pixels>,
    /// Longest text in chars (longer input is cut off).
    pub max_len: Option<usize>,
    /// Only digits get in, full-width ones as ASCII (number inputs, a sign-in code).
    pub digits: bool,
    /// An email address: a phone shows its email keyboard, and the full-width `。．＠` and letters a
    /// Chinese or Japanese input method may type come in as ASCII.
    pub email: bool,
    /// A secret (an access token): shown as dots, printable ASCII only, never copied out.
    pub masked: bool,
    /// Tab / Shift+Tab emit events instead of reaching the parent.
    pub tab_events: bool,
    /// Shift+Enter breaks the line in a field whose Enter submits (a table's text cell).
    pub shift_newline: bool,
    /// Draw no caret even when focused (a field that takes keys before it
    /// looks focused, like the emoji search).
    pub hide_caret: bool,
    selecting: bool,
    /// Typing hides the mouse pointer until it moves (see the editor's).
    pointer_hidden: bool,
    /// Horizontal scroll of a single-line field, shared with its text element.
    scroll: Rc<Cell<Pixels>>,
    /// What ⌘Z / ⌘⇧Z go back and forth through.
    history: History,
    /// Touch: the edit menu (粘贴, 全选…) hangs over the field, after a long press or a tap on the caret.
    /// A phone's keyboard has no paste key, so without it nothing could be pasted in (a recovery code).
    touch_menu: bool,
    /// The touch menu is the system's (iOS: its 粘贴 reads the clipboard without the 允许粘贴 prompt).
    system_menu: bool,
    /// A finger (or the mouse) is down on the field: the system menu waits for it to lift, as
    /// showing it takes the touch away from the field (UIKit cancels it), which then reads as a tap.
    held: bool,
    /// The field's window bounds, as last drawn: the touch menu hangs from them.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// The text and selection a field had before (or after) one step.
#[derive(Clone, Debug, PartialEq)]
struct Snapshot { text: String, sel: Range<usize>, reversed: bool }

/// Steps a field remembers.
const UNDO_DEPTH: usize = 100;

/// A field's steps: the state before each, and those undone.
#[derive(Default)]
struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Where the caret was left by typing: the next character typed there joins that step.
    typing_at: Option<usize>,
}

impl History {
    /// `now` is about to change at `at` (an insertion when `insert`): a new step, unless it carries on
    /// the typing just before it.
    fn remember(&mut self, now: Snapshot, at: usize, insert: bool) {
        if insert && self.typing_at == Some(at) { return; }
        self.undo.push(now);
        if self.undo.len() > UNDO_DEPTH { self.undo.remove(0); }
        self.redo.clear();
    }

    /// ⌘Z (`back`) or ⌘⇧Z from `now`: the state to show, none with nothing to go to.
    fn step(&mut self, back: bool, now: Snapshot) -> Option<Snapshot> {
        let to = if back { self.undo.pop() } else { self.redo.pop() }?;
        if back { self.redo.push(now) } else { self.undo.push(now) }
        self.typing_at = None;
        Some(to)
    }
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        TextField {
            focus: cx.focus_handle().tab_stop(true),
            text: String::new(),
            sel: 0..0,
            reversed: false,
            marked: None,
            placeholder: placeholder.into(),
            cache: Default::default(),
            id: BlockId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            // macOS's control text: 13pt.
            size: 13.,
            line_height: 20.,
            placeholder_color: Theme::text_placeholder(),
            color: Theme::text(),
            align: Align::Left,
            wrap: false,
            multiline: false,
            mono: false,
            font_runs: None,
            font: None,
            metrics: None,
            breaks: None,
            shift: Point::default(),
            max_len: None,
            digits: false,
            email: false,
            masked: false,
            tab_events: false,
            shift_newline: false,
            hide_caret: false,
            selecting: false,
            pointer_hidden: false,
            scroll: Rc::new(Cell::new(px(0.))),
            history: History::default(),
            touch_menu: false,
            system_menu: false,
            held: false,
            bounds: Rc::new(Cell::new(None)),
        }
    }

    pub fn placeholder(&self) -> &SharedString { &self.placeholder }

    pub fn set_placeholder(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = s.into();
        cx.notify();
    }

    /// New text from outside (a cell opened, a field reset): what was typed before is no longer undone.
    pub fn set_text(&mut self, s: &str, cx: &mut Context<Self>) {
        self.text = s.to_string();
        self.sel = self.text.len()..self.text.len();
        self.marked = None;
        self.forget_history();
        cx.notify();
    }

    /// `text` as the field's start, then `typed` over all of it as typing: ⌘Z goes back to `text` (a cell
    /// typed over without opening it first).
    pub fn set_text_typed_over(&mut self, text: &str, typed: &str, cx: &mut Context<Self>) {
        self.set_text(text, cx);
        self.replace(0..self.text.len(), typed, cx);
        self.history.typing_at = Some(self.sel.end);
    }

    fn forget_history(&mut self) { self.history = History::default(); }

    fn snapshot(&self) -> Snapshot { Snapshot { text: self.text.clone(), sel: self.sel.clone(), reversed: self.reversed } }

    fn remember(&mut self, at: usize, insert: bool) { let now = self.snapshot(); self.history.remember(now, at, insert); }

    /// ⌘Z (`back`) or ⌘⇧Z: false with nothing to go to.
    fn step(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        let now = self.snapshot();
        let Some(to) = self.history.step(back, now) else { return false };
        (self.text, self.sel, self.reversed) = (to.text, to.sel, to.reversed);
        self.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
        true
    }

    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.sel = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    /// Put the caret after the last character (a rendered caption opening its
    /// source has no click position to map).
    pub(crate) fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        self.sel = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    /// Selects `r` (byte offsets, clamped; a caret when empty).
    pub fn select_range(&mut self, r: Range<usize>, cx: &mut Context<Self>) {
        let (a, b) = (r.start.min(self.text.len()), r.end.min(self.text.len()));
        self.sel = a.min(b)..a.max(b);
        self.reversed = false;
        cx.notify();
    }

    /// The caret (the selection's moving end).
    pub fn caret(&self) -> usize { self.cursor() }

    /// The selection (byte offsets; empty: the caret).
    pub fn selection(&self) -> Range<usize> { self.sel.clone() }

    /// What is typed, without what an input method is still composing (the letters of 拼音
    /// before a word is chosen): what a list filters by, so it holds still while a word is
    /// picked (#563).
    pub fn query(&self) -> std::borrow::Cow<'_, str> { without_marked(&self.text, self.marked8()) }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn move_to(&mut self, o: usize, cx: &mut Context<Self>) {
        self.history.typing_at = None;
        self.sel = o..o;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, o: usize, cx: &mut Context<Self>) {
        self.history.typing_at = None;
        if self.reversed {
            self.sel.start = o;
        } else {
            self.sel.end = o;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        cx.notify();
    }

    fn prev(&self, o: usize) -> usize {
        self.text.grapheme_indices(true).rev().find_map(|(i, _)| (i < o).then_some(i)).unwrap_or(0)
    }

    fn next(&self, o: usize) -> usize {
        self.text.grapheme_indices(true).find_map(|(i, _)| (i > o).then_some(i)).unwrap_or(self.text.len())
    }

    fn replace(&mut self, range: Range<usize>, s: &str, cx: &mut Context<Self>) { self.replace_as(range, s, true, cx) }

    /// `replace`, a step of its own or joined to the typing before it; not `record`ed: a composition's
    /// end (its start was).
    fn replace_as(&mut self, range: Range<usize>, s: &str, record: bool, cx: &mut Context<Self>) {
        let range = clamp_range(&self.text, range);
        let typed = range.is_empty() && !s.is_empty() && !s.contains(['\n', '\r']);
        if record { self.remember(range.start, typed); }
        let mut s = if self.multiline { s.replace("\r\n", "\n").replace('\r', "\n") } else { s.replace(['\n', '\r'], " ") };
        if self.digits {
            // full-width digits (a Chinese or Japanese input method) count as theirs
            s = s.chars().filter_map(|c| match c { '0'..='9' => Some(c), '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32), _ => None }).collect();
        }
        if self.email {
            s = s.chars().filter(|c| !c.is_whitespace()).map(|c| match c { '。' | '．' | '｡' => '.', '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c), _ => c }).collect();
        }
        // one byte a character, so a dot (3 bytes) stands at 3× its offset (`shown`)
        if self.masked { s.retain(|c| c.is_ascii_graphic()); }
        if let Some(max) = self.max_len {
            let room = max.saturating_sub(self.text.chars().count() - self.text[range.clone()].chars().count());
            if let Some((cut, _)) = s.char_indices().nth(room) {
                s.truncate(cut);
            }
        }
        // a key's edit (Backspace, ⌘X, ⌘V…) ends a composition: its old range would outlive the text (#505)
        if record { self.marked = None; }
        self.touch_menu = false;
        self.text.replace_range(range.clone(), &s);
        let o = range.start + s.len();
        self.sel = o..o;
        self.reversed = false;
        self.history.typing_at = (typed || !record).then_some(o);
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.text.is_empty() {
            cx.emit(TextFieldEvent::BackspaceEmpty);
            return;
        }
        if self.sel.is_empty() {
            let p = self.prev(self.cursor());
            self.select_to(p, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    /// ⌘Backspace: delete from the caret back to the start of the line, matching
    /// macOS. Single-line fields (名字、搜索) have one line, so it clears the prefix.
    fn delete_to_home(&mut self, _: &DeleteToHome, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let start = self.text[..self.cursor()].rfind('\n').map_or(0, |i| i + 1);
            self.select_to(start, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let n = self.next(self.cursor());
            self.select_to(n, cx);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() && self.cursor() == 0 {
            cx.emit(TextFieldEvent::LeftEdge);
        }
        let o = if self.sel.is_empty() { self.prev(self.cursor()) } else { self.sel.start };
        self.move_to(o, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() && self.cursor() == self.text.len() {
            cx.emit(TextFieldEvent::RightEdge);
        }
        let o = if self.sel.is_empty() { self.next(self.cursor()) } else { self.sel.end };
        self.move_to(o, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let p = self.prev(self.cursor());
        self.select_to(p, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let n = self.next(self.cursor());
        self.select_to(n, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let o = if self.sel.is_empty() { prev_word(&self.text, self.cursor()) } else { self.sel.start };
        self.move_to(o, cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        let o = if self.sel.is_empty() { next_word(&self.text, self.cursor()) } else { self.sel.end };
        self.move_to(o, cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let p = prev_word(&self.text, self.cursor());
        self.select_to(p, cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let n = next_word(&self.text, self.cursor());
        self.select_to(n, cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
            self.replace(self.sel.clone(), "", cx);
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|i| i.text()) {
            self.replace(self.sel.clone(), &t, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.replace(self.sel.clone(), "\n", cx);
        }
        cx.emit(TextFieldEvent::Submit);
    }

    fn shift_submit(&mut self, _: &ShiftSubmit, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.replace(self.sel.clone(), "\n", cx);
        }
        if self.shift_newline {
            self.multiline = true;
            self.replace(self.sel.clone(), "\n", cx);
            self.multiline = false;
            return;
        }
        cx.emit(TextFieldEvent::ShiftSubmit);
    }

    /// ⌘Z / ⌘⇧Z: the field's own steps. With none left a single-line field lets the keys go on (a table's
    /// cell: nowhere, its table waits until the cell is left), a multi-line one keeps them.
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step(true, cx) && !self.multiline { cx.propagate(); }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if !self.step(false, cx) && !self.multiline { cx.propagate(); }
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        match (self.tab_events, self.multiline) {
            (true, _) => cx.emit(TextFieldEvent::Tab),
            (false, false) => cx.propagate(),
            _ => {}
        }
    }

    fn shift_tab(&mut self, _: &ShiftTab, _: &mut Window, cx: &mut Context<Self>) {
        match (self.tab_events, self.multiline) {
            (true, _) => cx.emit(TextFieldEvent::ShiftTab),
            (false, false) => cx.propagate(),
            _ => {}
        }
    }

    /// Move the caret a line up (`-1`) or down; past the first/last line it
    /// goes to the start/end.
    fn move_line(&mut self, dir: f32, cx: &mut Context<Self>) {
        let target = {
            let cache = self.cache.borrow();
            let Some(l) = cache.get(&self.id) else { return };
            let at = l.position_for(self.cursor());
            let y = at.y + l.line_height * (0.5 + dir);
            let first = l.position_for(0).y;
            let last = l.position_for(self.text.len()).y;
            if y < first {
                0
            } else if y > last + l.line_height {
                self.text.len()
            } else {
                l.index_for(point(at.x, y)).min(self.text.len())
            }
        };
        self.move_to(target, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextFieldEvent::Cancel);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.move_line(-1., cx);
        }
        cx.emit(TextFieldEvent::Up);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            return self.move_line(1., cx);
        }
        cx.emit(TextFieldEvent::Down);
    }

    fn index_for(&self, p: Point<Pixels>) -> usize {
        self.cache.borrow().get(&self.id).map(|l| l.index_for(p)).map(|i| if self.masked { i / 3 } else { i }).unwrap_or(0).min(self.text.len())
    }

    /// Offset `o` of the text in what is drawn (a masked field's dots are 3 bytes each).
    fn shown(&self, o: usize) -> usize { if self.masked { o * 3 } else { o } }

    fn on_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // touch: a tap on the caret of the field being typed in shows the edit menu, another tap hides it
        let on_caret = crate::design::touch() && self.focus.is_focused(window) && self.sel.is_empty() && ev.click_count == 1;
        let menu = std::mem::take(&mut self.touch_menu);
        self.held = true;
        window.focus(&self.focus, cx);
        // A tap in a field brings a phone's keyboard back: Android shows it only when asked, and a
        // field focused all along (the keyboard put away, or the code field after 发送) never asked (#620).
        window.request_virtual_keyboard();
        let i = self.index_for(ev.position);
        // double click: the word under the pointer (as in any text field); triple: everything. A
        // finger's brings the edit menu over what it picked out, as a long press does.
        let touch = crate::design::touch();
        if ev.click_count >= 3 { self.select_all_text(cx); self.touch_menu = touch; return; }
        if ev.click_count == 2 {
            let w = self.text.split_word_bound_indices().map(|(s, w)| s..s + w.len()).find(|r| r.contains(&i) || r.end == i && i == self.text.len());
            match w { Some(r) => self.select_range(r, cx), None => self.select_all_text(cx) }
            self.touch_menu = touch;
            return;
        }
        self.selecting = true;
        if on_caret && i == self.cursor() { self.touch_menu = !menu; cx.notify(); }
        if ev.modifiers.shift { self.select_to(i, cx) } else { self.move_to(i, cx) }
    }

    /// Touch: a long press picks out the word under the finger (the caret, in an empty field or
    /// past the text) and shows the edit menu over it.
    fn on_long_press(&mut self, p: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let i = self.index_for(p);
        self.selecting = false;
        if !self.masked && let Some(r) = self.text.split_word_bound_indices().map(|(s, w)| s..s + w.len()).find(|r| r.contains(&i) && !self.text[r.clone()].trim().is_empty()) { self.select_range(r, cx) }
        self.touch_menu = true;
        cx.notify();
    }

    /// What the touch menu offers: nothing to cut or copy at a caret or in a secret, nothing to pick
    /// out in an empty field.
    fn menu_items(&self) -> &'static [crate::editor::touch::Item] {
        use crate::editor::touch::Item::*;
        match (self.sel.is_empty(), self.text.is_empty(), self.masked) {
            (true, true, _) => &[Paste],
            (true, false, true) => &[Paste, SelectAll],
            (true, false, false) => &[Paste, Select, SelectAll],
            (false, _, true) => &[Paste, SelectAll],
            (false, _, false) => &[Cut, Copy, Paste, SelectAll],
        }
    }

    fn menu_act(&mut self, it: crate::editor::touch::Item, window: &mut Window, cx: &mut Context<Self>) {
        use crate::editor::touch::Item;
        self.touch_menu = false;
        match it {
            Item::Cut => self.cut(&Cut, window, cx),
            Item::Copy => self.copy(&Copy, window, cx),
            Item::Paste => self.paste(&Paste, window, cx),
            Item::Select => { let p = self.cursor(); if let Some(r) = self.text.split_word_bound_indices().map(|(s, w)| s..s + w.len()).find(|r| (r.contains(&p) || r.end == p) && !self.text[r.clone()].trim().is_empty()) { self.select_range(r, cx) } self.touch_menu = true }
            Item::SelectAll => { self.select_all_text(cx); self.touch_menu = true }
            Item::Delete | Item::Comment => {}
        }
        cx.notify();
    }

    /// The touch menu as the system's edit menu, over the middle of the field's top (it goes under
    /// when there is no room): false where there is none. Closed without a choice, the menu is off.
    fn show_system_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(b) = self.bounds.get() else { return false };
        let items = self.menu_items();
        let list = items.iter().map(|&it| EditMenuItem { label: it.label().into(), paste: it == crate::editor::touch::Item::Paste }).collect();
        let this = cx.entity().downgrade();
        self.system_menu = window.show_edit_menu(point(b.center().x, b.top()), list, move |i, window, cx| {
            this.update(cx, |f, cx| match i { Some(i) => f.menu_act(items[i], window, cx), None => { f.touch_menu = false; cx.notify() } }).ok();
        }, cx);
        self.system_menu
    }

    /// The touch menu over the field, from its left edge, clear of the box drawn around it (under it
    /// when there is no room above).
    fn touch_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::design::{Button, ButtonSize, Toolbar};
        let b = self.bounds.get()?;
        let mut tb = Toolbar::new(("field-touch-menu", self.id.0 as usize)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for &it in self.menu_items() {
            tb = tb.child(Button::ghost(("field-touch-menu", it as usize)).sized(ButtonSize::Sm).label(it.label()).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |f: &mut TextField, _: &MouseDownEvent, window, cx| { cx.stop_propagation(); f.menu_act(it, window, cx) }),
            ));
        }
        Some(deferred(anchored().position(point(b.left(), b.top() - px(14.))).anchor(Anchor::BottomLeft).snap_to_window_with_margin(crate::design::menu::margin()).child(tb)).with_priority(2).into_any_element())
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            let i = self.index_for(ev.position);
            self.select_to(i, cx);
        }
    }

    fn on_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        if std::mem::take(&mut self.held) { cx.notify() }
    }

    // utf16 helpers
    fn to16(&self, o: usize) -> usize { to16(&self.text, o) }
    fn range16(&self, r: &Range<usize>) -> Range<usize> { self.to16(r.start)..self.to16(r.end) }
    fn range8(&self, r: &Range<usize>) -> Range<usize> { range8(&self.text, r) }
    fn marked8(&self) -> Option<Range<usize>> { live_marked(&self.text, self.marked.clone()) }
}

// What an input method's calls do to a field's text, apart from the field so tests drive them without a
// window. Every offset from outside is clamped first: a slice past the end panics inside the window
// procedure, which can't unwind, and the app is gone (#505).

pub(crate) fn to16(s: &str, o: usize) -> usize { s[..s.floor_char_boundary(o)].encode_utf16().count() }

pub(crate) fn from16(s: &str, o16: usize) -> usize {
    let mut n = 0;
    for (i, ch) in s.char_indices() {
        if n >= o16 {
            return i;
        }
        n += ch.len_utf16();
    }
    s.len()
}

fn range8(s: &str, r: &Range<usize>) -> Range<usize> {
    let e = from16(s, r.end);
    from16(s, r.start).min(e)..e
}

/// `s` without the composition `marked` (live, from `live_marked`).
fn without_marked(s: &str, marked: Option<Range<usize>>) -> std::borrow::Cow<'_, str> {
    match marked { Some(r) if !r.is_empty() => format!("{}{}", &s[..r.start], &s[r.end..]).into(), _ => s.into() }
}

/// The composition still in the text: a stale one (the text changed under it) reads as none.
pub(crate) fn live_marked(s: &str, marked: Option<Range<usize>>) -> Option<Range<usize>> { marked.filter(|r| clamp_range(s, r.clone()) == *r) }

/// What a composition replaces: `range16` (UTF-16, the platform's), or the composition so far, or the selection.
fn compose_range(s: &str, sel: &Range<usize>, marked: Option<Range<usize>>, range16: Option<Range<usize>>) -> Range<usize> {
    clamp_range(s, range16.map(|r| range8(s, &r)).or(live_marked(s, marked)).unwrap_or(sel.clone()))
}

/// `replace_and_mark_text_in_range`: `s` in place of `compose_range`, the composition from now on;
/// the new selection (`new_sel16` within `s`, else after it) and composition.
fn compose(text: &mut String, sel: &Range<usize>, marked: Option<Range<usize>>, range16: Option<Range<usize>>, s: &str, new_sel16: Option<Range<usize>>) -> (Range<usize>, Option<Range<usize>>) {
    let r = compose_range(text, sel, marked, range16);
    text.replace_range(r.clone(), s);
    let marked = (!s.is_empty()).then(|| r.start..r.start + s.len());
    let end = r.start + s.len();
    let sel = new_sel16.map(|ns| { let base = to16(text, r.start); range8(text, &(base + ns.start..base + ns.end)) }).unwrap_or(end..end);
    (sel, marked)
}

impl EntityInputHandler for TextField {
    // a digits-only field (a sign-in code) asks a phone for its number keyboard, an email field for its email one
    fn text_input_configuration(&mut self, _: &mut Window, _: &mut Context<Self>) -> TextInputConfiguration {
        TextInputConfiguration { numeric: self.digits, email: self.email, ..Default::default() }
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range8(&range);
        actual.replace(self.range16(&r));
        Some(self.text[r].to_string())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { Some(self.text.encode_utf16().count()) }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range16(&self.sel), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked8().map(|r| self.range16(&r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, s: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.pointer_hidden = true;
        let r = compose_range(&self.text, &self.sel, self.marked.clone(), range);
        // a composition ends: its step began with it
        let composed = self.marked.take().is_some();
        self.replace_as(r, s, !composed, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        new_sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        // a composition begins: one step for all of it
        if self.marked8().is_none() {
            let r = compose_range(&self.text, &self.sel, self.marked.clone(), range.clone());
            self.remember(r.start, r.is_empty());
        }
        let (sel, marked) = compose(&mut self.text, &self.sel, self.marked.clone(), range, s, new_sel);
        (self.sel, self.marked) = (sel, marked);
        self.reversed = false;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.range8(&range);
        let cache = self.cache.borrow();
        let l = cache.get(&self.id)?;
        let a = l.position_for(self.shown(r.start));
        let b = l.position_for(self.shown(r.end));
        Some(Bounds::from_corners(a, point(b.x, b.y + l.line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to16(self.index_for(p)))
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let mut spec = TextSpec::body();
        spec.doc_font = false;
        spec.size = self.size;
        spec.line_height = self.line_height;
        spec.color = self.color;
        spec.wrap = self.wrap;
        spec.mono = self.mono;
        spec.font_runs = self.font_runs.clone();
        spec.font = self.font;
        spec.metrics = self.metrics;
        spec.breaks = self.breaks.clone();
        spec.shift = self.shift;
        let el = RichTextElement {
            id: self.id,
            text: RichText::plain(if self.masked { "•".repeat(self.text.len()) } else { self.text.clone() }),
            spec,
            align: self.align,
            placeholder: Some(crate::settings::label(self.placeholder.clone()).into()),
            placeholder_color: Some(self.placeholder_color),
            placeholder_dx: 0.,
            selection: (focused && !self.sel.is_empty()).then(|| self.shown(self.sel.start)..self.shown(self.sel.end)),
            caret: Some(self.shown(self.cursor())),
            caret_row_end: false,
            fit_content: false,
            inert: false,
            marked: if self.masked { None } else { self.marked8() },
            cache: self.cache.clone(),
            show_caret: focused && !self.hide_caret && self.sel.is_empty(),
            block_caret: false,
            line_select: false,
            highlight: None,
            found: vec![],
            spelling: vec![],
            comments: vec![],
            eq_counter: 0,
            button_edit: None,
            scroll: Some(self.scroll.clone()),
        };
        let entity = cx.entity();
        let focus = self.focus.clone();
        let pointer_hidden = self.pointer_hidden;
        let bounds = self.bounds.clone();
        let wanted = crate::design::touch() && focused && self.touch_menu;
        // the system's edit menu where there is one (moved along each frame), else one drawn here
        let wait = self.held && cfg!(target_os = "ios");
        let system = wanted && (wait || self.show_system_menu(window, cx));
        if (!system || wait) && std::mem::take(&mut self.system_menu) { window.hide_edit_menu() }
        let menu = (wanted && !system).then(|| self.touch_menu(cx)).flatten();
        div()
            .id(("text-field", self.id.0))
            .track_focus(&self.focus)
            .key_context("TextField")
            .cursor(CursorStyle::IBeam)
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_to_home))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::shift_submit))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::shift_tab))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_up))
            .when(menu.is_some(), |d| d.on_mouse_down_out(cx.listener(|f, _: &MouseDownEvent, _, cx| { f.touch_menu = false; cx.notify() })))
            .text_color(self.color)
            .child(el)
            .children(menu)
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(b, entity.clone()), cx);
                        bounds.set(Some(b));
                        if crate::design::touch() {
                            let e = entity.clone();
                            window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                                if phase != DispatchPhase::Bubble || ev.phase != TouchPhase::Started || !b.contains(&ev.position) { return }
                                e.update(cx, |f, cx| f.on_long_press(ev.position, window, cx));
                                window.prevent_default();
                                cx.stop_propagation();
                            });
                        }
                        if pointer_hidden {
                            crate::devtools::hide_cursor(cx);
                            let e = entity.clone();
                            window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    e.update(cx, |f, cx| {
                                        f.pointer_hidden = false;
                                        cx.notify();
                                    });
                                }
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    // (`test` here is GPUI's, through the glob)
    use super::*;

    fn at(text: &str) -> Snapshot { Snapshot { text: text.into(), sel: text.len()..text.len(), reversed: false } }

    /// Typing is one step until the caret moves or something else changes the text; undo and redo
    /// go back and forth through the steps; a new step drops what was undone.
    #[core::prelude::v1::test]
    fn typing_joins_one_step() {
        let mut h = History::default();
        // 「三体」 typed over with 「改过」, then 「了」 typed on: one step, back to 「三体」
        h.remember(at("三体"), 0, false);
        h.typing_at = Some(6);
        h.remember(at("改过"), 6, true);
        h.typing_at = Some(9);
        assert_eq!(h.undo.len(), 1);
        // the caret moved, then typed: a step of its own
        h.typing_at = None;
        h.remember(at("改过了"), 3, true);
        assert_eq!(h.undo.len(), 2);
        assert_eq!(h.step(true, at("改x过了")), Some(at("改过了")));
        assert_eq!(h.step(true, at("改过了")), Some(at("三体")));
        assert_eq!(h.step(true, at("三体")), None);
        assert_eq!(h.step(false, at("三体")), Some(at("改过了")));
        // a new step: the redo is gone
        h.remember(at("改过了"), 0, false);
        assert_eq!(h.step(false, at("")), None);
    }

    /// #563: a list filters by what is typed, not the 拼音 still being composed after it.
    #[core::prelude::v1::test]
    fn the_query_leaves_out_the_composition() {
        let (mut text, mut sel, mut marked) = ("笔记".to_string(), 6..6, None);
        for n in 1..=3 {
            (sel, marked) = compose(&mut text, &sel, marked, None, &"xia"[..n], Some(n..n));
        }
        assert_eq!(text, "笔记xia");
        assert_eq!((without_marked(&text, live_marked(&text, marked)).as_ref(), sel), ("笔记", 9..9));
        assert_eq!(without_marked(&text, None), "笔记xia");
    }

    /// #505: 「xia」 composing, the field emptied under it (⌘X, Backspace…), then the input method
    /// composes again with the old range still marked: no slice past the end.
    #[core::prelude::v1::test]
    fn composing_after_the_text_is_emptied() {
        let (mut text, mut sel, mut marked) = (String::new(), 0..0, None);
        for n in 1..=3 {
            (sel, marked) = compose(&mut text, &sel, marked, None, &"xia"[..n], Some(n..n));
        }
        assert_eq!((text.as_str(), &sel, &marked), ("xia", &(3..3), &Some(0..3)));
        // emptied, the composition left behind (what a key's edit did before the fix)
        text.clear();
        sel = 0..0;
        assert_eq!(live_marked(&text, marked.clone()), None);
        (sel, marked) = compose(&mut text, &sel, marked, None, "x", Some(1..1));
        assert_eq!((text.as_str(), &sel, &marked), ("x", &(1..1), &Some(0..1)));
        // offsets past the end, backwards, or inside a character, from the platform
        let back = |a, b| Range { start: a, end: b };
        let mut t = "中文".to_string();
        (sel, marked) = compose(&mut t, &(0..0), Some(2..9), Some(back(5, 1)), "x", Some(back(7, 3)));
        assert_eq!((t.as_str(), sel.start <= sel.end, sel.end <= t.len()), ("中x文", true, true));
        assert!(marked.is_some_and(|m| t.is_char_boundary(m.start) && t.is_char_boundary(m.end)));
        assert_eq!(compose_range("中文", &(9..9), Some(1..4), None), 6..6);
        assert_eq!((to16("中文", 4), from16("中文", 9), range8("中文", &back(9, 1))), (1, 6, 3..3));
        assert_eq!(clamp_range("", 1..2), 0..0);
    }
}
