//! Xiaolai, the board's CJK handwriting font, downloads without a word
//! (`crate::font_downloads`; #618: a first board that announced a download
//! felt like a chore): meanwhile the board draws CJK with the system fonts
//! and redraws once the font is here. Only a failed download says so, once
//! per run, at the foot of the board (with 重试); later attempts, after the
//! backoff, stay silent. Styled as the chrome's bars (`design::Toolbar`), out
//! of the way of the zoom and help controls.

use super::chrome::{self, style};
use crate::design::{self, Button, ButtonSize};
use crate::font_downloads::{self as fd, XIAOLAI};
use crate::settings::tr;
use gpui::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A failure was shown this run (until 重试).
static FAILURE_SHOWN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq)]
enum Shown { Nothing, Failed }

pub struct FontHint { shown: Shown, hide: Option<Task<()>> }

impl FontHint {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe_global::<fd::Changed>(|me, cx| {
            let c = cx.global::<fd::Changed>().clone();
            if c.id != XIAOLAI { return; }
            if c.ok { me.shown = Shown::Nothing; }
            else if c.error.is_some() && !FAILURE_SHOWN.swap(true, Ordering::Relaxed) { me.show(Shown::Failed, 8, cx); }
            cx.notify();
        }).detach();
        FontHint { shown: Shown::Nothing, hide: None }
    }

    /// Show `s`, then nothing after `secs`.
    fn show(&mut self, s: Shown, secs: u64, cx: &mut Context<Self>) {
        self.shown = s;
        self.hide = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(secs)).await;
            let _ = this.update(cx, |me, cx| { me.shown = Shown::Nothing; cx.notify(); });
        }));
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        FAILURE_SHOWN.store(false, Ordering::Relaxed);
        self.hide = None;
        self.shown = Shown::Nothing;
        fd::want(XIAOLAI, fd::Mode::Now);
        cx.notify();
    }
}

impl Render for FontHint {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = div().absolute().left_0().right_0().bottom(px(style::PADDING)).flex().justify_center();
        if self.shown == Shown::Nothing { return row; }
        let g = design::geo();
        let text = |t: SharedString| div().text_size(px(g.text)).text_color(design::color::foreground()).child(t);
        let note = div().flex().items_center().gap(px(4.))
            .child(text(tr("手写字体下载失败，暂用系统字体", "Couldn't download the handwriting font; using the system font").into()))
            .child(Button::link("font-hint-retry").sized(ButtonSize::Sm).label(tr("重试", "Retry")).on_click(cx.listener(|me, _, _, cx| me.retry(cx))));
        row.child(chrome::bar("font-hint").child(div().px(px(8.)).flex().items_center().child(note)))
    }
}
