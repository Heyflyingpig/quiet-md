//! End-to-end encryption in 设置 › 同步 (docs/design/cloud-e2ee.md §15; the user, 2026-12-10: 足够安全，又不给用户增加
//! 心智负担): one quiet 端到端加密 row with a lock on the home and its page (what it means in a sentence, the devices
//! that can open the files with 移除, a QR code for a phone, the recovery code, optional), a lock beside each
//! encrypted folder, and on top of the home only what needs the person: a new device asking (允许, after the four
//! digits match), this device waiting to be let in, how a pairing ended, and once, 导出恢复码 while only this
//! device can open the files. No warnings, nothing to fill in, never the word 密钥.

use super::*;
use crate::cloud::E2eeAct;
use crate::design::{Button, ButtonSize, Card, Item, Notice, Spinner, color, geo, icon};
use crate::settings::group;
use gpui::prelude::FluentBuilder;
use gpui::FontWeight;

fn act(on: &OnAct, a: E2eeAct) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static { send(on, Act::E2ee(a)) }

/// What this device is called in the lists.
fn here() -> &'static str { if crate::cloud::web_client() { tr("这个浏览器", "This browser") } else if crate::cloud::sync_first() { tr("这台设备", "This device") } else { tr("这台电脑", "This computer") } }

/// A phone joins by scanning another device's code too (`crate::cloud::scan_pair`).
const MOBILE: bool = cfg!(any(target_os = "ios", target_os = "android"));

/// 用恢复码找回…: for when no other device is at hand (low-key, a link).
fn recover_link(on: &OnAct) -> AnyElement {
    Button::link("sync-e2ee-recover").sized(ButtonSize::Sm).label(tr("用恢复码找回…", "Use a Recovery Code…")).on_click(send(on, Act::RecoverWords))
        .relative().children(crate::devtools::anchor_probe("sync-e2ee-recover")).into_any_element()
}

pub fn several_text() -> String { crate::settings::tr("有多个设备同时请求加入，为了安全没有允许。请在新设备上取消，再重新发起。", "Several devices are asking to join at once, so none was let in, to be safe. Cancel on the new device and ask again.").into() }

/// What a pairing or a recovery that stopped says to the person (its error, from the engine).
pub(crate) fn stopped_text(e: &str) -> String {
    use crate::settings::tr;
    // The web worker's errors come as the engine's `Error` says them: what it says inside is the same.
    let e = e.strip_prefix("end-to-end encrypted, locked here: ").unwrap_or(e);
    if e.starts_with("password: ") { tr("恢复密码不对，请再输一次。", "That recovery password isn’t right. Try again.").into() }
    else if e == "several asking" { several_text() }
    else if e.starts_with("recovery: ") { tr("恢复码不对，请对照着再输一次。", "That recovery code isn’t right. Check it and try again.").into() }
    else if e.contains("didn't match") && e.contains("digits") { tr("数字不一样，已经取消，没有共享任何内容。", "The digits didn’t match, so it stopped. Nothing was shared.").into() }
    else if e.contains("stopped the pairing") { tr("另一台设备没有允许。", "The other device didn’t allow it.").into() }
    // the request gone from the service: the other device said no and closed it, or it ran out
    else if e.contains("no such pairing") { tr("另一台设备没有允许，或者等得太久已经失效。", "The other device didn’t allow it, or it waited too long.").into() }
    else if e.contains("not asking") { tr("这个二维码已经失效，请在另一台设备上重新打开。", "This code is no longer valid. Open it again on the other device.").into() }
    else if e.contains("ran out of time") { tr("等了太久，已经取消。", "It waited too long and stopped.").into() }
    // the connection's and the service's own words ("offline: The request timed out.") are for the log
    else if e.starts_with("offline: ") { tr("连不上云端，检查网络后再试。", "Couldn’t reach the cloud. Check your connection and try again.").into() }
    else if e.starts_with("not signed in or not allowed: ") { tr("登录已失效，重新登录后再试。", "Your sign-in has expired. Sign in again and try once more.").into() }
    else if e.starts_with("not found: ") { tr("新设备已经取消了请求，或者请求已经过期。", "The new device cancelled its request, or the request expired.").into() }
    else { log::warn!("e2ee: pairing stopped: {e}"); tr("没有完成，请再试一次。", "It didn’t finish. Try again.").into() }
}

fn join_title() -> &'static str {
    if crate::cloud::web_client() { tr("让这个浏览器加入", "Let this browser in") } else if crate::cloud::sync_first() { tr("让这台设备加入", "Let this device in") } else { tr("让这台电脑加入", "Let this computer in") }
}

