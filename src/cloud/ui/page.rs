//! Settings › Sync, where a folder is kept on this computer or in the cloud (the old 文件夹 and 账号
//! pages in one, 2026-12-04; folded into a home and four pages, 2026-12-09, docs/design/cloud-space.md §0):
//! signed out, one sentence, 用 Google 登录, 通过 Apple 登录 and 用邮箱登录 (its dialog, `email`); signing in, 请在
//! 浏览器中完成登录 and 取消 — either way this computer's folders under it. Signed in, the home: what needs the
//! person on top (only then), the account with one line on the folders and its space, the folders (each its
//! name, state, ⋯ and switch; 添加文件夹; the cloud's other folders and the recently removed ones folded into a
//! row each), a row to each page (登录方式 with 注销账号, 登录的设备 with 退出所有设备, 云端空间, 导出数据), then
//! 退出登录. The account is managed here, not on a web page (docs/design/cloud-sync.md §0.2). Drawn from a
//! [`CloudStatus`] and a [`View`] alone, so the 组件库 panel shows every state.

use super::*;
use crate::design::{Avatar, Button, ButtonSize, Card, Item, Notice, Progress, Separator, Spinner, color, geo, icon};
use gpui::FontWeight;
use crate::ui::TipExt as _;
use crate::settings::group;
use fdl_core::remote::cloud::api::{DeletedLibrary, Export, Library, Session};
use gpui::prelude::FluentBuilder;

/// What only this computer adds (`Workspace::local_folders`): each folder's place by key (shown on hovering its
/// name), whether a folder can be removed from the list, 添加文件夹 under the list, and the folders another
/// service syncs. None on the web and in the 组件库 panel.
/// `under`: what goes under a folder's row (its Git mirror's line or form, `mirror_settings`).
pub struct Local { pub rows: std::collections::HashMap<String, String>, pub add: AnyElement, pub drives: std::collections::HashMap<String, String>, pub under: std::collections::HashMap<String, AnyElement> }

/// 设置 › 同步's own pages, each behind a row of the home (2026-12-09: the home keeps the account, the folders
/// and these rows; what is rarely needed, or dangerous, is a page away).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sub { SignIns, Devices, Space, Export, Conflicts, Encryption }

impl Sub {
    pub fn title(self) -> &'static str {
        match self { Sub::SignIns => tr("登录方式", "Ways to sign in"), Sub::Devices => tr("登录的设备", "Where you’re signed in"), Sub::Space => tr("云端空间", "Cloud storage"), Sub::Export => tr("导出数据", "Export your data"), Sub::Conflicts => tr("待确认的改动", "Edits to review"), Sub::Encryption => tr("端到端加密", "End-to-end encryption") }
    }
}

/// Where the page is: its home or one of its pages, and which of the home's folded rows are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct View { pub sub: Option<Sub>, pub elsewhere: bool, pub deleted: bool }

/// A folded row of the home's folder list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold { Elsewhere, Deleted }

/// A sync service by the name people know it (`store::sync_drive`'s ids).
pub fn drive_name(id: &str) -> String {
    match id {
        "icloud" => tr("iCloud 云盘", "iCloud Drive").into(),
        "google" => tr("Google 云端硬盘", "Google Drive").into(),
        "nutstore" => tr("坚果云", "Nutstore").into(),
        "baidu" => tr("百度网盘", "Baidu Netdisk").into(),
        "onedrive" => "OneDrive".into(),
        "dropbox" => "Dropbox".into(),
        "box" => "Box".into(),
        other => other.to_string(),
    }
}

/// Under a folder another service keeps in sync already (RC, 2026-12-06): who, and what Quiet's
/// sync adds or doubles; the person chooses, nothing is stopped.
pub fn drive_note(id: &str, on: bool) -> String {
    let n = drive_name(id);
    match (id == "icloud", on) {
        (true, false) => crate::localized_format!("这个文件夹在{}里，已经在你的苹果设备之间同步。只在苹果设备上用，可以不开 Quiet 同步；要在 Windows、安卓或网页上用，再打开。", "This folder is in {}, so your Apple devices already keep it in sync. If you only use Apple devices, you can leave Quiet sync off; turn it on to use it on Windows, Android or the web.", n),
        (false, false) => crate::localized_format!("这个文件夹已经由 {} 同步。只在装了 {} 的电脑上用，可以不开 Quiet 同步；要在手机或网页上用，再打开。", "{} already keeps this folder in sync. If you only use it on computers with {}, you can leave Quiet sync off; turn it on to use it on your phone or the web.", n, n),
        (_, true) => crate::localized_format!("这个文件夹也由 {} 同步，云端会各存一份。同一篇在两台设备上同时改时，Quiet 会合并，{} 可能另存一份冲突副本。", "{} also keeps this folder in sync, so there are two copies in the cloud. If the same note changes on two devices at once, Quiet merges it, and {} may keep a conflict copy.", n, n),
    }
}

/// The page's body under its title: signed out or signing in, the card that says why, then the folders all
/// the same (each one's state, ⋯ and a switch that waits for a sign-in). Signed in, the home: what needs the
/// person, the account, the folders (the cloud's others and the recently removed folded), a row per page
/// (登录方式, 登录的设备, 云端空间, 导出数据) and 退出登录; or one of those pages (`view.sub`).
pub fn page(s: &CloudStatus, view: View, on: &OnAct, local: Option<Local>, inputs: Option<super::own::Inputs>) -> Div {
    let g = geo();
    let body = div().w_full().flex().flex_col().gap(px(g.section_gap)).when(super::own::shows_chooser(s), |d| d.child(super::own::chooser(s, on)));
    // A server of one's own: being set up, connected, or the connection gone.
    if super::own::choosing(s) { return body.child(super::own::setup(s, on, inputs)) }
    if let Some(srv) = &s.server {
        return match &s.account {
            // the home as with Quiet's service, the server's card for the account's, no 登录方式
            AccountState::SignedIn { .. } => match view.sub {
                None => body.children(match &s.setup { Some(Setup::Keep { link, app_link }) => Some(super::own::keep_notice(link, app_link, on)), _ => None }).children(alerts(s, on)).child(super::own::server_card(s, srv, on)).child(folders(s, view, on, local)).child(links_of(s, on, true)).child(super::own::footer(on)),
                Some(Sub::SignIns | Sub::Devices) => body.child(devices_of(&s.devices, on, true)),
                Some(Sub::Space) => body.child(storage(s)).children(super::space::space(s.space.as_ref().unwrap_or(&Default::default()), s, on)),
                Some(Sub::Export) => body.child(data(s.export.as_ref(), on)),
                Some(Sub::Conflicts) => body.child(conflicts(s, on)),
                Some(Sub::Encryption) => body.children(super::e2ee::alerts(&s.e2ee, on)).children(super::e2ee::page(&s.e2ee, on)),
            },
            _ => body.child(super::own::disconnected(srv, s, on, inputs)).children(local.map(|l| folders(s, view, on, Some(l)))),
        };
    }
    match &s.account {
        AccountState::SignedOut => body.child(signed_out(s.sign_in_error.as_deref(), on)).children(local.map(|l| folders(s, view, on, Some(l)))),
        AccountState::SigningIn => body.child(signing_in(on)).children(local.map(|l| folders(s, view, on, Some(l)))),
        AccountState::SignedIn { email, name, picture } => match view.sub {
            None => body.children(alerts(s, on)).child(account(name, email, picture.clone(), s, on)).child(folders(s, view, on, local)).child(links(s, on)).child(footer(on)),
            Some(Sub::SignIns) => body.children((!s.sign_ins.is_empty()).then(|| sign_ins(s, on))).child(delete_account(on)),
            Some(Sub::Devices) => body.child(devices(&s.devices, on)),
            Some(Sub::Space) => body.child(storage(s)).children(super::space::space(s.space.as_ref().unwrap_or(&Default::default()), s, on)),
            Some(Sub::Export) => body.child(data(s.export.as_ref(), on)),
            Some(Sub::Conflicts) => body.child(conflicts(s, on)),
            Some(Sub::Encryption) => body.children(super::e2ee::alerts(&s.e2ee, on)).children(super::e2ee::page(&s.e2ee, on)),
        },
        AccountState::Expired { email } => body.child(account("", email, None, s, on)).child(folders(s, view, on, local)).child(footer(on)),
    }
}

