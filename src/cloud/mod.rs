//! Cloud sync on the desktop (docs/design/cloud-sync.md §6.3, §7, §8): one
//! [`Cloud`] global that the interface reads and asks things of. The runtime
//! behind it (a sync loop per folder, file watching, the live feed) is
//! [`runtime`], its glue to the app `desktop`, the browser sign-in [`auth`];
//! what it shares with `quiet sync` (the session in the keychain, the links,
//! one sync of a folder) is `fdl_core::remote::cloud::local`.
//!
//! The interface never talks to the service: it reads [`Cloud::status`]
//! (re-rendering on `cx.observe_global::<Cloud>`) and calls the actions
//! below, which return at once and report through the status.
//!
//! `QUIET_CLOUD_FAKE=<state>` fills the status with a made-up one and makes
//! the actions play along without a network, for building and checking the
//! interface: `signed-out`, `signing-in`, `synced`, `syncing`, `attention`,
//! `offline`, `full`. `QUIET_CLOUD_API` points the runtime at another
//! service (staging: `https://staging.api.quiet.md`).


#[cfg(not(target_family = "wasm"))]
mod auth;
#[cfg(not(target_family = "wasm"))]
mod desktop;
#[cfg(not(target_family = "wasm"))]
mod runtime;
#[cfg(not(target_family = "wasm"))]
mod twins;
#[cfg(target_family = "wasm")]
pub mod web;
#[cfg(not(target_family = "wasm"))]
use desktop as backend;
#[cfg(target_family = "wasm")]
use web as backend;

pub mod ui;

/// Who vouches for the person when signing in: Google, Apple, or a code sent to their email
/// (asked for and typed in the app, `ui::email`; the web client's own pages on app.quiet.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { Google, Apple, Email }

impl Provider {
    pub fn parse(s: &str) -> Option<Provider> { match s { "google" => Some(Provider::Google), "apple" => Some(Provider::Apple), "email" => Some(Provider::Email), _ => None } }
    pub fn id(self) -> &'static str { match self { Provider::Google => "google", Provider::Apple => "apple", Provider::Email => "email" } }
}

use fdl_core::remote::cloud::api::{FileVersion, Library, Usage};
use fdl_core::remote::cloud::conflict::Conflict;
use fdl_core::remote::cloud::status::*;
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Which side a conflict bar's button keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Keep { Mine, Theirs, Both }

pub struct Cloud {
    status: CloudStatus,
    fake: bool,
    /// Conflict records per folder, counted when a sync settles (reading them each time would be slow).
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    conflicts: HashMap<String, usize>,
    /// The site's demo (wasm, not the web client): nothing behind the interface.
    off: bool,
}

impl Global for Cloud {}

pub fn init(cx: &mut App) {
    let fake = std::env::var("QUIET_CLOUD_FAKE").ok();
    let status = fake.as_deref().map(fake_status).unwrap_or_default();
    let off = cfg!(target_family = "wasm") && !web_client();
    cx.set_global(Cloud { status, fake: fake.is_some(), conflicts: HashMap::new(), off });
    if fake.is_none() && !off { backend::init(cx) }
}

/// Nothing works without sync here (iOS, as the web client): the app opens on signing in, then on
/// the account's folders (`ui::mobile`), and holds only folders from the cloud.
pub fn sync_first() -> bool { cfg!(mobile) }

/// Whether the ways to start using a server of one's own show (cloud-self-host.md): deploying, connecting,
/// a scanned 添加设备 code or `quietmd://` link, 添加设备 itself. Off until that work is done
/// (`QUIET_SELFHOST=1` turns it on; in the web client `?selfhost=1` once, kept in localStorage).
/// A device already on its own server keeps it, and can go back to Quiet's.
pub fn selfhost_entries() -> bool {
    #[cfg(not(target_family = "wasm"))]
    { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("QUIET_SELFHOST").is_ok_and(|v| v == "1")) }
    #[cfg(target_family = "wasm")]
    {
        let Some(w) = web_sys::window() else { return false };
        let Some(s) = w.local_storage().ok().flatten() else { return false };
        if w.location().search().is_ok_and(|q| q.contains("selfhost=1")) { let _ = s.set_item("quiet.selfhost", "1"); }
        s.get_item("quiet.selfhost").ok().flatten().as_deref() == Some("1")
    }
}

