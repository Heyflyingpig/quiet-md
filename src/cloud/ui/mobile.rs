//! Cloud sync on a phone or tablet (iOS, Android): nothing works without it, as in the web client. Signed
//! out, [`Workspace::render_sign_in`] fills the screen (the app's mark, one sentence, a button per
//! provider, [`PROVIDERS`]: Sign in with Apple first, in Apple's black (white in dark mode), then Google); signed in, the app opens on a
//! top-level folder's page, as on the desktop: there is no page above them, the sidebar (the phone's
//! drawer) switches between them. Every folder of the account comes down by itself
//! (`desktop::join_all`); while one does, its page shows skeleton cards and its sidebar row shimmers.
//! With no folder on the device yet, [`Workspace::render_cloud_home`] holds that page's place. The account sits where the desktop's would, at the foot of the
//! sidebar (the phone's drawer): avatar and name, opening 设置 › 同步 (space, sign out, delete).
//!
//! The words follow docs/design/cloud-sync.md §0.3.

use super::*;
use crate::design::{Spinner, color, icon};
use crate::phone::{Haptic, haptic, text};
use crate::theme::Theme;
use gpui::prelude::FluentBuilder;

/// A way to sign in, shown as one button on the sign-in page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Apple, Google, Email }

/// The providers offered, in order: Sign in with Apple first (App Review 4.8 asks for it beside
/// any other account sign-in; its sheet in `ios_apple`, its token to the service's `/v1/auth/apple`).
#[cfg(not(target_os = "android"))]
pub const PROVIDERS: &[Provider] = &[Provider::Apple, Provider::Google, Provider::Email];
/// Android: Google first (the system's account sheet); Apple after it, through the browser, for an
/// account made on an iPhone.
#[cfg(target_os = "android")]
pub const PROVIDERS: &[Provider] = &[Provider::Google, Provider::Apple, Provider::Email];

impl Provider {
    fn label(self) -> &'static str {
        match self { Provider::Apple => tr("通过 Apple 登录", "Sign in with Apple"), Provider::Google => tr("用 Google 登录", "Sign in with Google"), Provider::Email => tr("用邮箱登录", "Sign in with Email") }
    }
    fn id(self) -> &'static str { match self { Provider::Apple => "sign-in-apple", Provider::Google => "sign-in-google", Provider::Email => "sign-in-email" } }
    /// Its mark, in its own colours (the providers' branding asks for them): Apple's logo in the button's text colour.
    fn mark(self, fg: Hsla) -> AnyElement {
        match self {
            Provider::Apple => svg().path("branding/apple-logo.svg").size(px(20.)).flex_none().text_color(fg).into_any_element(),
            Provider::Google => img("branding/google-g.svg").size(px(20.)).flex_none().into_any_element(),
            Provider::Email => icon("mail", 20., fg).flex_none().into_any_element(),
        }
    }
    /// Apple's button is black on a light page and white on a dark one (its guidelines); Google's is the page's.
    fn colors(self) -> Option<(Hsla, Hsla)> {
        match self { Provider::Apple => Some(if crate::theme::dark() { (white(), black()) } else { (black(), white()) }), Provider::Google | Provider::Email => None }
    }
    fn start(self, cx: &mut App) {
        match self {
            Provider::Apple => Cloud::sign_in_apple(cx),
            Provider::Google => Cloud::sign_in(cx),
            // opened by the page itself (`Workspace::open_email_login`)
            Provider::Email => {}
        }
    }
}

thread_local! {
    static HOME_SCROLL: ScrollHandle = ScrollHandle::new();
    /// The skeletons' light runs from here.
    static SHIMMER: web_time::Instant = web_time::Instant::now();
}

/// The skeletons' light, 0 to 1, `k` steps behind the first one's (the light sweeps in reading order).
pub(crate) fn shimmer(k: f32) -> f32 {
    let t = SHIMMER.with(|s| s.elapsed().as_secs_f32());
    0.5 + 0.5 * (std::f32::consts::TAU * (t * 0.6 - k * 0.12)).cos()
}