/// On top of the home, only when something needs the person: a folder that stopped (why, and what fixes it),
/// the cloud space full or nearly so (to 云端空间).
pub fn alerts(s: &CloudStatus, on: &OnAct) -> Vec<AnyElement> {
    let quota = s.usage.map(|u| u.quota);
    let mut out: Vec<AnyElement> = super::e2ee::alerts(&s.e2ee, on);
    out.extend(s.folders.iter().filter_map(|f| {
        let (text, fixes) = attention(f, quota)?;
        let id = format!("sync-alert-{}", f.key);
        let mut n = Notice::new(text).title(f.name.clone());
        for b in fix_buttons(&id, fixes, on) { n = n.action(b) }
        Some(n.into_any_element())
    }));
    // offline: what to try (the proxy, a domain of one's own for workers.dev), once for all the folders
    if s.folders.iter().any(|f| matches!(f.state, SyncState::Offline)) {
        let field = !web() && !cfg!(target_os = "ios");
        let text = match &s.server { Some(srv) => own_unreachable_text(&super::own::host(&srv.base), "", field), None => unreachable_text("unreachable:quiet:", field).unwrap_or_default() };
        out.push(Notice::new(text).title(tr("暂时连不上云端", "Can’t reach the cloud right now")).into_any_element());
    }
    let full_named = s.folders.iter().any(|f| matches!(f.state, SyncState::Attention(Reason::QuotaFull)));
    if let Some(u) = s.usage && u.quota > 0 && !full_named {
        let share = (u.current + u.history) as f64 / u.quota as f64;
        let manage = || Button::outline("sync-alert-space").sized(ButtonSize::Sm).label(tr("管理空间", "Manage Storage")).on_click(send(on, Act::Go(Some(Sub::Space))));
        if share >= 1. {
            out.push(Notice::new(tr("新的改动只留在这台设备上，腾出空间后自动补传。", "New changes stay on this device and upload once there’s room.")).title(tr("云端空间已满", "Cloud storage is full")).action(manage()).into_any_element());
        } else if share >= 0.8 {
            out.push(Notice::new(tr("清除旧的历史版本或清空回收站能腾出空间。", "Clearing old version history or emptying the Trash makes room.")).title(tr("云端空间快满了", "Cloud storage is almost full")).action(manage()).into_any_element());
        }
    }
    out
}

/// The account card's second line: how many folders sync and how they are, as one word.
fn summary(s: &CloudStatus) -> String {
    let on: Vec<&FolderSync> = s.folders.iter().filter(|f| f.library.is_some()).collect();
    if on.is_empty() {
        // a computer that has none of the account's folders yet: say the cloud has some, not that there are none
        let n = s.elsewhere.len();
        if n == 0 { return tr("还没有同步的文件夹", "No folders syncing yet").into() }
        let here = if web() { tr("这个浏览器还没有打开文件夹", "None open in this browser yet") } else if phone_like() { tr("这台设备还没有同步文件夹", "None syncing on this device yet") } else { tr("这台电脑还没有同步文件夹", "None syncing on this computer yet") };
        return format!("{here} · {}", crate::localized_count!(n, "云端有 {} 个", "{} in the cloud", "{} in the cloud", n));
    }
    let any = |p: fn(&SyncState) -> bool| on.iter().any(|f| p(&f.state));
    let word = if any(|x| matches!(x, SyncState::Attention(_))) { tr("需要处理", "Needs attention") }
        else if any(|x| matches!(x, SyncState::Syncing { phase, .. } if *phase != Phase::Checking)) { tr("正在同步", "Syncing") }
        else if any(|x| matches!(x, SyncState::Offline)) { tr("离线", "Offline") }
        else if any(|x| matches!(x, SyncState::Paused { .. })) { tr("已暂停", "Paused") }
        else { tr("已同步", "Synced") };
    format!("{} · {word}", crate::localized_count!(on.len(), "{} 个文件夹", "{} folder", "{} folders", on.len()))
}

/// 云端空间's own card: the account's space, split by folder, with what to do when it is nearly full.
fn storage(s: &CloudStatus) -> Card {
    let g = geo();
    let mut card = Card::new("sync-storage").w_full();
    if let Some(u) = &s.usage {
        card = card.child(div().w_full().px(px(g.item_px)).py(px(g.item_py)).child(super::space::usage(u, s.space.as_ref().and_then(|v| v.space.as_ref()), true, None)));
    }
    card
}

/// The home's rows to its pages, each saying in brief what is there (云端空间's is 管理 on the account card).
fn links(s: &CloudStatus, on: &OnAct) -> Div { links_of(s, on, false) }

/// [`links`]; on a server of one's own (`own`) there are no sign-in methods, only the devices connected.
fn links_of(s: &CloudStatus, on: &OnAct, own: bool) -> Div {
    let ways: Vec<&str> = [("google", "Google"), ("apple", "Apple"), ("email", tr("邮箱", "Email"))].into_iter().filter(|(p, _)| s.sign_ins.iter().any(|m| m.provider == *p)).map(|(_, n)| n).collect();
    let export = match &s.export {
        Some(x) if x.status == "running" => tr("正在打包…", "Packing…").to_string(),
        Some(x) if x.status == "ready" && x.expires.is_some_and(|e| e > crate::time::now() * 1000) => tr("可以下载", "Ready to download").to_string(),
        _ => String::new(),
    };
    let devices = if s.devices.is_empty() { String::new() } else { crate::localized_count!(s.devices.len(), "{} 台", "{}", "{}", s.devices.len()) };
    let mut rows: Vec<(Sub, String, Option<AnyElement>)> = vec![(Sub::SignIns, ways.join(tr("、", ", ")), None), (Sub::Devices, devices, None), (Sub::Export, export, None)];
    if own { rows.remove(0); }
    // the one quiet word on end-to-end encryption, with its lock (cloud-e2ee.md §15)
    if s.e2ee.on { let (lock, note) = super::e2ee::note(&s.e2ee); rows.insert(rows.len() - 1, (Sub::Encryption, note, lock)) }
    let g = geo();
    let n = rows.len();
    group("sync-links", None, rows.into_iter().enumerate().map(|(i, (sub, note, lead))| {
        crate::settings::card_edges(div(), i == 0, i + 1 == n).id(SharedString::from(format!("sync-go-{sub:?}"))).w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(12.)).cursor_pointer()
            .hover(|d| d.bg(color::accent())).active(|d| d.bg(color::accent()))
            .child(div().flex_1().min_w_0().truncate().text_size(px(g.text)).line_height(px(g.text * 1.375)).text_color(color::foreground()).child(sub.title()))
            .children(lead)
            .child(div().flex_none().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(note))
            .child(icon("chevron-right", 16., color::muted_foreground()))
            .relative().children(crate::devtools::anchor_probe(format!("sync-go-{sub:?}")))
            .on_click(send(on, Act::Go(Some(sub))))
            .into_any_element()
    }).collect())
}

