//! Cloud sync's interface (docs/design/cloud-sync.md §0.1, §7): Settings › Sync ([`page`]), the
//! sidebar's status icons and their explanations ([`sidebar`]), a top-level folder's three menu
//! entries, the conflict bar over a document's blocks ([`conflict`]) and cloud versions in the
//! version drawer (`history.rs`).
//!
//! The pieces are built from plain data ([`CloudStatus`] and friends) and report what the person
//! asked for as an [`Act`] through a handler, so the 组件库 panel draws every state from made-up
//! data and the app routes the acts to [`super::Cloud`] and the window ([`Workspace::cloud_act`]).
//! Words follow §0.3: nothing about commits, pushes, branches or device ids — folders, this
//! computer, the cloud.

pub mod conflict;
pub mod e2ee;
pub mod email;
pub mod mobile;
pub mod own;
pub mod page;
pub mod sidebar;
pub mod space;

use super::Cloud;
use crate::app::Workspace;
use crate::settings::tr;
use fdl_core::remote::cloud::status::*;
use gpui::*;
use std::path::PathBuf;
use std::rc::Rc;

/// What the person asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    SignIn,
    SignInApple,
    /// A code sent to the email (the app's dialog; app.quiet.md's page on the web).
    SignInEmail,
    /// Sign in again after the session ran out, the way the account signed in (Google when unknown).
    SignInAgain,
    /// Add a way to sign in to the account (`google`, `apple`, `email`): its page, sheet or dialog, then the service.
    AddSignIn(String),
    /// Stop waiting for the one being added.
    CancelAdd,
    /// Take a way to sign in away (never the last).
    RemoveSignIn(String),
    CancelSignIn,
    SignOut,
    /// Every device of the account, this one too.
    SignOutEverywhere,
    /// Another device (its session id).
    SignOutDevice(String),
    /// Settings › Sync, where the account's space is (from a folder's full-space message).
    ManageAccount,
    /// Ask, then do (云端空间: clearing history by time or by file, removing or deleting a folder for good).
    Ask(space::Ask),
    /// A ⋯ (or a picker) measured at `at`: its menu, hung off it; its last item in red when `danger`.
    Menu { id: SharedString, at: Bounds<Pixels>, items: Vec<(String, Act)>, danger: bool },
    /// 云端空间: a folder's list opened, or closed when it is open (library id).
    SpaceOpen(String),
    /// The open list shows this list, of this type, in this order.
    SpaceList(fdl_core::remote::cloud::api::SpaceList, Option<fdl_core::remote::cloud::api::SpaceType>, fdl_core::remote::cloud::api::SpaceSort),
    /// 查看全部, then a page more.
    SpaceMore,
    /// Ask, then move a folder's unused pictures and attachments out (library id; what this device found).
    CleanUnused(String),
    /// A deleted file back from its last version in the cloud (library id, path in the folder).
    RestoreFile(String, String),
    /// A document in a top-level folder opened (key, path in it).
    OpenFile(String, String),
    /// Ask, then empty a top-level folder's 回收站 (key, name); its unused assets are checked after.
    EmptyTrashOf(String, String),
    /// A top-level folder's 检查未使用资源 (key).
    CheckUnused(String),
    /// A synced folder's ⋯ › 镜像到 Git 仓库… (desktop): its form under the row.
    #[cfg_attr(any(target_family = "wasm", target_os = "ios", target_os = "android"), allow(dead_code))]
    Mirror(String),
    /// End-to-end encryption: 允许, the digits, a QR code, the reminder (设置 › 同步 › 端到端加密).
    E2ee(super::E2eeAct),
    /// 导出恢复码: the recovery code in a dialog, to copy.
    Recovery,
    /// 扫码加入 (phones): the camera, then the code joins (`crate::cloud::scan_pair`).
    ScanPair,
    /// 用恢复码找回…: its dialog, the code to type.
    RecoverWords,
    /// 恢复密码: its dialog, to turn it on or change it.
    SetPassword,
    /// Bring back a folder removed from the cloud (library id).
    Restore(String),
    /// Pack every folder in the cloud into a zip (true: with version history).
    StartExport(bool),
    /// Download a ready export (its id).
    DownloadExport(String),
    /// Ask, then delete the account and everything in the cloud.
    DeleteAccount,
    /// Sync on or off for a top-level folder (key).
    Toggle(String, bool),
    /// A library from the cloud into a new folder here (library id, its name): pick where.
    /// Pick where, then bring the cloud folder here (a folder that also has files of its own).
    Download(String, String),
    /// Bring the cloud folder here, in 文稿, in one click.
    SyncHere(String, String),
    /// Ask, then remove the folder's library from the cloud (key, name).
    RemoveFromCloud(String, String),
    /// A phone's folder that no longer syncs (key, name): off the list, its files stay in the Files app.
    RemoveHere(String, String),
    /// Pause (true) or resume a first upload or download.
    Pause(String, bool),
    SyncNow(String),
    /// First sync with files on both sides: put the two together.
    Merge(String),
    /// A file in a top-level folder (key, path in it) shown in the file manager.
    Reveal(String, String),
    /// Get the new version of Quiet.
    Update,
    /// Sync with Quiet's service (its account).
    UseOfficial,
    /// Sync with a server of one's own: the one connected before, or connecting to or deploying one.
    UseOwn,
    /// Connect with the link in the box.
    Connect,
    /// Connect with this link (one offered from outside, the person said yes).
    ConnectTo(String),
    /// 部署到 Cloudflare: its token page opened, the token then taken off the clipboard (own::watch).
    StartDeploy,
    /// Cloudflare's page that makes a token with the permissions deploying needs (opened again).
    OpenTokenPage,
    /// 已经有服务器？: the box for a connection link.
    ShowConnect,
    /// 使用自己的域名…: the box for the server's address.
    ShowDomain,
    /// Deploy with the token (and domain) in the boxes.
    Deploy,
    /// A one-time link and QR code for another device.
    PairDevice,
    /// Ask, then make a new server key.
    RotateKey,
    UpgradeServer,
    /// Close a link shown or a failure.
    DismissSetup,
    /// 用 Cloudflare 找回: a new key for the server at this address, made with its Cloudflare account.
    Recover(String),
    /// 重新连接 a server connected before: its session when still here, else where its key comes from.
    Reconnect(String),
    /// 存成文件…: the server's connection link, with how to use it, in a text file picked.
    SaveLink(String),
    /// To one of 设置 › 同步's pages, or back to its home (None).
    Go(Option<page::Sub>),
    /// Open or close one of the home's folded rows.
    Fold(page::Fold),
    /// A folder's 有冲突 (key): its one document opened at the bar, or 待确认的改动.
    Conflicts(String),
    /// A document with a conflict opened and scrolled to its first bar (key, path in the folder).
    OpenConflict(String, String),
    /// A pick made from 待确认的改动 without opening the document (the record).
    Settle(PathBuf, super::Keep),
}

