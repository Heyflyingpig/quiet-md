//! A comment at a glance (思源's, asked for by 晚茶与夏): the pointer resting on commented words for
//! 300ms brings up a small card under them (`design::hang`) — who wrote it and when, its first lines,
//! how many replies, 回复 and 解决; a click on it opens the thread in the pane. The card stays while
//! the pointer is on it. With the pane showing, the words light their card there instead. On a phone
//! a long press on the words brings it up, a tap elsewhere puts it away.

use super::view::Editor;
use crate::design::{color, Avatar, Button, ButtonSize, Popover};
use crate::settings::tr;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::time::Duration;

const SHOW: Duration = Duration::from_millis(300);
const HIDE: Duration = Duration::from_millis(200);
const W: f32 = 300.;

#[derive(Default)]
pub struct Peek {
    /// The thread whose words are under the pointer.
    target: Option<String>,
    /// The thread the card shows.
    pub(super) shown: Option<String>,
    /// The pointer on the card.
    over: bool,
    /// The card's thread lit in the pane by its words (not by its card).
    lit: bool,
    pending: Option<(Option<String>, Task<()>)>,
    /// Counts appearances (the fade restarts).
    n: u64,
}

impl Editor {
    /// The thread whose underlined words are at `p` (the shortest, where threads overlap).
    fn comment_under(&self, p: Point<Pixels>) -> Option<String> {
        let cache = self.cache.borrow();
        for (id, l) in cache.iter() {
            if !l.bounds.contains(&p) { continue }
            let Some(t) = self.core.text_of(*id) else { continue };
            for (r, m) in t.spans() {
                if m.comments.is_empty() || !l.rects_for(r.clone()).iter().any(|b| b.contains(&p)) { continue }
                if let Some(c) = self.comment_at(super::core::Pos::new(*id, r.start + (r.len() / 2).min(1))) { return Some(c) }
            }
        }
        None
    }

    /// The pointer moved over the page (no button down), or left it (`None`).
    pub(super) fn comment_peek_hover(&mut self, p: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let target = p.and_then(|p| self.comment_under(p));
        if self.comment_column() && self.wide() {
            // the pane shows the card: the words light it there
            if target.is_some() || self.cm.peek.lit {
                if self.cm.hover != target { self.cm.hover = target.clone(); cx.notify() }
                self.cm.peek.lit = target.is_some();
            }
            self.cm.peek.target = None;
            if self.cm.peek.shown.take().is_some() { cx.notify() }
            self.cm.peek.pending = None;
            return;
        }
        self.cm.peek.target = target;
        self.sync_peek(cx);
    }