fn text_sm(s: impl Into<SharedString>) -> Div { div().text_size(px(geo().text)).line_height(px(geo().text * 1.5)).child(crate::ui::ui_para(s.into())) }

/// A card that introduces: the cloud, a sentence or two, then its buttons.
fn hero(icon_el: AnyElement, title: &str, text: &str, actions: Vec<AnyElement>) -> Card {
    Card::new("sync-hero").w_full().items_center().px(px(32.)).py(px(36.)).gap(px(12.))
        .child(div().size(px(48.)).rounded_full().bg(color::muted()).flex().items_center().justify_center().child(icon_el))
        .child(div().pt(px(4.)).text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(color::foreground()).child(title.to_string()))
        .child(text_sm(text.to_string()).max_w(px(420.)).text_center().text_color(color::muted_foreground()))
        .child(div().pt(px(8.)).flex().flex_wrap().justify_center().gap(px(8.)).children(actions))
}

/// `error`: why the last sign-in didn’t go through, under the button.
pub fn signed_out(error: Option<&str>, on: &OnAct) -> Card {
    let card = hero(icon("cloud", 22., color::foreground()).into_any_element(),
        if phone_like() { tr("在你的所有设备上使用这些文件夹", "Use these folders on all your devices") } else { tr("在你的所有电脑上使用这些文件夹", "Use these folders on all your computers") },
        if phone_like() { tr("登录后，文件夹在你的电脑、手机和平板上保持一致，换一台设备登录就能接着写。", "Sign in and your folders stay the same on your computers, phones and tablets; sign in on another device and pick up where you left off.") }
        else { tr("登录后，给想要的文件夹打开同步。文件依然是你电脑上的文件，换一台电脑登录就能接着写。", "Sign in, then turn sync on for the folders you want. Your files stay files on your computer; sign in on another one and pick up where you left off.") },
        vec![Button::primary("sync-sign-in").label(tr("用 Google 登录", "Sign in with Google")).on_click(send(on, Act::SignIn)).into_any_element(),
            Button::outline("sync-sign-in-apple").mark("branding/apple-logo.svg").label(tr("通过 Apple 登录", "Sign in with Apple")).on_click(send(on, Act::SignInApple)).into_any_element(),
            Button::outline("sync-sign-in-email").icon("mail").label(tr("用邮箱登录", "Sign in with Email")).on_click(send(on, Act::SignInEmail)).relative().children(crate::devtools::anchor_probe("sync-sign-in-email")).into_any_element()]);
    // No account at all: a server in one's own Cloudflare account (cloud-self-host.md), free, phones and the web too.
    let card = card.when(crate::cloud::selfhost_entries(), |c| c.child(div().pt(px(4.)).flex().flex_col().items_center().gap(px(2.))
        .child(div().text_size(px(geo().text_xs)).line_height(px(geo().text_xs * 1.5)).text_color(color::muted_foreground()).child(tr("不想注册账号？", "Rather not make an account?")))
        .child(Button::link("sync-own-entry").sized(ButtonSize::Sm).label(tr("用你自己的 Cloudflare 账号免费同步", "Sync free through your own Cloudflare account")).on_click(send(on, Act::UseOwn)))));
    let Some(e) = error else { return card };
    let text = if e == fdl_core::remote::cloud::api::CLOSED_BETA {
        tr("Quiet 云同步正在封闭测试，这个账号还不在测试名单里。可以换一个账号登录。", "Quiet sync is in a closed beta, and this account isn't on the list yet. You can sign in with another account.").to_string()
    } else { unreachable_text(e, !web() && !cfg!(target_os = "ios")).unwrap_or_else(|| format!("{}{e}", tr("没能登录：", "Couldn’t sign in: "))) };
    card.child(div().w_full().max_w(px(420.)).child(Notice::new(text)))
}

/// `unreachable:google:…` / `unreachable:quiet:…` (`cloud::auth`): which server couldn't be reached
/// and what to try (`field`: 网络代理 is under 设置 › 网络与隐私), then what was said (`oauth2.googleapis.com: http://127.0.0.1:7890: …`).
pub fn unreachable_text(e: &str, field: bool) -> Option<String> {
    let rest = e.strip_prefix("unreachable:")?;
    let (who, said) = rest.split_once(':').unwrap_or((rest, ""));
    let text = match (who == "google", field) {
        (true, true) => tr("连不上 Google 的登录服务器。浏览器能打开 Google 而 Quiet 不行，多半是代理只对浏览器生效：请在 设置 › 网络与隐私 ›「网络代理」填代理软件的地址（如 127.0.0.1:7890），或打开代理软件的 TUN 模式，再登录一次。", "Couldn’t reach Google’s sign-in servers. If your browser can open Google but Quiet can’t, your proxy probably applies to the browser only: enter your proxy app’s address under Settings › Network & Privacy › Proxy (such as 127.0.0.1:7890), or turn on its TUN mode, then sign in again."),
        (true, false) => tr("连不上 Google 的登录服务器。如果用了代理，请打开代理软件的 TUN 模式，再登录一次。", "Couldn’t reach Google’s sign-in servers. If you use a proxy, turn on its TUN mode, then sign in again."),
        (false, true) => tr("连不上 Quiet 的服务器（api.quiet.md）。请检查网络；如果用了代理，请在 设置 › 网络与隐私 ›「网络代理」填代理软件的地址（如 127.0.0.1:7890），或打开代理软件的 TUN 模式，再试一次。", "Couldn’t reach Quiet’s server (api.quiet.md). Check your connection; if you use a proxy, enter your proxy app’s address under Settings › Network & Privacy › Proxy (such as 127.0.0.1:7890), or turn on its TUN mode, then try again."),
        (false, false) => tr("连不上 Quiet 的服务器（api.quiet.md）。请检查网络；如果用了代理，请打开代理软件的 TUN 模式，再试一次。", "Couldn’t reach Quiet’s server (api.quiet.md). Check your connection; if you use a proxy, turn on its TUN mode, then try again."),
    };
    Some(if said.trim().is_empty() { text.to_string() } else { format!("{text}\n{}", said.trim()) })
}