/// Where a piece sends its acts.
pub type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// A click handler that sends `act`.
pub fn send<E>(on: &OnAct, act: Act) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let on = on.clone();
    move |_, window, cx| on(act.clone(), window, cx)
}

// ---- words

/// "just now", "5 minutes ago", "3 hours ago", then the day and time (milliseconds since 1970).
pub fn ago(ms: u64) -> String {
    let secs = ms / 1000;
    let ago = crate::time::now().saturating_sub(secs);
    match ago {
        0..60 => tr("刚刚", "just now").to_string(),
        60..3600 => crate::localized_count!(ago / 60, "{} 分钟前", "{} minute ago", "{} minutes ago", ago / 60),
        3600..86_400 => crate::localized_count!(ago / 3600, "{} 小时前", "{} hour ago", "{} hours ago", ago / 3600),
        _ => crate::ui::format_time(secs),
    }
}

/// A size as people read it: "312 MB", "1.9 GB" (decimal units below a GB are whole).
pub fn size(n: u64) -> String {
    const K: f64 = 1024.;
    let f = n as f64;
    if f < K * K { format!("{:.0} KB", (f / K).max(if n > 0 { 1. } else { 0. })) }
    else if f < K * K * K { format!("{:.0} MB", f / K / K) }
    else { let g = f / K / K / K; if (g - g.round()).abs() < 0.05 { format!("{:.0} GB", g) } else { format!("{:.1} GB", g) } }
}

fn count(n: u64) -> String { crate::loading::grouped(n as usize) }

/// What went wrong with a request to the cloud, in plain words for a toast; the raw message goes to the log.
/// (The web client says its own: it has no `Error`s, only the service's words.)
#[cfg(not(target_family = "wasm"))]
pub fn error_text(e: &fdl_core::remote::Error) -> String {
    use fdl_core::remote::Error as E;
    match e {
        E::Offline(_) => tr("连不上云端，检查网络后再试。", "Couldn’t reach the cloud. Check your connection and try again."),
        E::Auth(_) => tr("登录已失效，重新登录后再试。", "Your sign-in has expired. Sign in again and try once more."),
        e if fdl_core::remote::cloud::api::unsupported(e) => tr("云端服务器还不支持这项操作，等它更新后再试。", "The cloud server doesn’t support this yet. Try again once it’s updated."),
        E::NotFound(_) => tr("云端找不到要处理的内容，可能已经删除了。", "That isn’t in the cloud any more; it may have been removed."),
        E::RateLimited { .. } => tr("操作太频繁了，稍等一会儿再试。", "Too many requests. Wait a moment and try again."),
        E::Quota(_) => tr("云端空间不够了。", "Your cloud storage is full."),
        E::Upgrade => tr("请更新 Quiet 后继续同步。", "Update Quiet to keep syncing."),
        E::Local(_) => tr("这台设备上的文件读写失败。", "Files on this device couldn’t be read or written."),
        E::Locked(_) => tr("这个文件夹已端到端加密，先在这台设备上解锁。", "This folder is end-to-end encrypted. Unlock it on this device first."),
        E::Rejected | E::Other(_) => tr("云端出了点问题，稍后再试。", "Something went wrong in the cloud. Try again later."),
    }.to_string()
}