/// The four digits both screens show, large enough to compare at a glance.
fn digits(d: &str) -> AnyElement {
    div().h(px(32.)).flex().items_center().px(px(4.)).text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground())
        .child(d.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ")).into_any_element()
}

/// When a request was made, as words: 刚刚, 3 分钟前 (`since`: ms since 1970).
fn ago(since: u64) -> String {
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    match now.saturating_sub(since) / 60_000 {
        _ if since == 0 => tr("刚刚", "just now").into(),
        0 => tr("刚刚", "just now").into(),
        1 => tr("1 分钟前", "1 minute ago").into(),
        m => crate::localized_format!("{} 分钟前", "{} minutes ago", m),
    }
}

/// How a device came in, when not let in by another: shown on the others so it stands out.
fn via(v: &str) -> Option<&'static str> {
    match v {
        "recovery" => Some(tr("通过恢复码加入", "Joined with the recovery code")),
        "password" => Some(tr("通过恢复密码加入", "Joined with the recovery password")),
        "escrow" => Some(if cfg!(target_os = "android") { tr("从 Google 备份恢复", "Restored from a Google backup") } else { tr("从 iCloud 钥匙串恢复", "Restored from iCloud Keychain") }),
        _ => None,
    }
}

/// The home's 端到端加密 row's note: the lock, and a word when this device waits.
pub fn note(e: &E2ee) -> (Option<AnyElement>, String) {
    let lock = icon("lock", 14., color::muted_foreground()).into_any_element();
    if e.waiting { (Some(lock), tr("等待允许", "Waiting to be allowed").into()) } else { (Some(lock), tr("已开启", "On").into()) }
}

/// Why a browser waits for the account's first app: its folders already encrypted, or (synced in the clear so far,
/// they go on syncing) the next ones will be once an app has made the keys.
fn needs_app_text(e: &E2ee) -> &'static str {
    if e.encrypted.is_empty() { tr("这个账号开启了端到端加密，但还没有设备生成密钥。现在的文件夹照常同步；在电脑或手机上打开 Quiet 之后，就能在那里允许这个浏览器。", "End-to-end encryption is on for this account, but no device has made the keys yet. Your folders keep syncing as they are. Once you open Quiet on a computer or phone, you can allow this browser from there.") }
    else { tr("这个账号的文件夹是端到端加密的。在电脑或手机上登录 Quiet 之后，就能在那里允许这个浏览器。", "This account’s folders are end-to-end encrypted. Once you sign in to Quiet on a computer or phone, you can allow this browser from there.") }
}

/// The main area's note while this device (a browser above all) waits to be let in and no folder is open: what
/// to do and, with 打开同步设置, where; None when it doesn't wait.
pub fn waiting_note(e: &E2ee) -> Option<Notice> {
    if !e.on || !e.waiting { return None }
    if e.needs_app {
        return Some(Notice::new(needs_app_text(e))
            .title(tr("先在电脑或手机上打开 Quiet", "Open Quiet on a computer or phone first")))
    }
    Some(match &e.pairing {
        Some(Pairing::Asking { digits: Some(d) }) => Notice::new(tr("在另一台设备上核对这四位数，一样就点「允许」。", "Check these four digits on the other device, then tap Allow there.")).action(digits(d))
            .title(if crate::cloud::web_client() { tr("让这个浏览器加入", "Let this browser in") } else { join_title() }),
        _ if crate::cloud::web_client() => Notice::new(tr("这个浏览器还没加入，加入后才能打开加密的文件夹。", "This browser hasn’t joined yet. Once it has, it can open your encrypted folders.")),
        _ => Notice::new(tr("你的文件夹是端到端加密的。在已登录的电脑或手机上打开 设置 › 同步，点「允许」，这里就能打开它们。", "Your folders are end-to-end encrypted. Open Settings › Sync on a computer or phone that’s signed in and choose Allow, and they’ll open here.")).title(join_title()),
    })
}

