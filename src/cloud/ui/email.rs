//! Signing in with a code sent by email, in the app (the web client has app.quiet.md's own pages):
//! the address, 发送验证码, then the six digits, which sign in as soon as all six are there (typed,
//! pasted with the rest of the email's words, or full-width from a Chinese input method; the field
//! keeps only digits). A wrong code says so and empties the field; a spent one asks for a new code,
//! 重新发送 waits out the minute the service asks for. On the desktop and in Settings › Sync it is a
//! dialog ([`Workspace::render_email_login`]); on iOS's sign-in page the same fields stand in for the
//! buttons ([`Workspace::email_login_inline`]). `link`: the address is added to the account signed
//! in (登录方式) instead of signing in.

use super::*;
use crate::design::{Button, ButtonSize, Dialog, Field, Spinner, color};
use crate::input::{TextField, TextFieldEvent};
use gpui::prelude::FluentBuilder;
use web_time::{Duration, Instant};

pub struct EmailLogin {
    pub link: bool,
    pub email: Entity<TextField>,
    pub code: Entity<TextField>,
    /// The code was sent to this address: the second step.
    pub sent_to: Option<String>,
    /// When 重新发送 may be pressed.
    pub resend_at: Instant,
    pub busy: bool,
    pub error: Option<String>,
}

/// Why it didn't go, in the person's words (`Cloud::email_send` / `email_verify`'s errors).
fn error_text(e: &str) -> String {
    match e {
        "bad_email" => tr("这不像是一个邮箱地址，请检查一下。", "That doesn’t look like an email address. Please check it.").to_string(),
        "wrong" => tr("验证码不对，请对照邮件再输一次。", "That code isn’t right. Check the email and try again.").to_string(),
        "expired" => tr("验证码已过期或已经用过，请重新发送。", "That code has expired or was already used. Send a new one.").to_string(),
        "rate_limited" => tr("发送得太频繁了，请稍后再试。", "Too many codes asked for just now. Please try again later.").to_string(),
        "unavailable" => tr("现在发不了邮件，请稍后再试。", "The email can’t be sent right now. Please try again later.").to_string(),
        e if e == fdl_core::remote::cloud::api::CLOSED_BETA => tr("Quiet 云同步正在封闭测试，这个邮箱还不在测试名单里。", "Quiet sync is in a closed beta, and this email isn’t on the list yet.").to_string(),
        e => crate::localized_format!("没能登录：{}", "Couldn’t sign in: {}", e),
    }
}