impl Workspace {
    /// Whether the sign-in page covers the app: on iOS, signed out or signing in, once the runtime
    /// has read the keychain (until then the window shows only its background, not a flash of it).
    pub(crate) fn sign_in_gate(&self, cx: &App) -> Option<bool> {
        if !super::super::sync_first() { return None }
        if !Cloud::ready(cx) { return Some(false) }
        matches!(Cloud::status(cx).account, AccountState::SignedOut | AccountState::SigningIn).then_some(true)
    }

    /// The whole window, signed out: the mark and name, one sentence, then the providers' buttons
    /// low on the screen under the thumb, and the terms under them.
    pub(crate) fn render_sign_in(&mut self, ready: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let vp = window.viewport_size();
        let insets = window.insets();
        let (top, bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let page = div().id("sign-in-page").w(px(f32::from(vp.width))).h(px(f32::from(vp.height))).bg(color::background()).font_family(crate::theme::ui_family())
            .occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if !ready { return page.into_any_element() }
        let signing = matches!(Cloud::status(cx).account, AccountState::SigningIn);
        let error = Cloud::sign_in_error(cx).filter(|e| !e.contains("cancelled"));
        let col = (f32::from(vp.width) - 48.).min(380.);
        // A phone keeps the buttons under the thumb; a tablet's tall screen keeps them with the words, the whole centred.
        let phone = self.phone(window);
        // Chinese and Japanese run the links into the sentence; other languages space them.
        let spaced = !matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw | crate::settings::Lang::Ja);
        let button = |p: Provider, cx: &mut Context<Self>| {
            let (bg, fg) = p.colors().unwrap_or((color::background(), color::foreground()));
            div().id(p.id()).w(px(col)).h(px(52.)).flex_none().rounded(px(14.)).flex().items_center().justify_center().gap(px(10.))
            .bg(bg).when(p.colors().is_none(), |d| d.border_1().border_color(color::border()).shadow(crate::design::shadow::frame()))
            .text_size(px(text(17.))).font_weight(FontWeight::SEMIBOLD).text_color(fg)
            .when(!signing, |d| d.cursor_pointer().active(|s| s.opacity(0.6)).on_click(cx.listener(move |w, _, window, cx| { haptic(Haptic::Light); if p == Provider::Email { w.open_email_login(false, window, cx) } else { p.start(cx) } cx.notify(); })))
            .when(signing, |d| d.opacity(0.5))
            .child(p.mark(fg)).child(p.label())
        };
        let mut buttons = div().flex().flex_col().items_center().gap(px(12.));
        for &p in PROVIDERS { buttons = buttons.child(button(p, cx)); }
        // 用邮箱登录 open: its fields in the buttons' place, the page lifted over the keyboard
        let emailing = self.email_login.is_some();
        let email = self.email_login_inline(col, window, cx);
        let keyboard = f32::from(insets.ime.bottom);
        // the keyboard up: the hero folds to its title, or 返回 and the terms end up under the keyboard
        let folded = email.is_some() && keyboard > 0.;
        let buttons = match email { Some(e) => e, None => buttons };
        let base = fdl_core::remote::cloud::local::web_base(&fdl_core::remote::cloud::local::api_base());
        let link = |id: &'static str, label: &'static str, url: String, cx: &mut Context<Self>| div().id(id).text_color(color::foreground()).cursor_pointer()
            .on_click(cx.listener(move |_, _, _, cx| { crate::editor::open_link(cx, &url); })).child(label);
        page.pt(px(top)).pb(px(bottom.max(16.).max(keyboard) + 8.)).px(px(24.)).flex().flex_col().items_center()
            .child(div().flex_1().min_h(px(24.)))
            .when(!folded, |d| d.child(img(crate::settings::about_icon()).size(px(88.)).flex_none()))
            .child(div().when(!folded, |d| d.pt(px(20.))).text_size(px(34.)).line_height(px(41.)).font_weight(FontWeight::BOLD).text_color(color::foreground()).child("Quiet"))
            .when(!folded, |d| d.child(div().pt(px(8.)).max_w(px(col)).text_center().text_size(px(text(17.))).line_height(px(text(24.))).text_color(color::muted_foreground())
                .child(tr("登录后，你在电脑上同步的文件夹都在这里，改动随写随存，回到电脑上接着写。", "Sign in and the folders you sync on your computer are here. What you write saves as you go and is waiting back on your computer."))))
            .child(if phone { div().flex_1().min_h(px(if folded { 16. } else { 32. })) } else { div().h(px(40.)).flex_none() })
            .when(signing, |d| d.child(div().pb(px(16.)).flex().items_center().gap(px(8.)).text_size(px(text(15.))).text_color(color::muted_foreground())
                .child(Spinner::new(16.).id("sign-in-spin")).child(tr("请在弹出的页面中完成登录", "Finish signing in on the page that opened"))))
            .children(error.map(|e| div().pb(px(16.)).max_w(px(col)).text_center().text_size(px(text(15.))).line_height(px(text(20.))).text_color(color::destructive())
                .child(if e == fdl_core::remote::cloud::api::CLOSED_BETA {
                    // Google or Apple: the account, not the provider
                    tr("Quiet 云同步正在封闭测试，这个账号还不在测试名单里。", "Quiet sync is in a closed beta, and this account isn’t on the list yet.").to_string()
                } else { super::page::unreachable_text(&e, false).unwrap_or_else(|| crate::localized_format!("没能登录：{}", "Couldn’t sign in: {}", e)) })))
            .child(buttons)
            .when(!signing && !emailing && super::super::selfhost_entries(), |d| d.child(own_server(col, cx)))
            .when(signing, |d| d.child(div().id("sign-in-cancel").mt(px(12.)).h(px(44.)).px(px(16.)).flex().items_center().cursor_pointer().active(|s| s.opacity(0.5))
                .text_size(px(text(17.))).text_color(color::foreground()).child(tr("取消", "Cancel"))
                .on_click(cx.listener(|_, _, _, cx| { Cloud::cancel_sign_in(cx); cx.notify(); }))))
            .child(div().pt(px(20.)).max_w(px(col)).flex().flex_wrap().justify_center().when(spaced, |d| d.gap_x(px(4.))).text_size(px(text(12.))).line_height(px(text(17.))).text_color(color::muted_foreground())
                .child(tr("继续即表示你同意", "By continuing you agree to the"))
                .child(link("sign-in-terms", tr("服务条款", "Terms of Service"), format!("{base}/terms"), cx))
                .child(tr("和", "and"))
                .child(link("sign-in-privacy", tr("隐私政策", "Privacy Policy"), format!("{base}/privacy"), cx)))
            .when(!phone, |d| d.child(div().flex_1().min_h(px(24.))))
            .into_any_element()
    }