/// On top of a folder page and a phone's home, so it isn't only in 设置 › 同步: this device waiting to be let in
/// (`locked`: the encrypted folders it can't open yet), a new device asking (允许, then the four digits).
pub fn home_alerts(e: &E2ee, locked: usize, on: &OnAct) -> Vec<AnyElement> {
    // the browser has its own (the empty page's, with the code to scan)
    if !e.on || crate::cloud::web_client() { return vec![] }
    let asked = matches!(e.pairing, Some(Pairing::Asking { digits: Some(_) }) | Some(Pairing::Stopped(_)));
    if e.waiting && !asked && !e.needs_app {
        let title = if locked > 0 { crate::localized_count!(locked, "{} 个加密的文件夹还打不开", "{} encrypted folder can’t be opened yet", "{} encrypted folders can’t be opened yet", locked) } else { join_title().to_string() };
        return vec![Notice::new(tr("在另一台设备上允许，或输入恢复码：在已登录的电脑或手机上打开 设置 › 同步，点「允许」。", "Allow it on another device, or enter your recovery code: open Settings › Sync on a computer or phone that’s signed in and choose Allow."))
            .title(title)
            .action(Button::outline("home-e2ee-recover").sized(ButtonSize::Sm).label(tr("输入恢复码…", "Enter Recovery Code…")).on_click(send(on, Act::RecoverWords)).relative().children(crate::devtools::anchor_probe("home-e2ee-recover")))
            .when(MOBILE, |n| n.action(Button::outline("home-e2ee-scan").sized(ButtonSize::Sm).label(tr("扫码加入", "Scan to Join")).on_click(send(on, Act::ScanPair))))
            .into_any_element()];
    }
    let mut e = e.clone();
    e.remind = false;
    alerts(&e, on)
}

impl Workspace {
    /// [`home_alerts`] laid out for a page (`pad`: its sides), or None when nothing needs the person.
    pub(crate) fn e2ee_banner(&self, pad: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = Cloud::status(cx);
        if !s.e2ee.on || !matches!(s.account, AccountState::SignedIn { .. }) { return None }
        let locked = s.elsewhere.iter().filter(|l| crate::cloud::locked(l)).count() + s.folders.iter().filter(|f| matches!(f.state, SyncState::Attention(Reason::Locked))).count();
        let e = s.e2ee.clone();
        let items = home_alerts(&e, locked, &self.cloud_on(cx));
        (!items.is_empty()).then(|| div().id("home-e2ee").w_full().flex_none().px(px(pad)).pt(px(8.)).pb(px(4.)).flex().flex_col().gap(px(8.)).children(items).into_any_element())
    }
}