impl Workspace {
    /// Opens it (`link`: to add an address to the account); the address field takes the keyboard.
    pub(crate) fn open_email_login(&mut self, link: bool, window: &mut Window, cx: &mut Context<Self>) {
        let email = cx.new(|cx| { let mut f = TextField::new("name@example.com", cx); f.email = true; f.max_len = Some(254); f.size = 14.; f });
        let code = cx.new(|cx| { let mut f = TextField::new("123456", cx); f.digits = true; f.max_len = Some(6); f.mono = true; f.size = 20.; f.line_height = 28.; f });
        cx.subscribe_in(&email, window, |w, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => w.email_send(window, cx),
            TextFieldEvent::Cancel => w.close_email_login(window, cx),
            TextFieldEvent::Changed if w.email_login.as_ref().is_some_and(|l| l.error.is_some()) => { if let Some(l) = &mut w.email_login { l.error = None } cx.notify() },
            _ => {}
        }).detach();
        cx.subscribe_in(&code, window, |w, f, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => w.email_verify(window, cx),
            TextFieldEvent::Cancel => w.close_email_login(window, cx),
            // all six there (a paste, the last digit typed, an input method's commit): straight on
            TextFieldEvent::Changed => if fdl_core::remote::cloud::local::clean_code(&f.read(cx).text).len() == 6 { w.email_verify(window, cx) } else if w.email_login.as_ref().is_some_and(|l| l.error.is_some()) { if let Some(l) = &mut w.email_login { l.error = None } cx.notify() },
            _ => {}
        }).detach();
        let h = email.focus_handle(cx);
        window.focus(&h, cx);
        self.email_login = Some(EmailLogin { link, email, code, sent_to: None, resend_at: Instant::now(), busy: false, error: None });
        cx.notify();
    }

    pub(crate) fn close_email_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.email_login = None;
        // its fields go with it: so does the keyboard they brought up (Android leaves it up otherwise)
        window.dismiss_virtual_keyboard();
        cx.notify();
    }

    /// 发送验证码 (or 重新发送): to the address typed, then the code field takes the keyboard.
    fn email_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = &mut self.email_login else { return };
        if l.busy { return }
        // with what an input method is still composing: an address typed with 拼音 on is its letters
        let email = l.sent_to.clone().unwrap_or_else(|| l.email.read(cx).text.trim().to_string());
        if !email.contains('@') || email.len() < 3 { l.error = Some(error_text("bad_email")); cx.notify(); return }
        l.busy = true;
        l.error = None;
        let task = Cloud::email_send(email.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                let Some(l) = &mut w.email_login else { return };
                l.busy = false;
                match r {
                    Ok(wait) => {
                        l.sent_to = Some(email);
                        l.resend_at = Instant::now() + Duration::from_secs(wait.max(1));
                        l.code.update(cx, |f, cx| f.set_text("", cx));
                        let h = l.code.focus_handle(cx);
                        window.focus(&h, cx);
                        // Android shows its keyboard only when asked: the address's went down with 发送 (#620)
                        window.request_virtual_keyboard();
                        w.email_tick(window, cx);
                    }
                    Err(e) => l.error = Some(error_text(&e)),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Redraws once a second until 重新发送 can be pressed (its label counts down).
    fn email_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let go = this.update(cx, |w, cx| { cx.notify(); w.email_login.as_ref().is_some_and(|l| Instant::now() < l.resend_at + Duration::from_secs(1)) }).unwrap_or(false);
            if !go { break }
        }).detach();
    }

    /// The code typed: signs in (or adds the address); a wrong one empties the field for another try.
    fn email_verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = &mut self.email_login else { return };
        let Some(email) = l.sent_to.clone() else { return };
        if l.busy { return }
        let code = fdl_core::remote::cloud::local::clean_code(&l.code.read(cx).text);
        if code.len() != 6 { l.error = Some(tr("请输入邮件里的 6 位验证码。", "Enter the 6-digit code from the email.").to_string()); cx.notify(); return }
        l.busy = true;
        l.error = None;
        let task = Cloud::email_verify(email, code, l.link, cx);
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                let Some(l) = &mut w.email_login else { return };
                l.busy = false;
                match r {
                    Ok(()) => w.close_email_login(window, cx),
                    Err(e) => {
                        l.error = Some(error_text(&e));
                        l.code.update(cx, |f, cx| f.set_text("", cx));
                        let h = l.code.focus_handle(cx);
                        window.focus(&h, cx);
                        window.request_virtual_keyboard();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Back to the address (换一个邮箱).
    fn email_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = &mut self.email_login else { return };
        l.sent_to = None;
        l.error = None;
        let h = l.email.focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// The step's sentence under the title.
    fn email_lede(l: &EmailLogin) -> String {
        match &l.sent_to {
            Some(e) => crate::localized_format!("验证码已发到 {}，10 分钟内有效。没收到的话，看看垃圾邮件。", "We sent a code to {}. It works for 10 minutes; if it isn’t there, look in spam.", e),
            None if l.link => tr("我们会给这个邮箱发一个验证码。添加后，用它也能登录这个账号。", "We’ll send a code to this address. Once it’s added, you can sign in to this account with it too.").to_string(),
            None => tr("我们会给你的邮箱发一个 6 位验证码，不需要密码。", "We’ll send a 6-digit code to your email. No password needed.").to_string(),
        }
    }

    /// The fields, the step's button, and under the code 重新发送 and 换一个邮箱: shared by the dialog and iOS's page.
    fn email_body(&self, big: bool, window: &Window, cx: &mut Context<Self>) -> (Div, Div) {
        let l = self.email_login.as_ref().expect("open");
        let field = if l.sent_to.is_some() { l.code.clone() } else { l.email.clone() };
        let focused = field.read(cx).is_focused(window);
        let body = div().w_full().flex().flex_col().gap(px(8.))
            .child(Field::new(if l.sent_to.is_some() { "email-login-code" } else { "email-login-address" }).focused(focused).invalid(l.error.is_some()).when(big, |f| f.h(px(48.)))
                .child(div().flex_1().min_w_0().child(field)))
            .children(l.error.clone().map(|e| div().text_size(px(13.)).line_height(px(18.)).text_color(color::destructive()).child(crate::ui::ui_para(SharedString::from(e)))));
        let busy = l.busy;
        let primary = if l.sent_to.is_some() {
            Button::primary("email-login-verify").label(if l.link { tr("添加", "Add") } else { tr("登录", "Sign In") })
                .on_click(cx.listener(|w, _, window, cx| w.email_verify(window, cx)))
        } else {
            Button::primary("email-login-send").label(tr("发送验证码", "Send Code"))
                .on_click(cx.listener(|w, _, window, cx| w.email_send(window, cx)))
        }.disabled(busy).when(big, |b| b.sized(ButtonSize::Lg).w_full());
        let wait = l.resend_at.saturating_duration_since(Instant::now()).as_secs();
        let more = l.sent_to.is_some().then(|| div().flex().flex_wrap().items_center().gap(px(4.))
            .child(Button::link("email-login-resend").sized(ButtonSize::Sm).disabled(busy || wait > 0)
                .label(if wait > 0 { crate::localized_format!("{} 秒后可重新发送", "Resend in {}s", wait) } else { tr("重新发送", "Resend Code").to_string() })
                .on_click(cx.listener(|w, _, window, cx| w.email_send(window, cx))))
            .child(Button::link("email-login-back").sized(ButtonSize::Sm).disabled(busy).label(tr("换一个邮箱", "Use Another Email"))
                .on_click(cx.listener(|w, _, window, cx| w.email_back(window, cx)))));
        let spin = busy.then(|| Spinner::new(16.).id("email-login-busy"));
        let actions = if big {
            // a phone: the button full width, then the links, then 返回
            div().w_full().flex().flex_col().items_center().gap(px(8.)).child(primary).children(spin).children(more)
                .child(Button::ghost("email-login-cancel").sized(ButtonSize::Default).label(tr("返回", "Back")).on_click(cx.listener(|w, _, window, cx| w.close_email_login(window, cx))))
        } else {
            div().w_full().flex().items_center().gap(px(8.)).child(div().flex_1().children(more)).children(spin)
                .child(Button::outline("email-login-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, window, cx| w.close_email_login(window, cx))))
                .child(primary)
        };
        (body, actions)
    }

    /// The desktop's (and Settings › Sync's) dialog over the window, while it is open.
    pub(crate) fn render_email_login(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.email_login.as_ref()?;
        // iOS's sign-in page has it in place of its buttons
        if self.sign_in_gate(cx) == Some(true) { return None }
        let title = match (&l.sent_to, l.link) { (Some(_), _) => tr("输入验证码", "Enter the Code"), (None, true) => tr("添加邮箱", "Add an Email"), (None, false) => tr("用邮箱登录", "Sign in with Email") };
        let lede = Self::email_lede(l);
        let (body, actions) = self.email_body(false, window, cx);
        let vw = f32::from(window.viewport_size().width);
        let dialog = Dialog::new("email-login")
            .w(px(if crate::theme::compact(vw) { (vw - 32.).min(420.) } else { 420. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|w, _, window, cx| w.close_email_login(window, cx)))
            .title(title)
            .description(lede)
            .child(body)
            .footer(actions);
        Some(crate::design::scrim().child(dialog).into_any_element())
    }

    /// iOS's sign-in page with the email step open: the sentence, the field and its buttons, in the
    /// place of the providers' buttons (`col` wide), kept above the keyboard.
    pub(crate) fn email_login_inline(&self, col: f32, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let l = self.email_login.as_ref()?;
        let lede = Self::email_lede(l);
        let (body, actions) = self.email_body(true, window, cx);
        Some(div().w(px(col)).flex().flex_col().items_center().gap(px(16.))
            .child(div().w_full().text_center().text_size(px(crate::phone::text(15.))).line_height(px(crate::phone::text(21.))).text_color(color::muted_foreground()).child(crate::ui::ui_para(SharedString::from(lede))))
            .child(body).child(actions))
    }
}