    /// A top-level folder still on its first download (or `folder`, any folder in one).
    pub(crate) fn first_downloading(&self, folder: &str, cx: &App) -> bool {
        let Some(top) = self.entries.iter().find(|e| e.id == folder).map(|e| e.top.clone()).filter(|t| !t.is_empty()) else { return false };
        Cloud::folder(&top, cx).is_some_and(|f| matches!(f.state, SyncState::Syncing { phase: Phase::FirstDownload, .. }))
    }

    /// The skeleton cards a folder page shows while its folder comes down: `count` cards of the
    /// page's own grid (`cols` across, `col_w` × `card_h`, `gap` apart) on rows of their own, one
    /// light sweeping across them in reading order (`first`: the cards before them, for the sweep).
    pub(crate) fn skeleton_cards(&self, count: usize, first: usize, cols: usize, col_w: f32, card_h: f32, gap: f32, window: &Window) -> Div {
        window.request_animation_frame();
        let t = SHIMMER.with(|s| s.elapsed().as_secs_f32());
        let cols = cols.max(1);
        let mut grid = div().flex_none().flex().flex_col();
        for row in 0..count.div_ceil(cols) {
            let mut line = div().h(px(card_h + gap)).pb(px(gap)).flex().gap(px(gap));
            for k in row * cols..((row + 1) * cols).min(count) {
                let lit = 0.5 + 0.5 * (std::f32::consts::TAU * (t * 0.6 - (first + k) as f32 * 0.12)).cos();
                line = line.child(div().w(px(col_w)).h(px(card_h)).flex_none().child(crate::folder_card::folder_skeleton(col_w, card_h, lit)));
            }
            grid = grid.child(line);
        }
        grid
    }