/// On top of the home, only what needs the person.
pub fn alerts(e: &E2ee, on: &OnAct) -> Vec<AnyElement> {
    if !e.on { return vec![] }
    let mut out: Vec<AnyElement> = vec![];
    let sm = |id: &str, label: &str| Button::outline(SharedString::from(id.to_string())).sized(ButtonSize::Sm).label(label.to_string());
    let primary = |id: &str, label: &str| Button::primary(SharedString::from(id.to_string())).sized(ButtonSize::Sm).label(label.to_string());
    match (&e.pairing, e.waiting) {
        // this device asking to be let in (it does so by itself)
        (Some(Pairing::Asking { digits: Some(d) }), true) => out.push(Notice::new(tr("在另一台设备上核对这四位数，一样就点「允许」。", "Check these four digits on the other device, then tap Allow there."))
            .title(join_title()).action(digits(d)).action(recover_link(on)).into_any_element()),
        (Some(Pairing::Stopped(why)), true) => out.push(Notice::new(why.clone()).title(join_title())
            .action(sm("sync-e2ee-retry", tr("再试一次", "Try Again")).on_click(act(on, E2eeAct::Retry))).action(recover_link(on)).into_any_element()),
        // the account's first device is an app, never a browser (cloud-e2ee.md §9.3)
        (_, true) if e.needs_app => out.push(Notice::new(needs_app_text(e))
            .title(tr("先在电脑或手机上打开 Quiet", "Open Quiet on a computer or phone first")).into_any_element()),
        // the browser (the one that says which request is its own): 允许 on a signed-in device, or a phone scans it
        (_, true) if e.request.is_some() => {
            out.push(Notice::new(tr("打开同步的文件夹之前，要在一台已经登录的设备上允许这个浏览器：在那台设备上打开 设置 › 同步，点「允许」。", "Before it can open your synced folders, allow this browser on a device that’s already signed in: open Settings › Sync there and choose Allow."))
                .title(join_title()).into_any_element());
            if let Some(id) = &e.request {
                out.push(Card::new("sync-e2ee-request").w_full().items_center().py(px(24.)).child(div().flex().flex_col().items_center().gap(px(12.))
                    .child(qr(&format!("quietmd://allow?p={id}")))
                    .child(div().text_size(px(geo().text)).line_height(px(geo().text * 1.5)).text_color(color::muted_foreground()).child(tr("也可以用已登录 Quiet 的手机扫这个码。", "Or scan this code with a phone that’s signed in to Quiet."))))
                    .into_any_element());
            }
        }
        (_, true) => out.push(Notice::new(if crate::cloud::sync_first() { tr("打开同步的文件夹之前，要在一台已经登录的设备上允许这台设备：在那台设备上打开 设置 › 同步，点「允许」。", "Before it can open your synced folders, allow this device on one that’s already signed in: open Settings › Sync there and choose Allow.") }
                else { tr("打开同步的文件夹之前，要在一台已经登录的设备上允许这台电脑：在那台设备上打开 设置 › 同步，点「允许」。", "Before it can open your synced folders, allow this computer on a device that’s already signed in: open Settings › Sync there and choose Allow.") })
            .title(join_title()).action(recover_link(on)).when(MOBILE, |n| n.action(sm("sync-e2ee-scan", tr("扫码加入", "Scan to Join")).on_click(send(on, Act::ScanPair)))).into_any_element()),
        // a new device asking, here
        (Some(Pairing::Allowing { digits: Some(d) }), false) => out.push(Notice::new(tr("新设备上显示的也是这四位数吗？一样就允许，它就能打开你同步的文件夹。", "Does the new device show the same four digits? If so, allow it, and it can open your synced folders."))
            .title(tr("核对数字", "Check the digits")).action(digits(d))
            .action(primary("sync-e2ee-yes", tr("一样，允许", "They Match, Allow")).on_click(act(on, E2eeAct::Answer(true))).relative().children(crate::devtools::anchor_probe("sync-e2ee-yes")))
            .action(sm("sync-e2ee-no", tr("不一样", "They Don’t Match")).on_click(act(on, E2eeAct::Answer(false)))).into_any_element()),
        (Some(Pairing::Allowing { digits: None }), false) => out.push(Notice::new(tr("正在连接新设备…", "Connecting to the new device…")).title(tr("新设备请求接入", "A new device is asking to join"))
            .action(Spinner::new(14.).id("sync-e2ee-connecting")).action(sm("sync-e2ee-cancel", tr("取消", "Cancel")).on_click(act(on, E2eeAct::Cancel))).into_any_element()),
        (Some(Pairing::Stopped(why)), false) => out.push(Notice::new(why.clone()).action(sm("sync-e2ee-ok", tr("好", "OK")).on_click(act(on, E2eeAct::Cancel))).into_any_element()),
        // Two or more at once: one may be forged by someone holding this account's session (they can ask, not
        // let in), so none is offered; the real new device asks again on its own.
        (_, false) if e.joins.len() > 1 && !matches!(e.pairing, Some(Pairing::Showing { .. })) => out.push(Notice::new(tr("有多个设备同时请求加入，为了安全，现在不能允许。请在新设备上取消，再重新发起。", "Several devices are asking to join at once, so none can be allowed right now, to be safe. Cancel on the new device and ask again."))
            .title(tr("多个设备同时请求加入", "Several devices are asking to join"))
            .action(sm("sync-e2ee-ignore-all", tr("忽略", "Ignore")).on_click({ let ids: Vec<String> = e.joins.iter().map(|j| j.id.clone()).collect(); let on = on.clone(); move |_, w, cx| for id in &ids { on(Act::E2ee(E2eeAct::Ignore(id.clone())), w, cx) } }))
            .into_any_element()),
        // One: when it was made (the service's clock) and how to judge it: by whether you just asked on a new
        // device, not by a name (the asking device names itself).
        (_, false) if !e.joins.is_empty() && !matches!(e.pairing, Some(Pairing::Showing { .. })) => out.push(Notice::new(crate::localized_format!("{}发起。如果不是你刚在新设备上发起的，请不要允许。允许前会核对两边显示的四位数。", "Asked {}. If you didn’t just ask on a new device, don’t allow it. You’ll check four digits on both before it’s let in.", ago(e.joins[0].since)))
            .title(tr("新设备请求接入", "A new device is asking to join"))
            .action(primary("sync-e2ee-allow", tr("允许…", "Allow…")).on_click(act(on, E2eeAct::Allow(e.joins[0].id.clone()))).relative().children(crate::devtools::anchor_probe("sync-e2ee-allow")))
            .action(Button::ghost("sync-e2ee-ignore").sized(ButtonSize::Sm).label(tr("忽略", "Ignore")).on_click(act(on, E2eeAct::Ignore(e.joins[0].id.clone())))).relative().into_any_element()),
        _ => {}
    }
    if e.remind && !e.waiting && e.pairing.is_none() && e.joins.is_empty() {
        out.push(Notice::new(if crate::cloud::sync_first() { tr("现在只有这台设备能打开同步的文件夹。导出一份恢复码收好，万一它丢了，也能找回云端的文件。", "Only this device can open your synced folders right now. Export a recovery code and keep it safe, so you can get your files back from the cloud if it’s ever lost.") }
                else { tr("现在只有这台电脑能打开同步的文件夹。导出一份恢复码收好，万一它丢了，也能找回云端的文件。", "Only this computer can open your synced folders right now. Export a recovery code and keep it safe, so you can get your files back from the cloud if it’s ever lost.") })
            .title(tr("备一份恢复码（可选）", "Keep a recovery code (optional)"))
            .action(sm("sync-e2ee-remind-export", tr("导出恢复码…", "Export Recovery Code…")).on_click(send(on, Act::Recovery)))
            .action(Button::ghost("sync-e2ee-remind-no").sized(ButtonSize::Sm).label(tr("不用了", "No Thanks")).on_click(act(on, E2eeAct::Dismiss))).into_any_element());
    }
    out
}