/// The page is app.quiet.md's web client (always false on the desktop).
pub fn web_client() -> bool {
    #[cfg(target_family = "wasm")]
    return web::active();
    #[cfg(not(target_family = "wasm"))]
    false
}

/// Runs the backend's action (the desktop's runtime, or the web client's worker) unless the
/// status is made up or nothing is behind it (the site's demo).
macro_rules! real {
    ($cx:expr, $body:expr) => {{
        if !$cx.global::<Cloud>().fake && !$cx.global::<Cloud>().off { $body; }
    }};
}

// The interface (src/cloud/ui, its own line of work) is what calls most of these.
#[allow(dead_code)]
impl Cloud {
    pub fn status(cx: &App) -> &CloudStatus { &cx.global::<Cloud>().status }

    /// The folder's sync, if sync is on for it.
    pub fn folder<'a>(key: &str, cx: &'a App) -> Option<&'a FolderSync> { Self::status(cx).folders.iter().find(|f| f.key == key && f.library.is_some()) }

    fn set(cx: &mut App, f: impl FnOnce(&mut CloudStatus)) { cx.update_global::<Cloud, _>(|c, _| f(&mut c.status)) }

    /// Opens Google's page in the browser; the status goes SigningIn, then SignedIn
    /// (or back to SignedOut with [`Cloud::sign_in_error`] saying why).
    pub fn sign_in(cx: &mut App) { Self::sign_in_with(Provider::Google, cx) }
    /// Sign in with Apple (iOS: the system's sheet; elsewhere app.quiet.md's page in the browser);
    /// the status goes as with [`Cloud::sign_in`].
    pub fn sign_in_apple(cx: &mut App) { Self::sign_in_with(Provider::Apple, cx) }
    pub fn sign_in_with(provider: Provider, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| *s = fake_status("synced")); return }
        real!(cx, backend::sign_in(provider, cx));
    }
    /// Adds a way to sign in to the account signed in (Settings › Sync › 登录方式); the status's
    /// `adding` says so while its page or sheet is open, then `sign_ins` has it.
    pub fn add_sign_in(provider: Provider, cx: &mut App) {
        if cx.global::<Cloud>().fake {
            Self::set(cx, |s| if !s.sign_ins.iter().any(|m| m.provider == provider.id()) { s.sign_ins.push(fdl_core::remote::cloud::api::SignInMethod { provider: provider.id().into(), email: "hanmeimei@privaterelay.appleid.com".into() }) });
            return
        }
        real!(cx, backend::add_sign_in(provider, cx));
    }
    pub fn cancel_add(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.adding = None); return }
        real!(cx, backend::cancel_add(cx));
    }
    /// Takes a way to sign in away; never the last one.
    pub fn remove_sign_in(provider: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { let p = provider.to_string(); Self::set(cx, |s| if s.sign_ins.len() > 1 { s.sign_ins.retain(|m| m.provider != p) }); return }
        real!(cx, backend::remove_sign_in(provider, cx));
    }
    /// Sends a sign-in code to `email`: the seconds until another may be asked for, or why not
    /// (`bad_email`, `rate_limited`, or words to show). The made-up states take any address.
    pub fn email_send(email: String, cx: &mut App) -> Task<Result<u64, String>> {
        if cx.global::<Cloud>().fake { return Task::ready(if email.contains('@') { Ok(60) } else { Err("bad_email".into()) }) }
        #[cfg(not(target_family = "wasm"))]
        return desktop::email_send(email, cx);
        #[cfg(target_family = "wasm")]
        { let _ = email; Task::ready(Err("unavailable".into())) }
    }
    /// The code sent to `email`: signs in (the status goes SignedIn), or with `link` adds the address
    /// to the account signed in (as [`Cloud::add_sign_in`] does). Err: `wrong` (try again), `expired`
    /// (send a new one), `rate_limited`, or words to show. The made-up states take 123456.
    pub fn email_verify(email: String, code: String, link: bool, cx: &mut App) -> Task<Result<(), String>> {
        if cx.global::<Cloud>().fake {
            if code != "123456" { return Task::ready(Err("wrong".into())) }
            if link { Self::set(cx, |s| if !s.sign_ins.iter().any(|m| m.provider == "email") { s.sign_ins.push(fdl_core::remote::cloud::api::SignInMethod { provider: "email".into(), email }) }) }
            else { Self::set(cx, |s| *s = fake_status("synced")) }
            return Task::ready(Ok(()));
        }
        #[cfg(not(target_family = "wasm"))]
        return desktop::email_verify(email, code, link, cx);
        #[cfg(target_family = "wasm")]
        { let _ = (email, code, link); Task::ready(Err("unavailable".into())) }
    }
    /// The runtime knows whether someone is signed in (it has read the keychain); made-up states always do.
    pub fn ready(cx: &App) -> bool {
        let c = cx.global::<Cloud>();
        if c.fake || c.off { return true }
        #[cfg(not(target_family = "wasm"))]
        return desktop::ready(cx);
        #[cfg(target_family = "wasm")]
        true
    }
    /// Why the last sign-in didn't work (sign-in not set up in this build, cancelled in the browser, offline …).
    pub fn sign_in_error(cx: &App) -> Option<String> { if cx.global::<Cloud>().off { None } else { backend::sign_in_error(cx) } }
    pub fn cancel_sign_in(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.account = AccountState::SignedOut); return }
        real!(cx, backend::cancel_sign_in(cx));
    }
    /// Forgets the session here; folders stay as they are on disk.
    pub fn sign_out(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| { *s = CloudStatus { folders: s.folders.iter().cloned().map(|mut f| { f.library = None; f.state = SyncState::Off; f }).collect(), ..Default::default() } }); return }
        real!(cx, backend::sign_out(false, cx));
    }
    /// Signs every device of the account out, this one too; folders stay on each.
    pub fn sign_out_everywhere(cx: &mut App) {
        if cx.global::<Cloud>().fake { return Self::sign_out(cx) }
        real!(cx, backend::sign_out(true, cx));
    }
    /// The web client, its session over: the files that hadn't reached the cloud, downloaded as a zip.
    pub fn export_unsynced(_cx: &mut App) {
        #[cfg(target_family = "wasm")] web::export_unsynced();
    }
    /// The web client, its session over: this browser's copies go, then it starts over signed out.
    pub fn forget_browser(_cx: &mut App) {
        #[cfg(target_family = "wasm")] web::sign_out(false, _cx);
    }
    /// Signs another device out (Settings › Sync's list of where the account is signed in).
    pub fn revoke_session(id: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.devices.retain(|d| d.id != id)); return }
        real!(cx, backend::revoke_session(id, cx));
    }

    /// Turns sync on (a first upload into a new library named like the folder) or off (files stay).
    pub fn set_folder(key: &str, on: bool, cx: &mut App) {
        if cx.global::<Cloud>().fake {
            let key = key.to_string();
            Self::set(cx, |s| if let Some(f) = s.folders.iter_mut().find(|f| f.key == key) {
                f.library = on.then(|| format!("fake-{key}"));
                f.state = if on { SyncState::Syncing { phase: Phase::FirstUpload, done: 0, total: 1, bytes: None } } else { SyncState::Off };
            });
            return
        }
        real!(cx, backend::set_folder(key, on, None, cx));
    }
    /// Turns sync on by joining `library`, one already in the cloud (the person chose it, e.g. one of the same name).
    pub fn join(key: &str, library: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { return Self::set_folder(key, true, cx) }
        real!(cx, backend::set_folder(key, true, Some(library.to_string()), cx));
    }
    /// Syncs now (one folder, or all).
    pub fn sync_now(key: Option<&str>, cx: &mut App) { real!(cx, backend::sync_now(key, cx)); }
    /// Pauses or resumes a first upload or download.
    pub fn pause(key: &str, paused: bool, cx: &mut App) { real!(cx, backend::pause(key, paused, cx)); }
    /// A library from the cloud into a new folder at `into`, added as a top-level folder.
    pub fn download(library: &str, into: PathBuf, cx: &mut App) { real!(cx, backend::download(library, into, cx)); }
    /// Settings › Sync's account pieces (the desktop's runtime; the web client asks the service from the page).
    pub fn restore(library: &str, cx: &mut App) { real!(cx, backend::restore(library, cx)); }
    pub fn start_export(history: bool, cx: &mut App) { real!(cx, backend::start_export(history, cx)); }
    pub fn download_export(id: &str, cx: &mut App) { real!(cx, backend::download_export(id, cx)); }
    pub fn delete_account(cx: &mut App) { real!(cx, backend::delete_account(cx)); }
    /// 管理空间: where the account's space goes, and letting some of it go.
    pub fn load_space(cx: &mut App) { real!(cx, backend::load_space(cx)); }
    pub fn clear_history(library: &str, cx: &mut App) { real!(cx, backend::clear_history(library, cx)); }
    pub fn purge_library(library: &str, cx: &mut App) { real!(cx, backend::purge_library(library, cx)); }
    /// Removes the folder's library from the cloud (restorable for 30 days from the account page); the folder stays here.
    pub fn remove_from_cloud(key: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { return Self::set_folder(key, false, cx) }
        real!(cx, backend::remove_from_cloud(key, cx));
    }
    /// For a folder in `Attention(FirstChoice)`: put the two together.
    pub fn merge_first(key: &str, cx: &mut App) { real!(cx, backend::merge_first(key, cx)); }
    /// The top-level folder `key` is at `path` now (renamed in the app): its sync goes on there.
    pub fn moved(key: &str, path: &std::path::Path, cx: &mut App) { real!(cx, backend::moved(key, path, cx)); }
    /// A window came forward: every synced library checks its head.
    pub fn focused(cx: &mut App) { real!(cx, backend::focused(cx)); }

    /// A file's conflict records (by its path in top-level folder `key`), oldest first.
    pub fn conflicts(key: &str, path: &str) -> Vec<(PathBuf, Conflict)> { backend::conflicts(key, path) }
    /// The person picked on a conflict bar: the file gets the pick, the record goes, and the folder syncs.
    pub fn resolve(record: &Path, keep: Keep, cx: &mut App) {
        real!(cx, if let Err(e) = backend::resolve(record, keep, cx) { crate::logging::write(&format!("cloud: resolving a conflict: {e:#}")) });
    }

    /// A file's versions in the cloud, newest first.
    pub fn history(key: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<FileVersion>>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::history(key, path, cx) }
        let _ = (key, path);
        cx.background_spawn(async { Ok(vec![]) })
    }
    /// A version's contents, for previewing.
    pub fn version(key: &str, sha: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::version(key, sha, cx) }
        let _ = (key, sha);
        cx.background_spawn(async { Ok(vec![]) })
    }
    /// A version by its commit and path ([`FileVersion::commit`]): large files too.
    pub fn version_at(key: &str, commit: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
        if !cx.global::<Cloud>().fake && !cx.global::<Cloud>().off { return backend::version_at(key, commit, path, cx) }
        let _ = (key, commit, path);
        cx.background_spawn(async { Ok(vec![]) })
    }

    // ---- a server of one's own (docs/design/cloud-self-host.md); the desktop's (the web client and phones connect with a link)

    /// Shows connecting to or deploying a server of one's own (Settings › Sync › 自己的服务器); one connected before is gone back to.
    pub fn use_own(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Choose)); return }
        real!(cx, backend::use_own(cx));
    }
    /// Back to Quiet's service (its sign-in and folders as they were).
    pub fn use_official(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| { s.setup = None; s.server = None }); return }
        real!(cx, backend::use_server(None, cx));
    }
    /// A connection link from outside (a scanned QR code, a `quietmd://` link): the Sync page (a phone's
    /// sign-in screen) asks whether to connect to its server.
    pub fn offer(link: &str, cx: &mut App) {
        if !selfhost_entries() { return }
        let link = link.to_string();
        Self::set(cx, |s| s.setup = Some(Setup::Offer { link: link.clone() }));
        real!(cx, backend::offer(link, cx));
    }
    /// Cloudflare's token page opened: the Sync page waits for the token (`Setup::Token`).
    pub fn await_token(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Token { china: false })); return }
        real!(cx, backend::await_token(cx));
    }
    /// Connects with a connection link (or address and key), as pasted.
    pub fn connect(text: &str, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Connecting)); return }
        real!(cx, backend::connect(text, cx));
    }
    /// Deploys the server to the Cloudflare account of `token` (on `domain` too, when given), then connects.
    pub fn deploy(token: &str, domain: Option<String>, cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Deploying { step: 2, of: 6 })); return }
        #[cfg(not(target_family = "wasm"))]
        real!(cx, backend::deploy(token, domain, cx));
        #[cfg(target_family = "wasm")]
        let _ = (token, domain);
    }
    /// A one-time link (and its QR code) to add another device.
    pub fn pair_device(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = Some(Setup::Link { link: "https://quiet-sync.han.workers.dev/pair#qp_fake000000000000000000000".into(), app_link: "quietmd://open?view=sync&connect=https%3A%2F%2Fquiet-sync.han.workers.dev%2Fpair%23qp_fake000000000000000000000".into(), expires: Some(fdl_core::remote::cloud::now() + 600_000), key: false })); return }
        real!(cx, backend::pair_device(cx));
    }
    /// A new server key; the old link stops working.
    pub fn rotate_key(cx: &mut App) { real!(cx, backend::rotate_key(cx)); }
    /// Brings the server to this version of Quiet.
    pub fn upgrade_server(cx: &mut App) {
        #[cfg(not(target_family = "wasm"))]
        real!(cx, backend::upgrade_server(cx));
        #[cfg(target_family = "wasm")]
        let _ = cx;
    }
    /// Closes a link shown or a failure.
    pub fn dismiss_setup(cx: &mut App) {
        if cx.global::<Cloud>().fake { Self::set(cx, |s| s.setup = None); return }
        real!(cx, backend::dismiss_setup(cx));
    }

    /// One of `QUIET_CLOUD_FAKE`'s made-up states, for the 组件库 panel.
    pub fn sample(state: &str) -> CloudStatus { fake_status(state) }
}