/// A server of one's own that couldn't be reached (`host`, what was said: `timeout: connect`): what to try, as
/// for api.quiet.md (`field`: 网络代理 is under 设置 › 网络与隐私), and for a workers.dev address, that a domain
/// of one's own reaches where workers.dev doesn't (mainland China; a self-hosted report, 2026-12-12).
pub fn own_unreachable_text(host: &str, said: &str, field: bool) -> String {
    let mut text = if field { crate::localized_format!("连不上你自己的服务器（{}）。请检查网络；如果用了代理，请在 设置 › 网络与隐私 ›「网络代理」填代理软件的地址（如 127.0.0.1:7890），或打开代理软件的 TUN 模式，再试一次。", "Couldn’t reach your own server ({}). Check your connection; if you use a proxy, enter your proxy app’s address under Settings › Network & Privacy › Proxy (such as 127.0.0.1:7890), or turn on its TUN mode, then try again.", host) }
        else { crate::localized_format!("连不上你自己的服务器（{}）。请检查网络；如果用了代理，请打开代理软件的 TUN 模式，再试一次。", "Couldn’t reach your own server ({}). Check your connection; if you use a proxy, turn on its TUN mode, then try again.", host) };
    if host.ends_with(".workers.dev") {
        text.push_str(tr("workers.dev 的地址在部分地区（比如中国大陆）连接不稳定，可以给服务器绑一个自己的域名：在 Cloudflare 上这个 Worker 的「域和路由」里添加自定义域，再把连接链接里的 workers.dev 地址换成这个域名，用它连接。", " workers.dev addresses are unreliable in some regions (such as mainland China); a domain of your own helps: add a custom domain under the Worker’s Domains & Routes on Cloudflare, then connect with the link, its workers.dev address replaced by that domain."));
    }
    if said.trim().is_empty() { text } else { format!("{text}\n{}", said.trim()) }
}

pub fn signing_in(on: &OnAct) -> Card {
    hero(Spinner::new(22.).id("sync-signing-in").color(color::foreground()).into_any_element(),
        tr("请在浏览器中完成登录", "Finish signing in in your browser"),
        tr("登录完成后回到这里，会自动继续。", "Come back here when you’re done; Quiet carries on by itself."),
        vec![Button::outline("sync-cancel").label(tr("取消", "Cancel")).on_click(send(on, Act::CancelSignIn)).into_any_element()])
}

/// Who is signed in, how the folders are (one line), and the account's space.
pub fn account(name: &str, email: &str, picture: Option<String>, s: &CloudStatus, on: &OnAct) -> Card {
    let g = geo();
    let expired = matches!(s.account, AccountState::Expired { .. });
    let who = if name.is_empty() { email } else { name };
    let line = |t: String, c| div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(c).truncate().child(t);
    let mut card = Card::new("sync-account").w_full()
        .child(div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(12.))
            .child(Avatar::new(who).picture(picture).sized(40.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .when(!name.is_empty(), |d| d.child(div().text_size(px(g.text)).line_height(px(g.text * 1.375)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).truncate().child(name.to_string())))
                .child(line(email.to_string(), color::muted_foreground()))
                .when(!expired, |d| d.child(line(summary(s), color::muted_foreground())))));
    if expired {
        card = card.child(Separator::new()).child(div().px(px(g.item_px)).py(px(g.item_py)).child(Notice::new(if phone_like() { tr("登录已过期。文件夹照常在这台设备上使用，重新登录后自动补传改动。", "Your sign-in has expired. Folders keep working on this device, and changes upload once you sign in again.") } else { tr("登录已过期。文件夹照常在这台电脑上使用，重新登录后自动补传改动。", "Your sign-in has expired. Folders keep working on this computer, and changes upload once you sign in again.") }).plain()
            .action(Button::primary("sync-sign-in-again").sized(ButtonSize::Sm).label(tr("重新登录", "Sign in again")).on_click(send(on, Act::SignInAgain)))));
    }
    if let Some(u) = &s.usage && !expired {
        // split by folder once 云端空间 has been counted; what to do about it is on that page, reached by 管理 (and
        // by the bar itself) while signed in; the home has no other row to it
        let signed_in = matches!(s.account, AccountState::SignedIn { .. });
        let manage = signed_in.then(|| Button::ghost("sync-account-manage").sized(ButtonSize::Sm).label(tr("管理", "Manage")).icon_end("chevron-right")
            .on_click(send(on, Act::Go(Some(Sub::Space)))).into_any_element());
        card = card.child(Separator::new()).child(div().id("sync-account-space").w_full().px(px(g.item_px)).py(px(g.item_py))
            .when(signed_in, |d| d.cursor_pointer().on_click(send(on, Act::Go(Some(Sub::Space)))))
            .relative().children(crate::devtools::anchor_probe("sync-account-manage".to_string()))
            .child(super::space::usage(u, s.space.as_ref().and_then(|v| v.space.as_ref()), false, manage)));
    }
    card
}

/// 登录方式: Google, Apple and email, each with the account's email there and 移除 (not the last one), or 添加;
/// while one is being added, 取消 in its place.
pub fn sign_ins(s: &CloudStatus, on: &OnAct) -> Div {
    let only = s.sign_ins.len() < 2;
    let rows = [("google", "Google"), ("apple", "Apple"), ("email", tr("邮箱", "Email"))].into_iter().map(|(p, name)| {
        let id = SharedString::from(format!("sync-sign-in-method-{p}"));
        let (desc, button) = match s.sign_ins.iter().find(|m| m.provider == p) {
            Some(m) => (if only { crate::localized_format!("{} · 唯一的登录方式，不能移除", "{} · your only way to sign in, so it stays", m.email) } else { m.email.clone() },
                Button::outline(id).sized(ButtonSize::Sm).label(tr("移除", "Remove")).disabled(only).on_click(send(on, Act::RemoveSignIn(p.into())))),
            None if s.adding.as_deref() == Some(p) => (tr("正在等待登录完成…", "Waiting for the sign-in to finish…").to_string(),
                Button::outline(id).sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(send(on, Act::CancelAdd))),
            None => (tr("添加后，用它也能登录这个账号。", "Add it to sign in to this account with it too.").to_string(),
                Button::outline(id).sized(ButtonSize::Sm).label(tr("添加", "Add")).disabled(s.adding.is_some()).on_click(send(on, Act::AddSignIn(p.into())))),
        };
        div().w_full().child(Item::new(name.to_string()).description(Some(desc)).child(button)).into_any_element()
    }).collect();
    group("sync-sign-ins", None, rows)
}

/// What a toast says once a way to sign in is added (`provider`).
pub fn added_text(provider: &str) -> String {
    let name = match provider { "apple" => "Apple", "email" => tr("邮箱", "Email"), _ => "Google" };
    crate::localized_format!("已添加 {}，以后用它也能登录这个账号。", "{} added. You can sign in to this account with it from now on.", name)
}

/// Why a way to sign in wasn't added: `in_use`, `has_one`, `signed_out`, `failed`, or the service's words.
pub fn link_error_text(code: &str) -> String {
    match code {
        "in_use" => tr("这个账号已经用来登录另一个有文件夹的 Quiet 账号，不能合到这里。可以先用它登录那个账号，删掉那里的文件夹或注销它，再回来添加。", "That account already signs in to another Quiet account that has folders, so it can’t join this one. Sign in with it, remove that account’s folders or delete it, then add it here.").to_string(),
        "has_one" => tr("这个账号已经有一个同类的登录方式，先移除它再添加。", "This account already has a sign-in of that kind. Remove it first, then add the new one.").to_string(),
        "signed_out" => tr("登录已失效，请重新登录后再添加。", "You’re signed out. Sign in again, then add it.").to_string(),
        "failed" => tr("没能添加登录方式，请再试一次。", "Couldn’t add the sign-in. Please try again.").to_string(),
        m => unreachable_text(m, !web() && !cfg!(target_os = "ios")).unwrap_or_else(|| format!("{}{m}", tr("没能添加登录方式：", "Couldn’t add the sign-in: "))),
    }
}