/// The page: what it means, a QR code being shown, the devices, adding one, the recovery code.
pub fn page(e: &E2ee, on: &OnAct) -> Vec<AnyElement> {
    let g = geo();
    let mut out: Vec<AnyElement> = vec![];
    out.push(group("sync-e2ee-about", None, vec![div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_start().gap(px(12.))
        .child(div().h(px(g.text * 1.5)).flex().items_center().child(icon("lock", 16., color::foreground())))
        .child(div().flex_1().min_w_0().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground())
            .child(crate::ui::ui_para(SharedString::from(tr("文件在你的设备上加密后才上传。Quiet 的服务器只存加密后的内容，只有你允许过的设备能打开。", "Files are encrypted on your devices before they upload. Quiet’s servers keep only the encrypted copy; only devices you’ve allowed can open it.")))))
        .into_any_element()]).into_any_element());
    if let Some(Pairing::Showing { code, digits: d }) = &e.pairing { out.push(showing(code, d.as_deref(), on)) }
    if !e.devices.is_empty() {
        let rows = e.devices.iter().map(|d| {
            let name = if d.name.is_empty() { tr("未命名设备", "Unnamed device").to_string() } else { d.name.clone() };
            // two of one name (two Macs both called after the machine): told apart by when each joined
            let twin = e.devices.iter().any(|x| x.id != d.id && x.name == d.name);
            let joined = (twin && d.since > 0).then(|| crate::localized_format!("{}加入", "Joined {}", super::ago(d.since)));
            let desc = [d.here.then(|| here().to_string()), via(&d.via).map(str::to_string), joined].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let mut item = Item::new(name).description((!desc.is_empty()).then_some(desc));
            if !d.here {
                item = item.child(Button::outline(SharedString::from(format!("sync-e2ee-remove-{}", d.id))).sized(ButtonSize::Sm).label(tr("移除…", "Remove…"))
                    .on_click(send(on, Act::Ask(super::space::Ask::RemoveDevice { id: d.id.clone(), name: d.name.clone() }))));
            }
            div().w_full().child(item).into_any_element()
        }).collect();
        out.push(group("sync-e2ee-devices", Some(tr("能打开文件的设备", "Devices that can open your files")), rows).into_any_element());
    }
    if !e.waiting {
        let showing = matches!(e.pairing, Some(Pairing::Showing { .. }));
        out.push(group("sync-e2ee-add", None, vec![div().w_full().child(Item::new(tr("添加设备", "Add a device").to_string())
            .description(Some(tr("新设备登录后会自己请求接入，在这里允许就好；手机也可以扫码加入。", "A new device asks to join once it’s signed in; allow it here. A phone can also scan a code.").to_string()))
            .child(Button::outline("sync-e2ee-qr").sized(ButtonSize::Sm).label(tr("显示二维码", "Show QR Code")).disabled(showing).on_click(act(on, E2eeAct::ShowQr)))).into_any_element()]).into_any_element());
    }
    if e.recovery {
        out.push(group("sync-e2ee-recovery", None, vec![div().w_full().child(Item::new(tr("恢复码（可选）", "Recovery code (optional)").to_string())
            .description(Some(tr("所有设备都丢了时，用它找回云端的文件。抄下来放在安全的地方。", "If you ever lose every device, it gets your files back from the cloud. Write it down and keep it somewhere safe.").to_string()))
            .child(Button::outline("sync-e2ee-export").sized(ButtonSize::Sm).label(tr("导出恢复码…", "Export Recovery Code…")).on_click(send(on, Act::Recovery)))).into_any_element()]).into_any_element());
        // §6.4: off by default, out of the way; turning it on lowers the protection to the password's strength
        let toggle = { let on = on.clone(); let pw = e.password; crate::settings::switch("sync-e2ee-password", e.password).on_click(move |_, w, cx| on(if pw { Act::Ask(super::space::Ask::PasswordOff) } else { Act::SetPassword }, w, cx)) };
        let mut item = Item::new(tr("恢复密码", "Recovery password").to_string())
            .description(Some(tr("只有一台设备时的兜底：设备丢了、恢复码也找不到时，用密码找回。打开后，安全程度就取决于这个密码。", "A fallback if you have only one device: if it’s lost and the recovery code can’t be found, a password gets your files back. With it on, your files are only as safe as the password.").to_string()));
        if e.password { item = item.child(Button::outline("sync-e2ee-password-change").sized(ButtonSize::Sm).label(tr("更换…", "Change…")).on_click(send(on, Act::SetPassword))) }
        out.push(group("sync-e2ee-advanced", Some(tr("高级", "Advanced")), vec![div().w_full().child(item.child(div().relative().child(toggle).children(crate::devtools::anchor_probe("sync-e2ee-password")))).into_any_element()]).into_any_element());
    }
    out
}