    /// iOS with no folder on the device yet (`app.rs` opens a top-level folder's page whenever there
    /// is one; there is no page above them): skeleton cards while the account's folders are on their
    /// way, else the empty state, which makes the first folder. In the place a top-level folder's page has.
    pub(crate) fn render_cloud_home(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let s = Cloud::status(cx).clone();
        let phone = self.phone(window);
        let vw = f32::from(window.viewport_size().width);
        let main_w = vw - if self.sidebar_open && !self.drawer(window) { self.sidebar_w(window) } else { 0. };
        let bottom = f32::from(window.insets().safe_area.bottom);
        let signed_in = matches!(s.account, AccountState::SignedIn { .. });

        // The folder pages' grid (`phone_cards`, `render_page_grid`): two columns on a phone, a tablet's as wide as its page.
        let (n, gap, pad) = if phone { (2usize, 20., 16.) } else {
            let (avail, gap) = ((main_w - 48.).max(1.), 24.);
            let wide = (((avail + gap) / (200. + gap)).floor() as usize).max(1);
            (if wide >= 4 { (((avail + gap) / (240. + gap)).floor() as usize).max(4) } else { (((avail + gap) / (160. + gap)).floor() as usize).clamp(1, 3) }, gap, 24.)
        };
        let col_w = ((main_w - 2. * pad - gap * (n - 1) as f32) / n as f32).max(1.);
        let card_h = if phone { (col_w * 1.2).round() } else { col_w * 6. / 5. };

        // Coming: the account's folders not here yet (each downloads by itself, `desktop::join_all`), or,
        // before the account's first answer (its folders come with its space), a row of them, not 还没有文件夹.
        // (an encrypted one this device has no keys for isn't coming: it waits, locked, said in the banner above)
        let locked = s.elsewhere.iter().filter(|l| crate::cloud::locked(l)).count();
        let coming = signed_in && (s.elsewhere.len() > locked || s.usage.is_none());
        let grid = coming.then(|| div().pt(px(8.)).px(px(pad)).child(self.skeleton_cards(if phone { 4 } else { n.max(2) }, 0, n, col_w, card_h, gap, window)));

        let expired = matches!(s.account, AccountState::Expired { .. }).then(|| div().id("cloud-expired").mx(px(pad)).mb(px(8.)).px(px(16.)).py(px(12.)).rounded(px(14.)).bg(color::muted())
            .flex().items_center().gap(px(12.))
            .child(div().flex_1().text_size(px(text(15.))).line_height(px(text(20.))).text_color(color::foreground())
                .child(tr("登录已过期。改动先保存在这里，重新登录后自动补传。", "Your sign-in has expired. Changes are kept here and upload once you sign in again.")))
            .child(crate::design::Button::primary("cloud-sign-in-again").label(tr("重新登录", "Sign in again")).on_click(cx.listener(|_, _, _, cx| Cloud::sign_in(cx)))));

        // Nothing in the cloud either: make the first folder (it syncs from the start).
        let banner = self.e2ee_banner(pad, cx);
        let empty = (!coming && locked == 0).then(|| div().mx(px(32.)).pt(px(72.)).flex().flex_col().items_center().gap(px(10.))
            .child(icon("folder", 40., color::muted_foreground()))
            .child(div().text_size(px(text(17.))).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(tr("还没有文件夹", "No folders yet")))
            .child(div().max_w(px(320.)).text_center().text_size(px(text(15.))).line_height(px(text(20.))).text_color(color::muted_foreground())
                .child(tr("新建一个文件夹开始写。它会同步到云端，在电脑上的 Quiet 里也能打开。", "Make a folder to start writing. It syncs to the cloud, and opens in Quiet on your computer too.")))
            .child(div().pt(px(10.)).child(crate::design::Button::primary("cloud-new-folder").icon("folder-plus").label(tr("新建文件夹", "New Folder"))
                .on_click(cx.listener(|w, _, window, cx| { haptic(Haptic::Light); w.new_cloud_folder(window, cx); })))));

        let column = div().id("cloud-home-rows").flex_1().min_h_0().overflow_y_scroll().track_scroll(&HOME_SCROLL.with(|s| s.clone()))
            .child(div().w_full().flex().flex_col().when(!phone, |d| d.pt(px(8.)))
                .children(expired)
                .children(banner)
                .children(grid)
                .children(empty)
                .child(div().h(px(bottom + 32.))));

        // The bar: the drawer's button on a phone, the sidebar's on a tablet when it is hidden.
        let lead = crate::design::Button::ghost("open-sidebar").icon(crate::sidebar::toggle_glyph(false))
            .on_click(cx.listener(move |w, _, _, cx| if phone { w.sidebar_open = true; cx.notify(); } else { w.set_sidebar(true, cx) })).into_any_element();
        let bar = div().h(px(crate::phone::BAR_H)).flex_none().flex().items_center().pl(px(crate::sidebar::TOUCH_BUTTON_X)).pr(px(12.))
            .when(phone || !self.sidebar_open, |d| d.child(lead));
        div().relative().flex_1().min_w_0().h_full().flex().flex_col().bg(Theme::bg_body()).font_family(crate::theme::ui_family())
            .child(bar).child(column).into_any_element()
    }

