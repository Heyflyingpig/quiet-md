//! Where something stands (shadcn's `Progress`, `Avatar`, `Spinner`, `Alert`), plus the dot that
//! says a thing needs the person: cloud sync's pieces (Settings › Sync, the sidebar's icons, the
//! conflict bar) and anything else that reports a state.
//!
//! ```ignore
//! Progress::new(0.15).then(0.02)        // used, and a second lighter run after it
//! Progress::new(p).id("upload")          // moving to each new value instead of jumping
//! Avatar::new("H").picture(url)          // the initial under the picture
//! Spinner::new(12.)                       // a thin ring turning
//! Notice::new("Cloud storage is full.").action(button)
//! ```

use super::{R, alpha, color, geo, icon};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// A bar filled to `value` (0–1) (`Progress`: `h-2 rounded-full bg-primary/20`, the indicator
/// `bg-primary`). `then` adds a second run right after the first in `primary/45`: a total split in
/// two (storage: current files, then what only older versions hold).
#[derive(IntoElement)]
pub struct Progress { base: Div, value: f32, then: f32, id: Option<ElementId> }
impl Styled for Progress { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Progress {
    pub fn new(value: f32) -> Self { Progress { base: div(), value, then: 0., id: None } }
    pub fn then(mut self, value: f32) -> Self { self.then = value; self }
    /// Kept from frame to frame under `id`: a new value is reached in a short ease, not a jump
    /// (shadcn's indicator has `transition-all`); going back (a new run) is at once.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self { self.id = Some(id.into()); self }
}
/// How long the bar takes to reach a new value: a little longer than progress comes in, so it keeps moving.
const EASE: std::time::Duration = std::time::Duration::from_millis(400);
impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = self.value.clamp(0., 1.);
        let a = match self.id {
            None => target,
            Some(id) => {
                // (from, to, since): the value shown moves from `from` to `to`
                let st = window.use_keyed_state((id, "progress"), cx, |_, _| (target, target, None::<web_time::Instant>));
                let (from, to, at) = *st.read(cx);
                let k = at.map_or(1., |at| (at.elapsed().as_secs_f32() / EASE.as_secs_f32()).min(1.));
                let shown = from + (to - from) * (1. - (1. - k) * (1. - k));
                if target != to {
                    let from = if target < shown { target } else { shown };
                    st.update(cx, |s, _| *s = (from, target, Some(web_time::Instant::now())));
                    window.request_animation_frame();
                    from
                } else {
                    if k < 1. { window.request_animation_frame() }
                    shown
                }
            }
        };
        let b = self.then.clamp(0., 1. - a);
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        // GPUI clips to the box, not its rounded corners, so a sliver of a fill (1 MB of 2 GB) drew a
        // square tick on the track's round end. Each fill is its own pill from the left instead, at
        // least as wide as it is high, the second under the first.
        let pill = |w: f32, c: Hsla| div().absolute().left_0().top_0().h_full().w(relative(w)).min_w(px(8.)).rounded_full().bg(c);
        let mut d = d.w_full().h(px(8.)).flex_none().relative().rounded_full().bg(alpha(color::primary(), 0.2))
            .when(b > 0., |d| d.child(pill(a + b, alpha(color::primary(), 0.45))))
            .when(a > 0., |d| d.child(pill(a, color::primary())));
        d.style().refine(&caller);
        d
    }
}