/// The line under a folder's name: where its sync stands.
pub fn state_line(f: &FolderSync) -> String {
    let base = match &f.state {
        SyncState::Off => tr("只在这台电脑上", "Only on this computer").to_string(),
        SyncState::Synced { at } => crate::localized_format!("已同步 · {}", "Synced · {}", ago(*at)),
        SyncState::Syncing { phase: Phase::Checking, .. } => tr("正在检查…", "Checking…").to_string(),
        SyncState::Syncing { phase: Phase::Encrypting, done, total, .. } => crate::localized_format!("正在加密… {}%", "Encrypting… {}%", (*done * 100 / (*total).max(1)).min(99)),
        // Changes seen, how many not yet counted: no "0 of 0".
        SyncState::Syncing { phase: Phase::Uploading | Phase::FirstUpload, total: 0, bytes: None, .. } => tr("正在上传…", "Uploading…").to_string(),
        SyncState::Syncing { phase, done, total, bytes } => {
            let up = matches!(phase, Phase::Uploading | Phase::FirstUpload);
            // A first upload or download counts files, and says how far by bytes (the bar's);
            // a download of one large file counts bytes.
            let first = matches!(phase, Phase::FirstUpload | Phase::FirstDownload);
            let (a, b) = match bytes { Some((a, b)) if !up && !first => (size(*a), size(*b)), _ => (count(*done), count(*total)) };
            let line = if up { crate::localized_format!("正在上传 {} / {}", "Uploading {} of {}", a, b) } else { crate::localized_format!("正在下载 {} / {}", "Downloading {} of {}", a, b) };
            match bytes { Some((a, b)) if first && *b > 0 => format!("{line} · {}%", (*a as u128 * 100 / *b as u128).min(99)), _ => line }
        }
        // no network, or the service's own trouble (a 5xx): either way it passes and sync goes on
        SyncState::Offline => tr("暂时连不上云端 · 改动稍后自动补传", "Can’t reach the cloud right now · changes upload automatically").to_string(),
        SyncState::Paused { done, total } => crate::localized_format!("已暂停 · {} / {}", "Paused · {} of {}", count(*done), count(*total)),
        SyncState::Attention(_) => tr("需要处理", "Needs attention").to_string(),
    };
    if f.conflicts > 0 && matches!(f.state, SyncState::Synced { .. }) {
        format!("{base} · {}", crate::localized_count!(f.conflicts, "{} 处改动待确认", "{} edit to review", "{} edits to review", f.conflicts))
    } else { base }
}

/// The share of a first upload or download done, while one runs (None otherwise).
pub fn progress(state: &SyncState) -> Option<f32> {
    match state {
        SyncState::Syncing { phase: Phase::Encrypting, done, total, .. } => Some(*done as f32 / (*total).max(1) as f32),
        SyncState::Syncing { phase: Phase::FirstUpload | Phase::FirstDownload, done, total, bytes } => Some(match bytes { Some((a, b)) => *a as f32 / (*b).max(1) as f32, None => *done as f32 / (*total).max(1) as f32 }),
        SyncState::Paused { done, total } => Some(*done as f32 / (*total).max(1) as f32),
        _ => None,
    }
}

/// A button under a sentence: its words, what it does, whether it is the one to press.
pub struct Fix { pub label: String, pub act: Act, pub primary: bool }

fn fix(label: &str, act: Act, primary: bool) -> Fix { Fix { label: label.to_string(), act, primary } }

/// The file named in a path, for a sentence.
fn file_name(p: &str) -> &str { p.rsplit(['/', '\\']).next().unwrap_or(p) }