    /// The first folder, made on the device: added, synced to a new cloud folder, opened.
    pub(crate) fn new_cloud_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A name no folder in the cloud has: an empty folder of a cloud folder's name would join that one
        // instead of making a new one.
        let s = Cloud::status(cx);
        let taken = |n: &str| s.elsewhere.iter().any(|l| l.name == n) || s.folders.iter().any(|f| f.name == n);
        let base = tr("笔记", "Notes");
        let name = (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} ({i})") }).find(|n| !taken(n)).unwrap_or_default();
        let dir = super::super::default_place(&name, cx);
        if std::fs::create_dir_all(&dir).is_err() { return }
        self.add_download_folder(&dir, window, cx);
        let Some(key) = cx.global::<crate::shared_store::SharedStore>().folder_of_path(&dir) else { return };
        Cloud::set_folder(&key, true, cx);
        let row = crate::shared_store::top_row(&key);
        cx.defer_in(window, move |w, window, cx| { w.open_folder(&row, window, cx); });
    }
}

/// Under the sign-in buttons: a server of one's own (cloud-self-host.md §1.2). A link that came in (the
/// Camera's QR code from a computer's 添加设备) is asked about; else 使用自己的服务器 connects with a link
/// copied to the clipboard, or says how to get one.
fn own_server(col: f32, cx: &mut Context<Workspace>) -> Div {
    let s = Cloud::status(cx).setup.clone();
    let small = |id: &'static str, label: &'static str| div().id(id).h(px(44.)).px(px(16.)).flex().items_center().cursor_pointer().active(|s| s.opacity(0.5))
        .text_size(px(text(15.))).text_color(color::foreground()).child(label);
    let note = |t: String, c: Hsla| div().max_w(px(col)).text_center().text_size(px(text(15.))).line_height(px(text(20.))).text_color(c).child(t);
    let d = div().pt(px(12.)).flex().flex_col().items_center().gap(px(4.));
    match s {
        Some(Setup::Offer { link }) => {
            let host = fdl_core::remote::cloud::local::Connection::parse(&link).map(|c| super::own::host(&c.base)).unwrap_or_default();
            d.child(note(crate::localized_format!("连接到你的服务器 {}？", "Connect to your server {}?", host), color::foreground()))
                .child(div().flex().gap(px(8.))
                    .child(small("sign-in-own-connect", tr("连接", "Connect")).font_weight(FontWeight::SEMIBOLD).on_click(cx.listener(move |_, _, _, cx| { haptic(Haptic::Light); Cloud::connect(&link, cx); cx.notify(); })))
                    .child(small("sign-in-own-cancel", tr("取消", "Cancel")).on_click(cx.listener(|_, _, _, cx| { Cloud::dismiss_setup(cx); cx.notify(); }))))
        }
        // a server's address on the clipboard, no key with it: where the key comes from
        Some(Setup::Address { base, .. }) => d
            .child(note(crate::localized_format!("{} 是服务器的地址，还差它的钥匙。在已经连上的电脑上打开「设置 › 同步」，点「添加设备」，用相机扫它显示的二维码。没有已经连上的设备，就在电脑上的 Quiet 里粘贴这个地址，选「用 Cloudflare 找回」。", "{} is the server’s address; its key is missing. On a computer that’s connected, open Settings › Sync, choose Add Device and scan its QR code with the Camera. With no device connected, paste this address in Quiet on a computer and choose Find with Cloudflare.", super::own::host(&base)), color::foreground()))
            .child(small("sign-in-own-cancel", tr("知道了", "OK")).on_click(cx.listener(|_, _, _, cx| { Cloud::dismiss_setup(cx); cx.notify(); }))),
        Some(Setup::Connecting) => d.child(div().h(px(44.)).flex().items_center().gap(px(8.)).text_size(px(text(15.))).text_color(color::muted_foreground()).child(Spinner::new(16.).id("sign-in-own-spin")).child(tr("正在连接…", "Connecting…"))),
        failed => d
            .children(match failed { Some(Setup::Failed { message }) => Some(note(message, color::destructive())), _ => None })
            .child(small("sign-in-own", tr("使用自己的服务器", "Use your own server")).text_color(color::muted_foreground()).on_click(cx.listener(|_, _, _, cx| {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                Cloud::connect(&text, cx);
                cx.notify();
            }))),
    }
}