/// The QR code for a phone, then, once it has answered, the digits to compare.
fn showing(code: &str, d: Option<&str>, on: &OnAct) -> AnyElement {
    let g = geo();
    let body: AnyElement = match d {
        Some(d) => div().flex().flex_col().items_center().gap(px(12.))
            .child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(tr("手机上显示的也是这四位数吗？", "Does the phone show the same four digits?")))
            .child(digits(d))
            .child(div().flex().gap(px(8.))
                .child(Button::primary("sync-e2ee-qr-yes").sized(ButtonSize::Sm).label(tr("一样，允许", "They Match, Allow")).on_click(act(on, E2eeAct::Answer(true))))
                .child(Button::outline("sync-e2ee-qr-no").sized(ButtonSize::Sm).label(tr("不一样", "They Don’t Match")).on_click(act(on, E2eeAct::Answer(false)))))
            .into_any_element(),
        None if code.is_empty() => div().h(px(QR + 40.)).flex().items_center().justify_center().child(Spinner::new(16.).id("sync-e2ee-qr-wait")).into_any_element(),
        None => div().flex().flex_col().items_center().gap(px(12.))
            .child(qr(code))
            .child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(tr("在手机上登录 Quiet，扫这个码。", "Sign in to Quiet on your phone and scan this code.")))
            .child(Button::outline("sync-e2ee-qr-cancel").sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(act(on, E2eeAct::Cancel)))
            .into_any_element(),
    };
    Card::new("sync-e2ee-showing").w_full().items_center().py(px(24.)).child(body).into_any_element()
}

/// The QR code's side.
const QR: f32 = 176.;

/// `code` as a QR code: dark modules on white with a quiet zone, white in the dark look too (scanners want it).
pub fn qr(code: &str) -> AnyElement {
    let Ok(q) = qrcode::QrCode::new(code.as_bytes()) else { return div().into_any_element() };
    let n = q.width();
    let dark: Vec<bool> = q.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    div().size(px(QR + 24.)).p(px(12.)).rounded(px(crate::design::R)).bg(gpui::white())
        .child(canvas(|_, _, _| {}, move |b, _, window, _| {
            let m = b.size.width / n as f32;
            for y in 0..n { for x in 0..n {
                if dark[y * n + x] { window.paint_quad(fill(Bounds::new(point(b.left() + m * x as f32, b.top() + m * y as f32), gpui::size(m, m)), gpui::black())) }
            } }
        }).size(px(QR)))
        .into_any_element()
}

// ---- the dialogs: 用恢复码找回 (or the recovery password), and setting the recovery password

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormKind { Words, Password, SetPassword }

pub struct Form { kind: FormKind, a: Entity<crate::input::TextField>, b: Entity<crate::input::TextField>, busy: bool, error: Option<String> }

/// Why a new recovery password isn't taken yet, if not (§6.4: 12 or more, zxcvbn 3 or more).
fn weak(pw: &str, again: &str) -> Option<&'static str> {
    if pw.chars().count() < fdl_core::remote::cloud::e2ee::recovery::MIN_PASSWORD { return Some(tr("至少要 12 位。", "Use at least 12 characters.")) }
    #[cfg(not(target_family = "wasm"))]
    if zxcvbn::zxcvbn(pw, &[]).score() < zxcvbn::Score::Three { return Some(tr("这个密码太容易被猜出，换一个更长、更不常见的。", "That password is too easy to guess. Try a longer, less common one.")) }
    if pw != again { return Some(tr("两次输入的不一样。", "The two don’t match.")) }
    None
}