fn fake_status(state: &str) -> CloudStatus {
    let account = AccountState::SignedIn { email: "han.meimei@example.com".into(), name: "Han Meimei".into(), picture: None };
    let usage = Some(Usage { current: 312 << 20, history: 41 << 20, quota: 2 << 30 });
    let folder = |key: &str, name: &str, state: SyncState, on: bool| FolderSync { key: key.into(), name: name.into(), library: on.then(|| format!("lib-{key}")), state, conflicts: 0 };
    let now = fdl_core::remote::cloud::now();
    let device = |id: &str, kind: &str, name: &str, version: &str, last_seen: u64, current: bool| fdl_core::remote::cloud::api::Session { id: id.into(), kind: kind.into(), device_name: name.into(), platform: String::new(), app_version: version.into(), created: last_seen, last_seen, current };
    let elsewhere = vec![Library { id: "lib-x".into(), name: "Work".into(), format: 6, head: None, created: now, updated: now - 3_600_000, bytes: 120 << 20, files: 860 }];
    match state {
        "signed-out" => CloudStatus::default(),
        "closed-beta" => CloudStatus { sign_in_error: Some(fdl_core::remote::cloud::api::CLOSED_BETA.into()), ..Default::default() },
        "signing-in" => CloudStatus { account: AccountState::SigningIn, ..Default::default() },
        "syncing" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Syncing { phase: Phase::FirstUpload, done: 312, total: 2048, bytes: None }, true),
            folder("k2", "Notes", SyncState::Synced { at: now - 120_000 }, true),
        ], elsewhere,
            export: Some(fdl_core::remote::cloud::api::Export { id: "x2".into(), status: "running".into(), history: true, created: now - 20_000, ready: None, expires: None, bytes: 0, files: 0, url: None }),
            ..Default::default() },
        "attention" => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Attention(Reason::TooLarge { files: vec![("videos/demo.mov".into(), 3 << 30)] }), true),
            folder("k2", "Notes", SyncState::Attention(Reason::FirstChoice), true),
            folder("k3", "Archive", SyncState::Off, false),
        ], elsewhere, ..Default::default() },
        "offline" => CloudStatus { account, usage, folders: vec![folder("k1", "Quiet.md", SyncState::Offline, true)], elsewhere: vec![], ..Default::default() },
        "full" => {
            // 管理空间 open: a folder whose deleted pages left their pictures behind, and one removed from the cloud
            use fdl_core::remote::cloud::api::{Amount, Kept, Kinds, LibrarySpace, Sized, Space};
            let am = |mb: u64, files: u64| Amount { bytes: mb << 20, files };
            let notes = LibrarySpace { id: "lib-k1".into(), name: "Quiet.md".into(), deleted: None, current: am(1900, 1331),
                kinds: Kinds { documents: am(1, 8), attachments: am(1897, 655), trash: am(2, 602), other: Amount { bytes: 40 << 10, files: 66 } },
                history: am(148, 37),
                largest: vec![Sized { path: ".assets/旅行视频.mov".into(), size: 210 << 20 }, Sized { path: ".assets/IMG_2041.HEIC".into(), size: 18 << 20 }, Sized { path: ".assets/扫描件.pdf".into(), size: 12 << 20 }],
                largest_history: vec![Kept { path: ".assets/旧封面.png".into(), bytes: 96 << 20, versions: 1, deleted: true }, Kept { path: "周报.md".into(), bytes: 2 << 20, versions: 14, deleted: false }] };
            let old = LibrarySpace { id: "lib-old".into(), name: "Old drafts".into(), deleted: Some(now - 2 * 86_400_000), current: am(3, 214), ..Default::default() };
            let usage = Usage { current: 1900 << 20, history: 148 << 20, quota: 2 << 30 };
            CloudStatus { account, usage: Some(usage), folders: vec![folder("k1", "Quiet.md", SyncState::Attention(Reason::QuotaFull), true)], elsewhere: vec![],
                space: Some(SpaceView { space: Some(Space { usage, libraries: vec![notes], deleted: vec![old] }), busy: None }), ..Default::default() }
        }
        _ => CloudStatus { account, usage, folders: vec![
            folder("k1", "Quiet.md", SyncState::Synced { at: now - 120_000 }, true),
            folder("k2", "Notes", SyncState::Off, false),
        ], elsewhere, devices: vec![
            device("d1", "app", "Han’s MacBook Pro", "0.2.1", now - 60_000, true),
            device("d2", "app", "Office PC", "0.2.1", now - 26 * 3_600_000, false),
            device("d3", "web", "Chrome on macOS", "", now - 3 * 86_400_000, false),
        ],
            deleted: vec![fdl_core::remote::cloud::api::DeletedLibrary {
                library: Library { id: "lib-old".into(), name: "Old drafts".into(), format: 6, head: None, created: now - 90 * 86_400_000, updated: now - 3 * 86_400_000, bytes: 3 << 20, files: 214 },
                deleted: now - 2 * 86_400_000, purge_at: now + 28 * 86_400_000 }],
            export: Some(fdl_core::remote::cloud::api::Export { id: "x1".into(), status: "ready".into(), history: false, created: now - 600_000, ready: Some(now - 300_000), expires: Some(now + 86_400_000 - 300_000), bytes: 48 << 20, files: 2310, url: None }),
            sign_ins: vec![fdl_core::remote::cloud::api::SignInMethod { provider: "google".into(), email: "han.meimei@example.com".into() }], ..Default::default() },
    }
}