/// Why a folder needs the person, in one plain sentence, and what to do about it (`quota`: the
/// account's space, for the full-space sentence).
pub fn reason(f: &FolderSync, r: &Reason, quota: Option<u64>) -> (String, Vec<Fix>) {
    let key = f.key.clone();
    let again = || fix(tr("再试一次", "Try again"), Act::SyncNow(key.clone()), false);
    match r {
        Reason::QuotaFull => (
            crate::localized_format!("云空间已满（{}），新改动只保存在这台电脑上。", "Cloud storage is full ({}). New changes are kept on this computer only.", size(quota.unwrap_or(2 << 30))),
            vec![fix(tr("管理空间…", "Manage storage…"), Act::ManageAccount, true)],
        ),
        Reason::TooLarge { files } => (
            match files.as_slice() {
                [(p, _)] => crate::localized_format!("「{}」超过 1 GB，没有上传；其他文件照常同步。", "“{}” is larger than 1 GB and isn’t uploaded; everything else syncs.", file_name(p)),
                _ => crate::localized_count!(files.len(), "{} 个文件超过 1 GB，没有上传；其他文件照常同步。", "{} file is larger than 1 GB and isn’t uploaded; everything else syncs.", "{} files are larger than 1 GB and aren’t uploaded; everything else syncs.", files.len()),
            },
            files.first().filter(|_| crate::local_folders::can_reveal()).map(|(p, _)| fix(crate::local_folders::show_in_files(), Act::Reveal(key.clone(), p.clone()), false)).into_iter().collect(),
        ),
        Reason::BadNames { files } => (
            match files.as_slice() {
                [p] => crate::localized_format!("「{}」的名字在这台电脑上不能用，没有下载。在另一台电脑上给它改个名字就好。", "“{}” has a name this computer can’t use, so it wasn’t downloaded. Rename it on the other computer.", file_name(p)),
                _ => crate::localized_count!(files.len(), "{} 个文件的名字在这台电脑上不能用，没有下载。在另一台电脑上给它们改个名字就好。", "{} file has a name this computer can’t use, so it wasn’t downloaded. Rename it on the other computer.", "{} files have names this computer can’t use, so they weren’t downloaded. Rename them on the other computer.", files.len()),
            },
            vec![again()],
        ),
        Reason::Locked => (
            tr("这个文件夹已端到端加密。和另一台设备配对，或输入恢复码，就能在这台设备上同步。", "This folder is end-to-end encrypted. Pair this device with another one, or enter your recovery code, to sync it here.").to_string(),
            vec![fix(tr("输入恢复码…", "Enter Recovery Code…"), Act::RecoverWords, true), again()],
        ),
        Reason::SignIn => (
            tr("登录已过期。改动先保存在这台电脑上，重新登录后自动补传。", "Your sign-in has expired. Changes stay on this computer and upload once you sign in again.").to_string(),
            vec![fix(tr("重新登录", "Sign in again"), Act::SignIn, true)],
        ),
        Reason::Upgrade => (tr("请更新 Quiet 以继续同步。", "Update Quiet to keep syncing.").to_string(), vec![fix(tr("更新", "Update"), Act::Update, true)]),
        Reason::FirstChoice => (
            tr("这个文件夹和云端的同名文件夹里都有文件。可以把两边合到一起，也可以把云端的下载到一个新文件夹。", "This folder and the one in the cloud with the same name both have files. Put them together, or download the cloud one into a new folder.").to_string(),
            vec![fix(tr("合到一起", "Put them together"), Act::Merge(key.clone()), true),
                fix(tr("下载到新文件夹…", "Download into a new folder…"), Act::Download(f.library.clone().unwrap_or_default(), f.name.clone()), false)],
        ),
        // A phone: the device's copy is all there is of it here; upload it again, restore it, or take it off.
        Reason::LibraryGone if super::sync_first() => (
            tr("这个文件夹已在别的设备上从云端删除，不再同步。这台设备上的副本还在，30 天内也可以从云端找回。", "This folder was removed from the cloud on another device and no longer syncs. The copy on this device is still here, and it can be restored from the cloud for 30 days.").to_string(),
            vec![fix(tr("重新上传", "Upload again"), Act::Toggle(key.clone(), true), true), fix(tr("找回", "Restore"), Act::Restore(f.library.clone().unwrap_or_default()), false), fix(tr("移除", "Remove"), Act::RemoveHere(key.clone(), f.name.clone()), false)],
        ),
        Reason::LocalOnly => (
            tr("这个文件夹只在这台设备上，没有同步。上传到云端后，它会出现在你的所有设备上。", "This folder is only on this device and doesn’t sync. Upload it to the cloud and it’s on all your devices.").to_string(),
            vec![fix(tr("上传到云端", "Upload to Cloud"), Act::Toggle(key.clone(), true), true), fix(tr("移除", "Remove"), Act::RemoveHere(key.clone(), f.name.clone()), false)],
        ),
        Reason::LibraryGone => (
            tr("这个文件夹已从云端删除，30 天内可以找回。这台电脑上的文件都还在。", "This folder was removed from the cloud and can be restored for 30 days. The files on this computer are untouched.").to_string(),
            vec![fix(tr("找回", "Restore"), Act::Restore(f.library.clone().unwrap_or_default()), true), fix(tr("重新上传", "Upload again"), Act::Toggle(key.clone(), true), false)],
        ),
        Reason::OtherSync => (
            tr("这个文件夹也在用 GitHub 同步。一个文件夹只能用一种同步方式。", "This folder also syncs with GitHub. A folder can use only one kind of sync.").to_string(),
            vec![fix(tr("停止云同步", "Stop cloud sync"), Act::Toggle(key.clone(), false), false)],
        ),
        Reason::Local { message } => (crate::localized_format!("这台电脑读写不了这个文件夹：{}", "This folder can’t be read or written on this computer: {}", message), vec![again()]),
        // the server's own words aren't for people (they go to the log); it tries again by itself
        Reason::Other { message } => { log::warn!("sync: {message}"); (tr("同步遇到问题，正在自动重试。", "Sync ran into a problem and keeps retrying on its own.").to_string(), vec![again()]) }
    }
}