/// A person (`Avatar`: `size-8 rounded-full`; `AvatarFallback`: `bg-muted`, the initial in text-sm):
/// the initial, and over it the picture when there is one (a picture that fails leaves the initial).
#[derive(IntoElement)]
pub struct Avatar { base: Div, initial: SharedString, picture: Option<SharedString>, size: f32, tint: Option<usize> }
impl Styled for Avatar { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Avatar {
    /// The first letter of `name` (upper-cased), or `?`.
    pub fn new(name: &str) -> Self {
        let initial = name.trim().chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".into());
        Avatar { base: div(), initial: initial.into(), picture: None, size: 32., tint: None }
    }
    /// A solid circle in one of the option colours (`chip`), picked by the name so one person keeps
    /// one colour: where several people talk (评论), as 飞书 tells them apart.
    pub fn tinted(mut self, name: &str) -> Self {
        let h = name.trim().chars().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32));
        self.tint = Some(h as usize % super::chip::ALL.len()); self
    }
    /// A picture's address or a file on this computer.
    pub fn picture(mut self, url: Option<impl Into<SharedString>>) -> Self { self.picture = url.map(Into::into); self }
    /// Its diameter (32 by default, shadcn's `size-8`; 40 is `size-10`).
    pub fn sized(mut self, size: f32) -> Self { self.size = size; self }
}
impl RenderOnce for Avatar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let s = self.size;
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let (bg, fg) = self.tint.map(super::chip::colors).unwrap_or((color::muted(), color::foreground()));
        let text = if s >= 40. { 16. } else if s < 32. { (s * 0.45).round() } else { geo().text };
        let mut d = d.size(px(s)).flex_none().relative().rounded_full().overflow_hidden().bg(bg).flex().items_center().justify_center()
            .text_size(px(text)).font_weight(FontWeight::MEDIUM).text_color(fg).child(self.initial)
            .when_some(self.picture, |d, p| {
                let src: ImageSource = if p.contains("://") { SharedUri::from(p).into() } else { std::path::PathBuf::from(p.as_ref()).into() };
                d.child(img(src).absolute().inset_0().size(px(s)).rounded_full())
            });
        d.style().refine(&caller);
        d
    }
}

/// Something under way (`Spinner`: a ring turning, `animate-spin`): a thin open ring in
/// `muted-foreground`, one turn a second.
#[derive(IntoElement)]
pub struct Spinner { size: f32, color: Option<Hsla>, id: ElementId }
impl Spinner {
    pub fn new(size: f32) -> Self { Spinner { size, color: None, id: "spinner".into() } }
    pub fn color(mut self, c: Hsla) -> Self { self.color = Some(c); self }
    /// Several on screen: each its own animation.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self { self.id = id.into(); self }
}
impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        icon("sync-ring", self.size, self.color.unwrap_or_else(color::muted_foreground))
            .with_animation(self.id, Animation::new(std::time::Duration::from_secs(1)).repeat(), |svg, t| svg.with_transformation(Transformation::rotate(percentage(t))))
    }
}

/// A small round mark: amber (`warning`) for "needs you", or any colour.
#[derive(IntoElement)]
pub struct StatusDot { base: Div, color: Option<Hsla> }
impl Styled for StatusDot { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Default for StatusDot { fn default() -> Self { Self::new() } }
impl StatusDot {
    pub fn new() -> Self { StatusDot { base: div(), color: None } }
    pub fn color(mut self, c: Hsla) -> Self { self.color = Some(c); self }
}
impl RenderOnce for StatusDot {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let mut d = d.size(px(8.)).flex_none().rounded_full().bg(self.color.unwrap_or_else(color::warning));
        d.style().refine(&caller);
        d
    }
}

/// A sentence that needs the person, with what to do about it (`Alert`: `rounded-lg border px-4
/// py-3 text-sm`, the icon in the corner; here the amber dot, and the actions under the text).
#[derive(IntoElement)]
pub struct Notice { base: Div, text: SharedString, title: Option<SharedString>, actions: Vec<AnyElement>, plain: bool }
impl Styled for Notice { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Notice {
    pub fn new(text: impl Into<SharedString>) -> Self { Notice { base: div(), text: text.into(), title: None, actions: vec![], plain: false } }
    pub fn title(mut self, s: impl Into<SharedString>) -> Self { self.title = Some(s.into()); self }
    pub fn action(mut self, el: impl IntoElement) -> Self { self.actions.push(el.into_any_element()); self }
    /// No frame of its own: inside a popover or a card row.
    pub fn plain(mut self) -> Self { self.plain = true; self }
}
impl RenderOnce for Notice {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let mut d = d.flex().items_start().gap(px(10.)).text_size(px(g.text)).text_color(color::foreground())
            .when(!self.plain, |d| d.px(px(16.)).py(px(12.)).rounded(px(R)).border_1().border_color(color::border()).bg(color::card()))
            .child(div().h(px(g.text * 1.5)).flex().items_center().child(StatusDot::new()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                .when_some(self.title, |d, t| d.child(div().font_weight(FontWeight::MEDIUM).line_height(px(g.text * 1.375)).child(crate::ui::ui_para(t))))
                .child(div().line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(crate::ui::ui_para(self.text)))
                .when(!self.actions.is_empty(), |d| d.child(div().pt(px(6.)).flex().flex_wrap().gap(px(8.)).children(self.actions))));
        d.style().refine(&caller);
        d
    }
}