/// One of this computer's top-level folders: its name (hovered: where it is), under it where its sync stands as a
/// dot and a word (同步中 with its progress, 已同步, 已暂停, 离线, 有冲突, 出错 — what to do on top of the page —
/// or, not syncing, nothing; 云端有，未同步 for one the cloud has, `paired`), and a word to act on: 同步, or
/// 取消同步 (asked first). ⋯ on a synced one: 暂停 or 继续 a first upload, 检查未使用资源, 和云端那个分开.
/// `locked`: encrypted end to end (a lock beside the name).
pub fn folder_row(f: &FolderSync, signed_in: bool, on: &OnAct, place: Option<String>, drive: Option<&str>, paired: bool, locked: bool) -> Div {
    let g = geo();
    let synced = f.library.is_some();
    let id = SharedString::from(format!("sync-folder-{}", f.key));
    let dot = |c: Hsla| crate::design::StatusDot::new().color(c).into_any_element();
    let syncing = matches!(&f.state, SyncState::Syncing { phase, .. } if *phase != Phase::Checking);
    // 离线 or 已暂停 still says what waits to be settled (the records are on this computer), and leads to it
    let pending = |l: String| if synced && f.conflicts > 0 { format!("{l} · {}", crate::localized_count!(f.conflicts, "{} 处改动待确认", "{} edit to review", "{} edits to review", f.conflicts)) } else { l };
    let (lead, line): (Option<AnyElement>, Option<String>) = match &f.state {
        // On a phone, a folder only here (another server's, or left by an older build): its notice above offers 上传到云端.
        SyncState::Attention(Reason::LocalOnly) => (Some(dot(color::warning())), Some(tr("只在这台设备上", "Only on this device").into())),
        SyncState::Attention(_) => (Some(dot(color::destructive())), Some(tr("出错，需要处理", "Needs attention").into())),
        _ if syncing => (Some(Spinner::new(12.).id(SharedString::from(format!("{id}-spin"))).into_any_element()), Some(format!("{} · {}", tr("同步中", "Syncing"), state_line(f)))),
        SyncState::Paused { .. } => (Some(dot(color::muted_foreground())), Some(pending(state_line(f)))),
        SyncState::Offline => (Some(icon("cloud-slash", 12., color::muted_foreground()).into_any_element()), Some(pending(state_line(f)))),
        _ if synced && f.conflicts > 0 => (Some(dot(color::warning())), Some(format!("{} · {}", tr("有冲突", "Conflicts"), crate::localized_count!(f.conflicts, "{} 处改动待确认", "{} edit to review", "{} edits to review", f.conflicts)))),
        _ if synced => (Some(dot(color::success())), Some(tr("已同步", "Synced").into())),
        _ if paired => (None, Some(tr("云端有，未同步", "In the cloud, not syncing here").into())),
        _ => (None, None),
    };
    let progress = progress(&f.state);
    let paused = matches!(f.state, SyncState::Paused { .. });
    let mut items: Vec<(String, Act)> = vec![];
    // what both devices changed: the documents, to open or settle (one alone opens)
    if f.conflicts > 0 { items.push((tr("查看冲突", "Review Conflicts").into(), Act::Conflicts(f.key.clone()))) }
    let review = (f.conflicts > 0).then(|| Act::Conflicts(f.key.clone()));
    if synced {
        // The web client downloads in steps of its own and has no pause.
        if progress.is_some() && !web() { items.push((if paused { tr("继续同步", "Resume Sync") } else { tr("暂停同步", "Pause Sync") }.into(), Act::Pause(f.key.clone(), !paused))) }
        if place.is_some() { items.push((tr("检查未使用资源", "Check for Unused Assets").into(), Act::CheckUnused(f.key.clone()))) }
        // its history to a Git repository too (`mirror_settings`): this computer's folders, the desktop only
        if place.is_some() && MIRRORS { items.push((tr("镜像到 Git 仓库…", "Mirror to Git…").into(), Act::Mirror(f.key.clone()))) }
        // a cloud folder put together with this one when sync was turned on, and not the same after all
        if signed_in && place.is_some() && !crate::cloud::sync_first() { items.push((tr("和云端那个分开…", "Separate from the Cloud One…").into(), Act::Ask(super::space::Ask::Separate { key: f.key.clone(), name: f.name.clone() }))) }
    }
    // 同步 (signed out: to signing in) or 取消同步; iOS keeps every folder of the account synced, so neither
    let button = (!crate::cloud::sync_first()).then(|| if synced {
        Button::ghost(SharedString::from(format!("{id}-off"))).sized(ButtonSize::Sm).label(tr("取消同步", "Stop Syncing"))
            .on_click(send(on, Act::Ask(super::space::Ask::Unsync { key: f.key.clone(), name: f.name.clone() }))).into_any_element()
    } else {
        Button::outline(SharedString::from(format!("{id}-on"))).sized(ButtonSize::Sm).label(tr("同步", "Sync")).on_click(send(on, Act::Toggle(f.key.clone(), true))).into_any_element()
    });
    // where it is and, for a folder another service keeps in sync, what Quiet's sync adds or doubles
    let tip: Option<String> = match (&place, drive) {
        (Some(p), Some(d)) => Some(format!("{p}\n{}", drive_note(d, synced))),
        (Some(p), None) => Some(p.clone()),
        (None, Some(d)) => Some(drive_note(d, synced)),
        (None, None) => None,
    };
    let name = div().id(SharedString::from(format!("{id}-name"))).min_w_0().flex().items_center().gap(px(6.))
        .child(div().min_w_0().truncate().text_size(px(g.text)).line_height(px(g.text * 1.375)).text_color(color::foreground()).child(crate::ui::ui_text(f.name.clone())))
        .children(drive.map(|_| icon("info", 12., color::muted_foreground())))
        .children(locked.then(|| icon("lock", 12., color::muted_foreground())));
    let tip = match (tip, locked) { (Some(t), true) => Some(format!("{t}\n{}", tr("端到端加密", "End-to-end encrypted"))), (None, true) => Some(tr("端到端加密", "End-to-end encrypted").to_string()), (t, false) => t };
    let name = match &tip { Some(t) => name.tip(t, None).into_any_element(), None => name.into_any_element() };
    div().w_full().flex().flex_col()
        .child(div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().flex().min_w_0().child(name))
                .children(line.map(|line| div().id(SharedString::from(format!("{id}-line"))).flex().items_center().gap(px(6.)).text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground())
                    .children(lead.map(|l| div().h(px(g.text * 1.5)).flex().items_center().child(l)))
                    .child(div().min_w_0().truncate().child(crate::ui::ui_text(line)))
                    // 有冲突 · N 处改动待确认 leads to them
                    .when_some(review.filter(|_| synced && matches!(f.state, SyncState::Synced { .. } | SyncState::Offline | SyncState::Paused { .. })), |d, act| d.cursor_pointer().hover(|s| s.text_color(color::foreground()))
                        .child(icon("chevron-right", 12., color::muted_foreground())).on_click(send(on, act))
                        .children(crate::devtools::anchor_probe(format!("sync-conflicts-{}", f.name)))))))
            .when(!items.is_empty(), |d| d.child(super::space::more(format!("{id}-more"), items, false, on)))
            .children(button.map(|b| div().relative().flex_none().child(b).children(crate::devtools::anchor_probe(format!("sync-button-{}", f.name))))))
        .when_some(progress, |d, p| d.child(div().w_full().px(px(g.item_px)).pb(px(g.item_py))
            .child(Progress::new(p).id(SharedString::from(format!("{id}-progress"))).w_full())))
}