    fn sync_peek(&mut self, cx: &mut Context<Self>) {
        let busy = self.menu.is_some() || self.dragging || self.cm.draft.is_some();
        let pk = &mut self.cm.peek;
        let want = if busy { None } else if pk.over { pk.shown.clone() } else { pk.target.clone() };
        if want == pk.shown { pk.pending = None; return }
        if pk.pending.as_ref().is_some_and(|(w, _)| *w == want) { return }
        let delay = if want.is_some() { SHOW } else { HIDE };
        let w = want.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |e, cx| {
                if e.cm.peek.pending.as_ref().is_some_and(|(p, _)| *p == w) {
                    e.cm.peek.pending = None;
                    e.set_peek(w, cx);
                }
            });
        });
        pk.pending = Some((want, task));
    }

    fn set_peek(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if id.is_some() { self.cm.peek.n += 1 }
        // its words deepen while the card is up, as a picked comment's
        if self.cm.hover == self.cm.peek.shown { self.cm.hover = id.clone() }
        self.cm.peek.shown = id;
        self.cm.peek.over = false;
        cx.notify();
    }

    /// The card away (a press, a scroll, a document change).
    pub(super) fn hide_peek(&mut self, cx: &mut Context<Self>) {
        self.cm.peek.pending = None;
        self.cm.peek.target = None;
        if let Some(id) = self.cm.peek.shown.take() {
            if self.cm.hover.as_ref() == Some(&id) { self.cm.hover = None }
            cx.notify()
        }
    }

    /// A phone: a long press on commented words brings up their card. Returns whether it did.
    pub(super) fn hold_comment(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if !crate::design::touch() && !self.touch.on { return false }
        let Some(id) = self.comment_under(p) else { return false };
        crate::phone::haptic(crate::phone::Haptic::Medium);
        self.touch.menu = false;
        self.cm.peek.pending = None;
        self.set_peek(Some(id), cx);
        true
    }

    /// The thread opened in the pane (a phone's sheet), picked.
    fn open_peeked(&mut self, id: &str, reply: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_peek(cx);
        if self.cm.active.as_deref() != Some(id) { self.cm.reply_field.update(cx, |f, cx| f.set_text("", cx)); }
        self.show_comment(id, cx);
        if !self.wide() { self.cm.sheet = true }
        if reply { let f = self.cm.reply_field.clone(); window.focus(&f.focus_handle(cx), cx); }
        cx.notify();
    }

    /// The card, hung on the words' bounds.
    pub(super) fn comment_peek(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.cm.peek.shown.clone()?;
        let t = self.core.doc.comments.iter().find(|t| t.id == id && t.solved.is_none())?;
        let first = t.replies.first()?;
        let rects: Vec<Bounds<Pixels>> = self.cm.spans.iter().filter(|s| s.id == id)
            .find_map(|s| { let r = s.range.clone()?; let v = self.cache.borrow().get(&s.block)?.rects_for(r); (!v.is_empty()).then_some(v) })?;
        let union = rects.iter().skip(1).fold(rects[0], |a, b| a.union(b));
        let (pos, corner) = crate::design::hang(union, crate::design::Align::Start, None);
        let (who, words) = (first.author.clone(), Self::shown_text(&first.text).0);
        let more = t.replies.len() - 1;
        let (i1, i2, i3) = (id.clone(), id.clone(), id.clone());
        let el = Popover::new("cm-peek").w(px(W)).p(px(12.)).flex().flex_col().gap(px(8.)).cursor_pointer()
            .on_hover(cx.listener(|e, on: &bool, _, cx| { e.cm.peek.over = *on; e.sync_peek(cx) }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, window, cx| e.open_peeked(&i1, false, window, cx)))
            .child(div().flex().items_center().gap(px(8.))
                .child(Avatar::new(&who).tinted(&who).picture(crate::profile::picture_of(&who)).sized(20.))
                // the name gives way (truncated), the time keeps its measured width on one line ("1 min ago" was cut)
                .child(div().flex_shrink(1.).min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(who))
                .child(div().flex_none().whitespace_nowrap().text_size(px(12.)).text_color(color::muted_foreground()).child(super::comments::when(first.at))))
            .child(div().text_size(px(13.)).line_height(px(20.)).text_color(color::foreground()).line_clamp(3).child(words))
            .child(div().flex().items_center().gap(px(4.))
                .child(div().flex_1().text_size(px(12.)).text_color(color::muted_foreground())
                    .when(more > 0, |d| d.child({ let n = more; crate::localized_count!(n, "{n} 条回复", "{n} reply", "{n} replies") })))
                .child(Button::ghost("cm-peek-reply").sized(ButtonSize::Xs).label(tr("回复", "Reply"))
                    .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.open_peeked(&i2, true, window, cx) })))
                .child(Button::ghost("cm-peek-solve").sized(ButtonSize::Xs).label(tr("解决", "Resolve"))
                    .on_click(cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.hide_peek(cx); e.solve_comment(&i3, true, window, cx) }))))
            .children(crate::devtools::anchor_probe("cm-peek"))
            .with_animation(("cm-peek-fade", self.cm.peek.n), Animation::new(Duration::from_millis(150)), |el, k| el.opacity(k));
        Some(super::overlays::at(self.rel(pos), corner, el))
    }

    /// Scripts: where each thread's words are, as `words <quote>` (nothing outside devtools).
    pub(super) fn word_probes(&self) -> Vec<AnyElement> {
        if crate::devtools::anchor_probe("").is_none() { return vec![] }
        let mut out = vec![];
        for t in self.core.doc.comments.iter().filter(|t| t.solved.is_none() && !t.whole) {
            let Some(b) = self.cm.spans.iter().filter(|s| s.id == t.id)
                .find_map(|s| { let r = s.range.clone()?; self.cache.borrow().get(&s.block)?.rects_for(r).first().copied() }) else { continue };
            let o = self.rel(b.origin);
            out.push(div().absolute().left(o.x).top(o.y).w(b.size.width).h(b.size.height).children(crate::devtools::anchor_probe(format!("words {}", t.quote))).into_any_element());
        }
        out
    }
}