impl Workspace {
    pub(crate) fn open_e2ee_form(&mut self, kind: FormKind, window: &mut Window, cx: &mut Context<Self>) {
        let field = |hint: &str, masked: bool, cx: &mut Context<Self>| cx.new(|cx| { let mut f = crate::input::TextField::new(hint.to_string(), cx); f.max_len = Some(400); f.size = 14.; f.masked = masked; f });
        let (a, b) = match kind {
            FormKind::Words => (field(tr("如 ABCD-EFGH-…，以前的 24 个词也可以", "Like ABCD-EFGH-…, or the 24 words of an older code"), false, cx), field("", true, cx)),
            FormKind::Password => (field(tr("恢复密码", "Recovery password"), true, cx), field("", true, cx)),
            FormKind::SetPassword => (field(tr("至少 12 位", "At least 12 characters"), true, cx), field(tr("再输一次", "Type it again"), true, cx)),
        };
        for f in [&a, &b] {
            cx.subscribe_in(f, window, |w, _, ev: &crate::input::TextFieldEvent, window, cx| match ev {
                crate::input::TextFieldEvent::Submit => w.submit_e2ee_form(window, cx),
                crate::input::TextFieldEvent::Cancel => w.close_e2ee_form(window, cx),
                crate::input::TextFieldEvent::Changed => if let Some(f) = &mut w.e2ee_recover && f.error.is_some() { f.error = None; cx.notify() },
                _ => {}
            }).detach();
        }
        let h = a.focus_handle(cx);
        window.focus(&h, cx);
        self.e2ee_recover = Some(Form { kind, a, b, busy: false, error: None });
        cx.notify();
    }