/// The web client (app.quiet.md): the folders are copies kept in this browser, not this computer's.
fn web() -> bool { crate::cloud::web_client() }

/// iOS: the folders are this phone's or tablet's, a 设备 rather than a 电脑.
pub(crate) fn phone_like() -> bool { crate::cloud::sync_first() }

/// The folders: this computer's (with 添加文件夹), then, folded into a row each, the cloud's others and the
/// ones removed from the cloud lately.
pub fn folders(s: &CloudStatus, view: View, on: &OnAct, local: Option<Local>) -> Div {
    let g = geo();
    let signed_in = matches!(s.account, AccountState::SignedIn { .. });
    let (mut places, add, drives, mut under) = local.map_or((Default::default(), None, Default::default(), Default::default()), |l| (l.rows, Some(l.add), l.drives, l.under));
    let mut rows: Vec<AnyElement> = if s.folders.is_empty() {
        vec![div().px(px(g.item_px)).py(px(g.item_py)).text_size(px(g.text)).text_color(color::muted_foreground()).child(if web() { tr("这个浏览器里还没有打开文件夹。", "No folders are open in this browser yet.") } else if phone_like() { tr("这台设备上还没有文件夹。", "There are no folders on this device yet.") } else { tr("这台电脑上还没有文件夹。", "There are no folders on this computer yet.") }).into_any_element()]
    } else { s.folders.iter().map(|f| folder_row(f, signed_in, on, places.remove(&f.key), drives.get(&f.key).map(String::as_str), s.paired.contains_key(&f.key), f.library.as_ref().is_some_and(|l| s.e2ee.encrypted.contains(l))).children(under.remove(&f.key)).into_any_element()).collect() };
    rows.extend(add);
    // a fold row closed at the end of the card is its last row
    let fold = |which: Fold, open: bool, label: String, last: bool| crate::settings::card_edges(div(), false, last && !open).id(SharedString::from(format!("sync-fold-{which:?}"))).w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(8.)).cursor_pointer()
        .hover(|d| d.bg(color::accent()))
        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 16., color::muted_foreground()))
        .child(div().flex_1().min_w_0().truncate().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(label))
        .relative().children(crate::devtools::anchor_probe(format!("sync-fold-{which:?}")))
        .on_click(send(on, Act::Fold(which)))
        .into_any_element();
    if signed_in && !s.elsewhere.is_empty() {
        let n = s.elsewhere.len();
        rows.push(fold(Fold::Elsewhere, view.elsewhere, crate::localized_count!(n, "云端还有 {} 个文件夹", "{} more folder in the cloud", "{} more folders in the cloud", n), s.deleted.is_empty()));
        if view.elsewhere { rows.extend(s.elsewhere.iter().map(|l| elsewhere_row(l, on).pl(px(24.)).into_any_element())) }
    }
    if signed_in && !s.deleted.is_empty() {
        rows.push(fold(Fold::Deleted, view.deleted, crate::localized_format!("最近删除（{}）", "Recently removed ({})", s.deleted.len()), true));
        if view.deleted { rows.extend(s.deleted.iter().map(|d| deleted_row(d, on).pl(px(24.)).into_any_element())) }
    }
    group("sync-folders", Some(tr("文件夹", "Folders")), rows)
}

/// A library in the cloud with no folder here: name, size, when it last changed, and 同步到这台电脑 (one
/// click: the folder appears in the sidebar, in 文稿, and syncs).
pub fn elsewhere_row(l: &Library, on: &OnAct) -> Div {
    let files = crate::localized_count!(l.files as usize, "{} 个文件", "{} file", "{} files", count(l.files));
    let desc = format!("{} · {files} · {}", size(l.bytes), crate::localized_format!("更新于 {}", "Changed {}", ago(l.updated)));
    // encrypted, and no keys here yet: no name to show or to download it under
    let locked = crate::cloud::locked(l);
    let desc = if locked { tr("端到端加密 · 这台设备加入后才能打开", "End-to-end encrypted · opens once this device has joined").to_string() } else { desc };
    div().w_full().child(Item::new(if locked { tr("加密的文件夹", "Encrypted folder").to_string() } else { l.name.clone() }).description(Some(desc))
        .child(Button::outline(SharedString::from(format!("sync-download-{}", l.id))).sized(ButtonSize::Sm).icon("cloud-download").disabled(locked).label(if web() { tr("在这个浏览器中打开", "Open in this browser") } else if phone_like() { tr("同步到这台设备", "Sync to this device") } else { tr("同步到这台电脑", "Sync to this computer") })
            .on_click(send(on, Act::SyncHere(l.id.clone(), l.name.clone()))))
        .child(super::space::more(format!("sync-elsewhere-more-{}", l.id), vec![(tr("从云端删除…", "Remove from Cloud…").into(), Act::Ask(super::space::Ask::Remove { lib: l.id.clone(), name: if locked { tr("加密的文件夹", "Encrypted folder").to_string() } else { l.name.clone() } }))], true, on)))
}

/// Where the account is signed in: each device with 退出 (this one's signs out here), then 退出所有设备.
pub fn devices(list: &[Session], on: &OnAct) -> Div { devices_of(list, on, false) }

/// [`devices`], for a server of one's own (`own`): 已连接的设备, each one 移除.
pub fn devices_of(list: &[Session], on: &OnAct, own: bool) -> Div {
    let mut rows: Vec<AnyElement> = list.iter().map(|d| {
        let kind = match d.kind.as_str() { "app" => tr("Quiet 应用", "Quiet app"), "cli" => tr("命令行", "Command line"), "web" => tr("网页", "Web"), k => k };
        let name = if d.device_name.is_empty() { kind.to_string() } else { d.device_name.clone() };
        let used = if d.current { if web() { tr("这个浏览器", "This browser") } else if phone_like() { tr("这台设备", "This device") } else { tr("这台电脑", "This computer") }.to_string() } else { crate::localized_format!("上次使用 {}", "Last used {}", ago(d.last_seen)) };
        let desc = [kind.to_string(), d.app_version.clone(), used].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        // This browser or computer's own: as 退出登录 (the copies here go on the web).
        let act = if d.current { Act::SignOut } else { Act::SignOutDevice(d.id.clone()) };
        div().w_full().child(Item::new(name).description(Some(desc))
            .child(Button::outline(SharedString::from(format!("sync-device-{}", d.id))).sized(ButtonSize::Sm).label(if own && !d.current { tr("移除", "Remove") } else if own { tr("断开", "Disconnect") } else { tr("退出", "Sign out") }).on_click(send(on, act))))
            .into_any_element()
    }).collect();
    rows.push(div().w_full().child(Item::new(tr("退出所有设备", "Sign out everywhere").to_string())
        .description(Some(if web() { tr("包括这个浏览器（这里的副本会被清除）。其他设备上的文件夹都会保留，重新登录后接着同步。", "This browser too (its copies are cleared). Folders stay on every other device and sync again once you sign in there.") } else if phone_like() { tr("包括这台设备。各设备上的文件夹都会保留，重新登录后接着同步。", "This device too. Folders stay on every device and sync again once you sign in there.") } else { tr("包括这台电脑。各设备上的文件夹都会保留，重新登录后接着同步。", "This computer too. Folders stay on every device and sync again once you sign in there.") }.to_string()))
        .child(Button::destructive("sync-sign-out-everywhere").sized(ButtonSize::Sm).label(tr("全部退出", "Sign out all")).on_click(send(on, Act::SignOutEverywhere)))).into_any_element());
    if own { rows.pop(); }
    group("sync-devices", None, rows)
}