/// 扫码 when this device is let into end-to-end encrypted sync (cloud-e2ee.md §6.3): the platform's own
/// scanner (iOS: `ios_scan`'s camera screen; Android: Google's code scanner, QuietActivity.scanQr). The
/// other device's `quietmd://pair?…` code comes back as a link does, as when the system camera opens it
/// (`local_files::open_link`). Err: what to say instead (no camera here, or it isn't allowed).
#[cfg(mobile)]
pub fn scan_pair() -> Result<(), &'static str> {
    #[cfg(target_os = "ios")]
    return match crate::ios_scan::scan() {
        crate::ios_scan::Scan::Started => Ok(()),
        crate::ios_scan::Scan::Denied => Err(tr("Quiet 没有使用相机的权限，可以在系统设置里打开。", "Quiet isn’t allowed to use the camera. You can turn it on in Settings.")),
        crate::ios_scan::Scan::Unavailable => Err(tr("这台设备上没有可用的相机。", "There’s no camera available on this device.")),
    };
    #[cfg(target_os = "android")]
    return if crate::android::has_play_services() && crate::android::scan_qr() { Ok(()) }
        else { Err(tr("这台设备不能在 Quiet 里扫码，可以用系统相机扫另一台设备上的二维码。", "This device can’t scan in Quiet. Scan the code on your other device with the system camera instead.")) };
}