    fn close_e2ee_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.e2ee_recover = None;
        window.dismiss_virtual_keyboard();
        cx.notify();
    }

    /// Finding the keys again goes to the runtime, and the dialog waits for it with a spinner (a slow network takes a
    /// minute or two): closed once in, or what went wrong under the field (a mistyped code); a new password is
    /// set here, and the dialog waits for it too (Argon2id, about a second).
    fn submit_e2ee_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.e2ee_recover else { return };
        if f.busy { return }
        let text = f.a.read(cx).text.clone();
        match f.kind {
            FormKind::Words | FormKind::Password => {
                let words = f.kind == FormKind::Words;
                if text.trim().is_empty() { return }
                f.busy = true;
                f.error = None;
                Cloud::e2ee(if words { E2eeAct::Recover(text.trim().to_string()) } else { E2eeAct::RecoverPassword(text) }, cx);
                window.dismiss_virtual_keyboard();
                cx.spawn_in(window, async move |this, cx| loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                    let done = this.update_in(cx, |w, window, cx| {
                        let Some(f) = &mut w.e2ee_recover else { return true };
                        if !f.busy { return true }
                        let e = Cloud::status(cx).e2ee.clone();
                        if e.recovering { return false }
                        match e.recover_error { Some(why) => { f.busy = false; f.error = Some(why); cx.notify() } None => w.close_e2ee_form(window, cx) }
                        true
                    }).unwrap_or(true);
                    if done { break }
                }).detach();
                cx.notify();
            }
            FormKind::SetPassword => {
                let again = f.b.read(cx).text.clone();
                if let Some(why) = weak(&text, &again) { f.error = Some(why.into()); cx.notify(); return }
                f.busy = true;
                let task = Cloud::set_recovery_password(Some(text), cx);
                cx.spawn_in(window, async move |this, cx| {
                    let r = task.await;
                    let _ = this.update_in(cx, |w, window, cx| match r {
                        Ok(()) => w.close_e2ee_form(window, cx),
                        Err(e) => if let Some(f) = &mut w.e2ee_recover { f.busy = false; f.error = Some(crate::localized_format!("没能设置：{}", "Couldn’t set it: {}", e)); cx.notify() },
                    });
                }).detach();
                cx.notify();
            }
        }
    }

    /// 改用恢复密码 / 改用恢复码 in the finding dialog.
    fn switch_e2ee_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.e2ee_recover else { return };
        let kind = if f.kind == FormKind::Words { FormKind::Password } else { FormKind::Words };
        self.open_e2ee_form(kind, window, cx);
    }

    pub(crate) fn render_e2ee_recover(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.e2ee_recover.as_ref()?;
        let vw = f32::from(window.viewport_size().width);
        let phone = crate::cloud::sync_first();
        let (title, lede, go) = match f.kind {
            FormKind::Words => (tr("用恢复码找回", "Use a Recovery Code"), if crate::cloud::web_client() { tr("输入导出过的恢复码，这个浏览器就能打开同步的文件夹。", "Enter a recovery code you exported, and this browser can open your synced folders.") } else if phone { tr("输入导出过的恢复码，这台设备就能打开同步的文件夹。", "Enter a recovery code you exported, and this device can open your synced folders.") } else { tr("输入导出过的恢复码，这台电脑就能打开同步的文件夹。", "Enter a recovery code you exported, and this computer can open your synced folders.") }.to_string(), tr("找回", "Recover")),
            FormKind::Password => (tr("用恢复密码找回", "Use the Recovery Password"), if crate::cloud::web_client() { tr("输入设置过的恢复密码，这个浏览器就能打开同步的文件夹。", "Enter the recovery password you set, and this browser can open your synced folders.") } else if phone { tr("输入设置过的恢复密码，这台设备就能打开同步的文件夹。", "Enter the recovery password you set, and this device can open your synced folders.") } else { tr("输入设置过的恢复密码，这台电脑就能打开同步的文件夹。", "Enter the recovery password you set, and this computer can open your synced folders.") }.to_string(), tr("找回", "Recover")),
            FormKind::SetPassword => (tr("设置恢复密码", "Set a Recovery Password"), tr("服务器会保存一份用这个密码加密的副本：密码越弱，越容易被猜出。设备丢了、恢复码也找不到时，用它找回文件。", "The server keeps a copy locked with this password: the weaker it is, the easier it is to guess. If your device is lost and the recovery code can’t be found, it gets your files back.").to_string(), tr("设置密码", "Set Password")),
        };
        let input = |id: &'static str, e: &Entity<crate::input::TextField>| div().w_full().relative().child(crate::design::Field::new(id).focused(e.read(cx).is_focused(window)).invalid(f.error.is_some()).child(div().flex_1().min_w_0().child(e.clone()))).children(crate::devtools::anchor_probe(id));
        let body = div().w_full().flex().flex_col().gap(px(8.)).child(input("e2ee-form-a", &f.a))
            .when(f.kind == FormKind::SetPassword, |d| d.child(input("e2ee-form-b", &f.b)))
            .children(f.busy.then(|| div().flex().items_center().gap(px(8.)).text_size(px(13.)).line_height(px(18.)).text_color(color::muted_foreground())
                .child(Spinner::new(14.).id("e2ee-form-busy")).child(if f.kind == FormKind::SetPassword { tr("正在设置…", "Setting it…") } else { tr("正在找回，网络慢时要一两分钟…", "Recovering. On a slow network this takes a minute or two…") })))
            .children(f.error.clone().map(|e| div().text_size(px(13.)).line_height(px(18.)).text_color(color::destructive()).child(crate::ui::ui_para(SharedString::from(e)))));
        let other = (f.kind != FormKind::SetPassword).then(|| div().relative().child(Button::link("e2ee-form-switch").sized(ButtonSize::Sm)
            .label(if f.kind == FormKind::Words { tr("改用恢复密码", "Use the Recovery Password Instead") } else { tr("改用恢复码", "Use the Recovery Code Instead") })
            .on_click(cx.listener(|w, _, window, cx| w.switch_e2ee_form(window, cx)))).children(crate::devtools::anchor_probe("e2ee-form-switch")));
        let dialog = crate::design::Dialog::new("e2ee-recover")
            .w(px(if crate::theme::compact(vw) { (vw - 32.).min(460.) } else { 460. }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .closable(cx.listener(|w, _, window, cx| w.close_e2ee_form(window, cx)))
            .title(title)
            .description(lede)
            .child(body)
            .footer({
                let buttons = div().flex().items_center().justify_end().gap(px(8.))
                    .child(Button::outline("e2ee-recover-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, window, cx| w.close_e2ee_form(window, cx))))
                    .child(Button::primary("e2ee-recover-go").label(go).disabled(f.busy).on_click(cx.listener(|w, _, window, cx| w.submit_e2ee_form(window, cx)))
                        .relative().children(crate::devtools::anchor_probe("e2ee-recover-go")));
                // A phone's card has no room for the switch beside the buttons (Use the Recovery Password
                // Instead pushed Recover off it): the switch on its own line over them
                if crate::theme::compact(vw) { div().w_full().flex().flex_col().gap(px(8.)).children(other).child(buttons) }
                else { div().w_full().flex().items_center().gap(px(8.)).child(div().flex_1().children(other)).child(buttons) }
            });
        Some(crate::design::scrim().child(dialog).into_any_element())
    }
}