/// A folder removed from the cloud, kept 30 days: name, size, when, how long is left, and 找回.
pub fn deleted_row(d: &DeletedLibrary, on: &OnAct) -> Div {
    let l = &d.library;
    // rounded up and capped: a folder removed just now has 30 days left, as the confirmation said, even with this clock a little behind the server
    let left = d.purge_at.saturating_sub(crate::time::now_ms()).div_ceil(86_400_000).clamp(1, 30);
    let desc = format!("{} · {} · {}", size(l.bytes), crate::localized_format!("删除于 {}", "Removed {}", ago(d.deleted)),
        crate::localized_count!(left as usize, "{} 天后彻底删除", "deleted for good in {} day", "deleted for good in {} days", left));
    div().w_full().child(Item::new(l.name.clone()).description(Some(desc))
        .child(Button::outline(SharedString::from(format!("sync-restore-{}", l.id))).sized(ButtonSize::Sm).label(tr("找回", "Restore"))
            .on_click(send(on, Act::Restore(l.id.clone()))))
        .child(super::space::more(format!("sync-deleted-more-{}", l.id), vec![(tr("永久删除…", "Delete Permanently…").into(), Act::Ask(super::space::Ask::Purge { lib: l.id.clone(), name: l.name.clone() }))], true, on)))
}

/// 导出数据: every folder in the cloud as one zip, made on the server; while it is made a spinner, then
/// 下载 for a day.
pub fn data(x: Option<&Export>, on: &OnAct) -> Div {
    let now = crate::time::now() * 1000;
    let start = |history: bool, label: &str| Button::outline(SharedString::from(format!("sync-export-{history}"))).sized(ButtonSize::Sm).label(label.to_string()).on_click(send(on, Act::StartExport(history))).into_any_element();
    let fresh = || vec![start(false, tr("导出", "Export")), start(true, tr("连同历史版本导出", "Export with history"))];
    let (desc, lead, controls): (String, Option<AnyElement>, Vec<AnyElement>) = match x {
        Some(x) if x.status == "running" => (tr("正在打包，完成后在这里下载。可以先做别的。", "Packing it up; download it here when it’s done. Feel free to carry on meanwhile.").into(),
            Some(Spinner::new(14.).id("sync-export-spin").into_any_element()), vec![]),
        Some(x) if x.status == "ready" && x.expires.is_some_and(|e| e > now) => (
            format!("{} · {} · {}", size(x.bytes), crate::localized_count!(x.files as usize, "{} 个文件", "{} file", "{} files", count(x.files)),
                crate::localized_format!("{}前可以下载", "download by {}", crate::ui::format_time(x.expires.unwrap_or(0) / 1000))),
            None,
            vec![Button::primary("sync-export-download").sized(ButtonSize::Sm).icon("cloud-download").label(tr("下载", "Download")).on_click(send(on, Act::DownloadExport(x.id.clone()))).into_any_element(),
                start(x.history, tr("重新导出", "Export again"))]),
        Some(x) if x.status == "failed" => (tr("上次导出没有完成，请再试一次。", "The last export didn’t finish; try again.").into(), None, fresh()),
        _ => (tr("把云端所有文件夹打包成一个 zip，里面是原样的文件。", "Pack every folder in the cloud into one zip of plain files.").into(), None, fresh()),
    };
    let g = geo();
    group("sync-data", None, vec![
        div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().flex_col().gap(px(10.))
            .child(div().flex().items_start().gap(px(6.)).text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground())
                .children(lead.map(|l| div().h(px(g.text * 1.5)).flex().items_center().child(l)))
                .child(div().flex_1().min_w_0().child(crate::ui::ui_para(desc))))
            .when(!controls.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(8.)).children(controls)))
            .into_any_element(),
    ])
}

/// 退出登录 at the foot of the home: what it leaves, then the button.
fn footer(on: &OnAct) -> Div {
    let g = geo();
    let text = if web() { tr("这个浏览器里的副本会被清除，云端的文件夹不受影响。", "The copies in this browser are cleared; your folders in the cloud stay as they are.") } else if phone_like() { tr("这台设备上的文件夹和文件都会保留，只是不再同步。", "Folders and files on this device stay as they are; they just stop syncing.") } else { tr("这台电脑上的文件夹和文件都会保留，只是不再同步。", "Folders and files on this computer stay as they are; they just stop syncing.") };
    group("sync-footer", None, vec![div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().items_center().gap(px(14.))
        .child(div().flex_1().min_w_0().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(crate::ui::ui_para(SharedString::from(text))))
        .child(Button::outline("sync-sign-out").sized(ButtonSize::Sm).label(tr("退出登录", "Sign out")).on_click(send(on, Act::SignOut))).into_any_element()])
}

/// 注销账号, under 登录方式.
fn delete_account(on: &OnAct) -> Div {
    group("sync-delete", None, vec![div().w_full().child(Item::new(tr("注销账号", "Delete account").to_string()).description(Some(if web() { tr("删除账号和云端的所有文件夹，无法找回；这个浏览器里的副本也会清除，其他电脑上的文件保留。", "Deletes the account and every folder in the cloud for good, and clears this browser’s copies; the files on your computers stay.") } else if phone_like() { tr("删除账号和云端的所有文件夹，无法找回；这台设备上的文件保留。", "Deletes the account and every folder in the cloud for good; the files on this device stay.") } else { tr("删除账号和云端的所有文件夹，无法找回；这台电脑上的文件保留。", "Deletes the account and every folder in the cloud for good; the files on this computer stay.") }.to_string()))
        .child(Button::destructive("sync-delete-account").sized(ButtonSize::Sm).label(tr("注销账号…", "Delete Account…")).on_click(send(on, Act::DeleteAccount)))).into_any_element()])
}