/// Where a cloud folder named `name` goes by default: 文稿/<name>, or `<name> (2)`… when that is taken.
/// A folder of that name holding only the guides as seeded (`guides::pristine`), synced with
/// nothing, is not taken where it can be put away to be had back (`guides::put_away`): it makes way
/// for the cloud folder (a phone an older build gave a 「Quiet Notes」 of guides showed the
/// account's 「Quiet Notes」 as 「Quiet Notes (2)」).
pub(crate) fn default_place(name: &str, cx: &App) -> PathBuf {
    let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
    let clean: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let clean = if clean.trim().is_empty() { "Quiet".to_string() } else { clean.trim().to_string() };
    let first = docs.join(&clean);
    let synced = |p: &std::path::Path| {
        let store = cx.global::<crate::shared_store::SharedStore>();
        Cloud::status(cx).folders.iter().any(|f| f.library.is_some() && store.top_keys_dirs().iter().any(|(k, d)| *k == f.key && d == p))
    };
    if first.is_dir() && !synced(&first) && crate::guides::pristine(&first) {
        match crate::guides::put_away(&first) {
            Ok(()) => return first,
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {}
            Err(e) => crate::logging::write(&format!("cloud: {}: {e}", first.display())),
        }
    }
    (1..).map(|n| docs.join(if n == 1 { clean.clone() } else { format!("{clean} ({n})") }))
        .find(|p| !p.exists() || std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_none())).unwrap()
}