/// A folder's sentence and fixes when it needs the person.
pub fn attention(f: &FolderSync, quota: Option<u64>) -> Option<(String, Vec<Fix>)> {
    match &f.state { SyncState::Attention(r) => Some(reason(f, r, quota)), _ => None }
}

/// The buttons for `fixes`, sending through `on`.
pub fn fix_buttons(id: &str, fixes: Vec<Fix>, on: &OnAct) -> Vec<AnyElement> {
    use crate::design::{Button, ButtonSize};
    fixes.into_iter().enumerate().map(|(i, f)| {
        let b = if f.primary { Button::primary(SharedString::from(format!("{id}-fix-{i}"))) } else { Button::outline(SharedString::from(format!("{id}-fix-{i}"))) };
        b.sized(ButtonSize::Sm).label(f.label).on_click(send(on, f.act)).into_any_element()
    }).collect()
}

// ---- the app's end

impl Workspace {
    /// 管理空间 opened: each synced folder here is checked for unused pictures and attachments off the
    /// UI thread (as 检查未使用资源), so 快速释放 can say how much they take. Not on the web.
    pub(crate) fn find_unused_for_space(&mut self, cx: &mut Context<Self>) {
        if crate::cloud::web_client() { return }
        let dirs = self.store.top_keys_dirs();
        let linked: Vec<(String, String, PathBuf)> = Cloud::status(cx).folders.iter()
            .filter_map(|f| { let lib = f.library.clone().filter(|l| !l.is_empty())?; let dir = dirs.iter().find(|(k, _)| *k == f.key)?.1.clone(); Some((lib, f.key.clone(), dir)) }).collect();
        for (lib, key, dir) in linked {
            let (live, outside) = self.sweep_inputs(cx);
            cx.spawn(async move |_, cx| {
                let found = cx.background_executor().spawn(async move { crate::store::Store::unused_assets_at(dir, live, outside) }).await;
                // a sweep that couldn't read everything offers nothing
                let files = found.unwrap_or_default();
                cx.update(|cx| Cloud::note_unused(&lib, &key, files, cx));
            }).detach();
        }
    }

    /// The handler the app's pieces send to.
    pub(crate) fn cloud_on(&self, cx: &mut Context<Self>) -> OnAct {
        let me = cx.entity().downgrade();
        Rc::new(move |act, window, cx| { let _ = me.update(cx, |w, cx| w.cloud_act(act, window, cx)); })
    }