impl Workspace {
    pub(crate) fn sync_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.cloud_on(cx);
        super::space::set_open_menu(self.pref_menu.as_ref().map(|m| m.id().clone()));
        // Not on iOS either: a phone's folders are the account's, added and removed in the cloud (no path, no 添加…).
        let local = (!web() && !crate::cloud::sync_first()).then(|| self.local_folders(cx));
        // A made-up status (`QUIET_CLOUD_FAKE`) lends its states to this computer's folders, in
        // order, so a harness run shows each one's place and ⋯ too.
        if cx.global::<Cloud>().fake && let Some(l) = &local {
            let mut s = Cloud::status(cx).clone();
            let tops = self.store.top_folders();
            for (f, t) in s.folders.iter_mut().zip(&tops) { (f.key, f.name) = (t.0.clone(), t.1.clone()); }
            if l.rows.len() > s.folders.len() { s.folders.extend(tops[s.folders.len()..].iter().map(|t| FolderSync { key: t.0.clone(), name: t.1.clone(), library: None, state: SyncState::Off, conflicts: 0 })); }
            return page(&s, Cloud::view(cx), &on, local, None).into_any_element();
        }
        // Text boxes to connect (and, in the app, deploy) with.
        let own = Cloud::status(cx);
        let wants = super::own::choosing(own) || own.server.as_ref().is_some_and(|_| !matches!(own.account, AccountState::SignedIn { .. }));
        let inputs = wants.then(|| super::own::inputs(cx));
        page(Cloud::status(cx), Cloud::view(cx), &on, local, inputs).into_any_element()
    }

    /// 网络代理 typed: kept, and used from the next request on, once empty or an address.
    pub(crate) fn proxy_typed(&mut self, text: String, cx: &mut Context<Self>) {
        #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
        if text.is_empty() || fdl_core::remote::proxy::valid(&text) {
            fdl_core::remote::proxy::set_override(Some(text.clone()));
            self.set_pref(|p| p.sync_proxy = text, cx);
        }
        #[cfg(any(target_family = "wasm", target_os = "ios"))]
        let _ = text;
        cx.notify();
    }

    /// 设置 › 网络与隐私 › 网络代理: the proxy sync, signing in, update checks, 飞书 and downloads go through; empty follows the system's
    /// (its PAC script too). Saved as typed once it reads as an address; red until then.
    pub(crate) fn proxy_group(&self, cx: &mut Context<Self>) -> Div {
        let f = self.sync_proxy_field.read(cx);
        let text = f.text.trim().to_string();
        #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
        let ok = text.is_empty() || fdl_core::remote::proxy::valid(&text);
        #[cfg(any(target_family = "wasm", target_os = "ios"))]
        let ok = { let _ = text; true };
        let field = crate::design::Field::new("sync-proxy").sized(crate::design::FieldSize::Sm).invalid(!ok).w(px(200.))
            .child(div().flex_1().min_w_0().child(self.sync_proxy_field.clone()));
        // a field: under the words on a phone, as `settings::row` lays one out
        group("privacy-proxy", None, vec![crate::settings::row(tr("网络代理", "Proxy"), Some(tr("留空则跟随系统代理。连不上时填代理地址，如 127.0.0.1:7890。", "Empty follows the system proxy. Can’t connect? Enter your proxy’s address, like 127.0.0.1:7890.").into()), field).into_any_element()])
    }
}

/// Settings › Sync offers a synced folder's Git mirror (`mirror_settings`): the desktop only.
const MIRRORS: bool = cfg!(not(any(target_family = "wasm", target_os = "ios", target_os = "android")));

/// 待确认的改动 (cloud-sync.md §6.5): every record still to decide, by folder — the document, where it is,
/// which device changed it and when — with 打开 (the page with its bar, the first choice) and the bar's
/// picks, to settle it without opening. A file deleted or moved away since: their version back, or let go.
pub fn conflicts(s: &CloudStatus, on: &OnAct) -> Div {
    let g = geo();
    let mut out = div().w_full().flex().flex_col().gap(px(g.section_gap));
    out = out.child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground())
        .child(crate::ui::ui_para(tr("两台设备改了同一段时，Quiet 先留这台设备的，另一台的版本记在这里，等你决定。打开文档能在冲突的地方看到两边，再选。", "When two devices change the same part, Quiet keeps this device’s and keeps the other one’s here for you to decide. Open the document to see both side by side where they differ, then choose.").to_string())));
    let mut any = false;
    for f in &s.folders {
        let Some(list) = s.pending.get(&f.key).filter(|l| !l.is_empty()) else { continue };
        any = true;
        let rows: Vec<AnyElement> = list.iter().enumerate().map(|(i, p)| conflict_row(f, p, i, on).into_any_element()).collect();
        // the folder's name over its card, as a group's caption is set
        out = out.child(div().w_full().flex().flex_col().gap(px(g.label_gap))
            .child(div().px(px(4.)).text_size(px(crate::theme::ui_font())).line_height(px(crate::theme::ui_font() + 5.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::theme::Theme::sidebar_section()).child(crate::ui::ui_text(f.name.clone())))
            .child(group(SharedString::from(format!("sync-conflicts-{}", f.key)), None, rows)));
    }
    if !any { out = out.child(group("sync-conflicts-none", None, vec![div().w_full().child(Item::new(tr("没有待确认的改动", "Nothing to review").to_string())).into_any_element()])) }
    out
}

fn conflict_row(f: &FolderSync, p: &fdl_core::remote::cloud::conflict::Pending, i: usize, on: &OnAct) -> Div {
    use crate::cloud::Keep;
    let g = geo();
    let id = format!("sync-conflict-{}-{i}", f.key);
    let title = super::space::display_name(&p.path);
    let title = title.rsplit_once('.').filter(|(n, _)| !n.is_empty()).map_or(title.clone(), |(n, _)| n.to_string());
    // where it is in the folder (whose name heads the card)
    let dir = p.path.rsplit_once('/').map(|(d, _)| d.replace('/', " / "));
    let device = super::conflict::outside_name(&p.device);
    let who = if p.outside { crate::localized_format!("{} 改的", "Changed by {}", device) } else { crate::localized_format!("在 {} 上改的", "Changed on {}", device) };
    let places = (p.places > 1).then(|| crate::localized_count!(p.places, "{} 处", "{} place", "{} places", p.places));
    let desc = [dir, Some(who), places, Some(ago(p.time))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let b = |n: &str, label: String, act: Act, outline: bool| {
        let bid = SharedString::from(format!("{id}-{n}"));
        div().relative().child((if outline { Button::outline(bid) } else { Button::ghost(bid) }).sized(ButtonSize::Sm).label(label).on_click(send(on, act)))
            .children(crate::devtools::anchor_probe(format!("conflict-{n}-{title}"))).into_any_element()
    };
    let settle = |k: Keep| Act::Settle(p.record.clone(), k);
    let buttons: Vec<AnyElement> = if p.gone { vec![
        b("theirs", crate::localized_format!("用 {} 的恢复", "Restore {}’s", device), settle(Keep::Theirs), true),
        b("mine", tr("不用了", "Let it go").into(), settle(Keep::Mine), false),
    ] } else if p.reverse { vec![
        b("open", tr("打开", "Open").into(), Act::OpenConflict(f.key.clone(), p.path.clone()), true),
        b("mine", tr("知道了", "Got it").into(), settle(Keep::Mine), false),
        b("theirs", tr("恢复我的", "Restore mine").into(), settle(Keep::Theirs), false),
        b("both", tr("都保留", "Keep both").into(), settle(Keep::Both), false),
    ] } else { vec![
        b("open", tr("打开", "Open").into(), Act::OpenConflict(f.key.clone(), p.path.clone()), true),
        b("mine", if p.outside { tr("保留我的", "Keep mine") } else { tr("保留这台设备的", "Keep this device’s") }.into(), settle(Keep::Mine), false),
        b("theirs", crate::localized_format!("用 {} 的", "Use {}’s", device), settle(Keep::Theirs), false),
        b("both", tr("都保留", "Keep both").into(), settle(Keep::Both), false),
    ] };
    div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().flex_col().gap(px(8.))
        .child(div().flex().flex_col().gap(px(2.)).min_w_0()
            .child(div().min_w_0().truncate().text_size(px(g.text)).line_height(px(g.text * 1.375)).text_color(color::foreground()).child(crate::ui::ui_text(title)))
            .child(div().min_w_0().truncate().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground()).child(crate::ui::ui_text(desc)))
            .when(p.gone, |d| d.child(div().flex().items_center().gap(px(6.)).text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground())
                .child(crate::design::StatusDot::new().color(color::warning()))
                .child(crate::ui::ui_text(tr("这个文件已经删除或移走了", "This file was deleted or moved away").to_string())))))
        .child(div().flex().flex_wrap().items_center().gap(px(6.)).children(buttons))
}