    pub(crate) fn cloud_act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud_pop = None;
        self.row_menu = None;
        match act {
            Act::SignIn => Cloud::sign_in(cx),
            Act::SignInApple => Cloud::sign_in_apple(cx),
            Act::SignInEmail => if crate::cloud::web_client() { Cloud::sign_in_with(crate::cloud::Provider::Email, cx) } else { self.open_email_login(false, window, cx) },
            Act::SignInAgain => match Cloud::status(cx).sign_ins.first().map(|m| m.provider.clone()).as_deref() {
                Some("apple") => Cloud::sign_in_apple(cx),
                Some("email") => return self.cloud_act(Act::SignInEmail, window, cx),
                _ => Cloud::sign_in(cx),
            },
            Act::AddSignIn(p) if p == "email" && !crate::cloud::web_client() => self.open_email_login(true, window, cx),
            Act::AddSignIn(p) => if let Some(p) = crate::cloud::Provider::parse(&p) { Cloud::add_sign_in(p, cx) },
            Act::CancelAdd => Cloud::cancel_add(cx),
            Act::RemoveSignIn(p) => Cloud::remove_sign_in(&p, cx),
            Act::CancelSignIn => Cloud::cancel_sign_in(cx),
            Act::SignOut => Cloud::sign_out(cx),
            Act::SignOutEverywhere => Cloud::sign_out_everywhere(cx),
            Act::SignOutDevice(id) => Cloud::revoke_session(&id, cx),
            Act::ManageAccount => {
                self.open_settings(crate::settings::Page::Sync, cx);
                Cloud::set_view(cx, |v| v.sub = Some(page::Sub::Space));
                Cloud::load_space(cx);
                self.find_unused_for_space(cx)
            }
            Act::Ask(a) => self.confirm = Some(crate::app::Confirm::Space(a)),
            Act::E2ee(a) => Cloud::e2ee(a, cx),
            Act::ScanPair => crate::cloud::scan_pair(cx),
            Act::RecoverWords => self.open_e2ee_form(e2ee::FormKind::Words, window, cx),
            Act::SetPassword => self.open_e2ee_form(e2ee::FormKind::SetPassword, window, cx),
            Act::Recovery => self.confirm = Some(crate::app::Confirm::Space(space::Ask::NewRecovery)),
            Act::Menu { id, at, items, danger } => {
                if self.pref_menu.as_ref().is_some_and(|m| m.id() == &id) { self.pref_menu = None } else {
                    self.pref_anchors.borrow_mut().insert(id.clone(), at);
                    // what was picked runs as a click would, with the window (a menu's pick has none)
                    let handle = window.window_handle().downcast::<Workspace>();
                    let n = items.len();
                    let (labels, acts): (Vec<SharedString>, Vec<Act>) = items.into_iter().map(|(l, a)| (SharedString::from(l), a)).unzip();
                    self.pref_menu = Some(crate::settings::PrefMenu::actions(id, labels, danger.then(|| n.saturating_sub(1)), Rc::new(move |_, i, cx| {
                        if let (Some(h), Some(a)) = (handle, acts.get(i).cloned()) { cx.defer(move |cx| { let _ = h.update(cx, |w, window, cx| w.cloud_act(a, window, cx)); }); }
                    })));
                }
            }
            Act::SpaceOpen(lib) => {
                let open = Cloud::status(cx).space.as_ref().and_then(|v| v.open.as_ref()).is_some_and(|o| o.library == lib);
                if open { Cloud::close_space_list(cx) } else { Cloud::space_list(&lib, Default::default(), None, Default::default(), false, cx) }
            }
            Act::SpaceList(list, kind, sort) => if let Some(o) = Cloud::status(cx).space.as_ref().and_then(|v| v.open.clone()) { Cloud::space_list(&o.library, list, kind, sort, false, cx) },
            Act::SpaceMore => if let Some(o) = Cloud::status(cx).space.as_ref().and_then(|v| v.open.clone()) { Cloud::space_list(&o.library, o.list, o.kind, o.sort, true, cx) },
            Act::CleanUnused(lib) => {
                let found = Cloud::status(cx).space.as_ref().and_then(|v| v.unused.get(&lib).cloned());
                if let Some((key, files)) = found && let Some((_, dir)) = self.store.top_keys_dirs().into_iter().find(|(k, _)| *k == key) {
                    // asked again as it is done (the sweep runs once more before anything moves)
                    Cloud::note_unused(&lib, &key, vec![], cx);
                    self.confirm = Some(crate::app::Confirm::RemoveUnused(dir, files));
                }
            }
            Act::RestoreFile(lib, path) => {
                let task = Cloud::restore_file(&lib, &path, cx);
                let name = space::display_name(&path);
                cx.spawn(async move |this, cx| {
                    let r = task.await;
                    let _ = this.update(cx, |w, cx| match r {
                        Ok(()) => { w.show_toast_kind(crate::ui::ToastKind::Success, &crate::localized_format!("已恢复「{}」", "Restored “{}”", name), cx) }
                        Err(e) => w.show_toast_kind(crate::ui::ToastKind::Error, &format!("{}{e}", tr("没能恢复：", "Couldn’t restore it: ")), cx),
                    });
                }).detach();
            }
            Act::OpenFile(key, path) => {
                if let Some((_, dir)) = self.store.top_keys_dirs().into_iter().find(|(k, _)| *k == key) {
                    let p = dir.join(&path);
                    // a file under a top-level folder that is inside another one (Quiet Notes and Quiet Notes/Han Meimei) has
                    // a row in each: the one of `key`'s, where its records and bars are
                    let ids: Vec<String> = self.entries.iter().map(|e| e.id.clone()).filter(|id| self.store.file_path(id).is_some_and(|f| f == p)).collect();
                    let id = ids.iter().find(|id| self.store.top_of(id).as_deref() == Some(key.as_str())).or(ids.first()).cloned();
                    match id { Some(id) => self.open(&id, window, cx), None => self.show_toast_kind(crate::ui::ToastKind::Info, tr("这个文件不在文档列表里", "That file isn’t in your documents"), cx) }
                }
            }
            Act::EmptyTrashOf(key, name) => {
                let n = self.trash.iter().filter(|t| self.store.trash_top(&t.id).as_deref() == Some(key.as_str())).count();
                self.confirm = Some(crate::app::Confirm::EmptyTrashOf(key, name, n))
            }
            Act::Mirror(key) => self.open_mirror(&key, cx),
            Act::CheckUnused(key) => if let Some((_, dir)) = self.store.top_keys_dirs().into_iter().find(|(k, _)| *k == key) { self.check_unused(dir, cx) },
            // signed out, the menu's 同步到云端 leads to signing in first
            Act::Toggle(key, on) => {
                let s = Cloud::status(cx);
                if on && !matches!(s.account, AccountState::SignedIn { .. }) { self.open_settings(crate::settings::Page::Sync, cx) }
                // one the cloud has already (local::pair): joined and put together, nothing asked
                else if let Some(lib) = s.paired.get(&key).filter(|_| on).cloned() { Cloud::join(&key, &format!("+{lib}"), cx) }
                else { Cloud::set_folder(&key, on, cx) }
            }
            Act::SyncHere(lib, name) => {
                // the web client opens it in this browser: nowhere to put it
                let into = if crate::cloud::web_client() { PathBuf::new() } else { crate::devtools::take_pick().and_then(|p| p.into_iter().next()).unwrap_or_else(|| super::default_place(&name, cx)) };
                Cloud::download(&lib, into, cx);
            }
            Act::Download(lib, name) => {
                let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
                let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
                let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&docs, Some(&name)));
                cx.spawn_in(window, async move |this, cx| {
                    let into = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
                    let Some(into) = into else { return };
                    let _ = this.update(cx, |_, cx| Cloud::download(&lib, into, cx));
                }).detach();
            }
            Act::Restore(lib) => Cloud::restore(&lib, cx),
            Act::StartExport(history) => Cloud::start_export(history, cx),
            Act::DownloadExport(id) => Cloud::download_export(&id, cx),
            Act::DeleteAccount => if let AccountState::SignedIn { email, .. } = &Cloud::status(cx).account { self.confirm = Some(crate::app::Confirm::DeleteAccount(email.clone())) },
            Act::RemoveFromCloud(key, name) => self.confirm = Some(crate::app::Confirm::RemoveFromCloud(key, name)),
            Act::RemoveHere(key, name) => self.confirm = Some(crate::app::Confirm::RemoveFolder(key, name)),
            Act::Pause(key, paused) => Cloud::pause(&key, paused, cx),
            Act::UseOfficial => Cloud::use_official(cx),
            Act::UseOwn => {
                Cloud::use_own(cx);
                // A connection link copied before choosing this is offered straight away (not on a phone: iOS asks
                // 允许粘贴 for any read the person didn't start with 粘贴; the link goes in the field there).
                if !cfg!(mobile) && crate::cloud::selfhost_entries() && Cloud::status(cx).server.is_none() && let Some(t) = cx.read_from_clipboard().and_then(|c| c.text())
                    && fdl_core::remote::cloud::local::Connection::parse(t.trim()).is_some() { Cloud::offer(t.trim(), cx) }
            }
            Act::ShowConnect => { own::open(own::Input::Connect, cx); cx.notify() }
            Act::ShowDomain => { own::open(own::Input::Domain, cx); cx.notify() }
            #[cfg(not(target_family = "wasm"))]
            Act::StartDeploy => {
                let url = fdl_core::remote::cloud::deploy::token_page();
                if crate::devtools::scripted() { eprintln!("devtools: open {url}") } else { cx.open_url(&url) }
                Cloud::await_token(cx);
                own::watch(cx);
            }
            #[cfg(target_family = "wasm")]
            Act::StartDeploy => {}
            Act::Connect => { let t = own::text(own::Input::Connect, cx); if !t.trim().is_empty() { Cloud::connect(&t, cx) } }
            Act::ConnectTo(link) => Cloud::connect(&link, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::OpenTokenPage => { let url = fdl_core::remote::cloud::deploy::token_page(); if crate::devtools::scripted() { eprintln!("devtools: open {url}") } else { cx.open_url(&url) } }
            #[cfg(target_family = "wasm")]
            Act::OpenTokenPage => {}
            Act::Deploy => {
                let (t, d) = (own::text(own::Input::Token, cx), own::text(own::Input::Domain, cx));
                if !t.trim().is_empty() {
                    match Cloud::status(cx).setup.clone() { Some(Setup::Token { recover: Some(base), .. }) => Cloud::recover(Some(&t), &base, cx), _ => Cloud::deploy(&t, Some(d.trim().to_string()).filter(|d| !d.is_empty()), cx) }
                    own::clear(own::Input::Token, cx)
                }
            }
            Act::Recover(base) => Cloud::recover(None, &base, cx),
            Act::Reconnect(base) => Cloud::reconnect(&base, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::SaveLink(link) => {
                let base = fdl_core::remote::cloud::local::Connection::parse(&link).map(|c| c.base).unwrap_or_default();
                let text = own::link_file(&link, &base);
                let name = crate::localized_format!("Quiet 服务器连接链接（{}）.txt", "Quiet server link ({}).txt", own::host(&base));
                let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
                let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
                let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&docs, Some(&name)));
                cx.spawn_in(window, async move |this, cx| {
                    let into = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
                    let Some(into) = into else { return };
                    let t = match std::fs::write(&into, text.as_bytes()) {
                        Ok(()) => crate::design::Toast::new(crate::design::ToastTone::Success, crate::localized_format!("已存到 {}", "Saved to {}", into.display())),
                        Err(e) => crate::design::Toast::new(crate::design::ToastTone::Error, e.to_string()),
                    };
                    let _ = this.update(cx, |w, cx| w.show_toast_with(t, cx));
                }).detach();
            }
            #[cfg(target_family = "wasm")]
            Act::SaveLink(_) => {}
            Act::PairDevice => Cloud::pair_device(cx),
            Act::RotateKey => self.confirm = Some(crate::app::Confirm::RotateKey),
            Act::UpgradeServer => Cloud::upgrade_server(cx),
            Act::DismissSetup => Cloud::dismiss_setup(cx),
            Act::SyncNow(key) => Cloud::sync_now(Some(&key), cx),
            Act::Merge(key) => Cloud::merge_first(&key, cx),
            Act::Go(sub) => {
                self.pref_menu = None;
                Cloud::set_view(cx, |v| v.sub = sub);
                // 云端空间 counts the space as it opens, and what this device has unused
                if sub == Some(page::Sub::Space) { Cloud::load_space(cx); self.find_unused_for_space(cx) }
                self.settings_scroll.set_offset(Default::default());
            }
            Act::Conflicts(key) => {
                let s = Cloud::status(cx);
                match s.pending.get(&key).map(Vec::as_slice) {
                    Some([one]) if !one.gone => return self.cloud_act(Act::OpenConflict(key, one.path.clone()), window, cx),
                    _ => {
                        self.open_settings(crate::settings::Page::Sync, cx);
                        Cloud::set_view(cx, |v| v.sub = Some(page::Sub::Conflicts));
                        self.settings_scroll.set_offset(Default::default());
                    }
                }
            }
            Act::OpenConflict(key, path) => {
                self.cloud_act(Act::OpenFile(key, path), window, cx);
                self.conflicts_for = None;
                self.sync_conflicts(cx);
                if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.reveal_first_cloud_bar(cx)) }
            }
            Act::Settle(record, keep) => {
                Cloud::resolve(&record, keep, cx);
                if let Some(id) = self.current.clone() { self.refresh_conflict_bars(&id, cx) }
                self.show_toast_kind(crate::ui::ToastKind::Success, tr("已处理", "Done"), cx);
            }
            Act::Fold(which) => Cloud::set_view(cx, |v| match which { page::Fold::Elsewhere => v.elsewhere = !v.elsewhere, page::Fold::Deleted => v.deleted = !v.deleted }),
            Act::Reveal(key, path) => {
                if let Some((_, dir)) = self.store.top_keys_dirs().into_iter().find(|(k, _)| *k == key) {
                    // a library key's / are the platform's separators (Windows' shell takes no /)
                    let p = path.split('/').fold(dir.clone(), |p, c| p.join(c));
                    if crate::devtools::scripted() { eprintln!("devtools: reveal {}", p.display()) } else { cx.reveal_path(if p.exists() { &p } else { &dir }); }
                }
            }
            Act::Update => {
                use crate::update::State;
                match crate::update::state(cx) {
                    State::Ready(..) => crate::update::install(cx),
                    State::Available(_) => crate::update::download(cx),
                    State::Downloading(_) | State::Installing(_) | State::Checking => {}
                    _ => crate::update::check(true, cx),
                }
                self.open_settings(crate::settings::Page::About, cx);
            }
        }
        cx.notify();
    }
}
