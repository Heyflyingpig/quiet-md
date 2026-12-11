//! [`super::Cloud`]'s actions on the desktop: the [`Runtime`] kept as a
//! global of its own, a pump on the main thread that applies what its
//! threads report, and the status rebuilt from it after each change.

use super::Provider;
use super::runtime::{self, Event, Runtime};
use super::{Cloud, Keep};
use fdl_core::remote::cloud::api::{self, FileVersion};
use fdl_core::remote::cloud::conflict::{self, Conflict, Pick};
use fdl_core::remote::cloud::local::{self, Home, Link};
use fdl_core::remote::cloud::status::*;
use fdl_core::remote::{Error, SyncRemote};
use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct Rt(Runtime);
impl Global for Rt {}

fn the(cx: &mut App) -> Option<&mut Runtime> { if cx.has_global::<Rt>() { Some(&mut cx.global_mut::<Rt>().0) } else { None } }

pub fn init(cx: &mut App) {
    let (rt, rx) = Runtime::start();
    cx.set_global(Rt(rt));
    // The first frame already knows who was signed in (iOS draws its first page from it).
    if cx.has_global::<crate::shared_store::SharedStore>() { rebuild(cx) }
    // The proxy sync goes through (Settings › Sync's, else the system's, its PAC script's too), found
    // off the main thread now so the first request needn't wait; each request asks for it (`remote::proxy`).
    #[cfg(not(target_os = "ios"))]
    {
        fdl_core::remote::proxy::set_override(Some(crate::settings::prefs().sync_proxy.clone()));
        cx.background_spawn(async { fdl_core::remote::proxy::route() }).detach();
    }
    cx.spawn(async move |cx| {
        let mut ticks = 0u32;
        loop {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let events: Vec<Event> = rx.try_iter().collect();
            ticks = ticks.wrapping_add(1);
            cx.update(|cx| {
                // iOS: the sign-in sheet closed before Google answered; the port stops waiting.
                #[cfg(target_os = "ios")]
                if crate::ios_auth::take_closed() && the(cx).is_some_and(|rt| rt.signing_in.is_some()) { cancel_sign_in(cx) }
                // Android: back on a network; every folder syncs now instead of at its next retry.
                #[cfg(target_os = "android")]
                if crate::android::take_online() && let Some(rt) = the(cx) { rt.sync_now(None) }
                let changed = !events.is_empty();
                for e in events { apply(e, cx) }
                // Every 2 s: downloads whose folder has been added, folders added or removed elsewhere; every 10 min the account.
                if ticks.is_multiple_of(10) { adopt_downloads(cx); rebuild(cx); twins(cx) } else if changed { rebuild(cx) }
                if super::sync_first() && (changed || ticks.is_multiple_of(10)) { join_all(cx) }
                if let Some(rt) = the(cx) { rt.retry_account() }
                // new devices asking to be let in (允许), every half minute while this one has the keys
                if let Some(rt) = the(cx) && rt.e2ee.on() && rt.e2ee.last_joins.is_none_or(|t| t.elapsed() >= super::e2ee::JOINS_EVERY) && let Some(w) = rt.e2ee_with() {
                    rt.e2ee.last_joins = Some(std::time::Instant::now());
                    super::e2ee::look_for_joins(w);
                }
                if ticks.is_multiple_of(3000) && let Some(rt) = the(cx) { rt.refresh_account(true) }
                // an export being packed: its state every 4 s
                else if ticks.is_multiple_of(20) && let Some(rt) = the(cx) && rt.export.as_ref().is_some_and(|x| x.status == "running") { rt.refresh_account(true) }
            });
        }
    }).detach();
    cx.on_app_quit(|cx| { if let Some(rt) = the(cx) { rt.quit() } async {} }).detach();
}

fn apply(e: Event, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    match e {
        Event::Boot(token, device) => { rt.token = token; rt.device = Some(device); rt.reconcile(); rt.refresh_account(true) }
        Event::Folder(key, s) => {
            // A sync that ended after its folder stopped syncing (or a download's stand-in) says nothing worth showing, a problem aside.
            if rt.home.load().link(&key).is_none() && !matches!(s, SyncState::Attention(_)) { rt.states.remove(&key); return }
            let settled = !matches!(s, SyncState::Syncing { .. });
            // A first upload or download just ended: the space it took shows now, not at the next look (every 10 min, or a window coming forward).
            let first = matches!(rt.states.get(&key), Some(SyncState::Syncing { phase: Phase::FirstUpload | Phase::FirstDownload, .. }));
            rt.states.insert(key.clone(), s);
            if settled && first { rt.refresh_account(true) }
            // locked while this device thought it had the keys (removed on another device, which lets them go):
            // the account is looked at now, and this device asks to be let in again, not at the next look (10 min)
            if matches!(rt.states.get(&key), Some(SyncState::Attention(Reason::Locked))) && rt.e2ee.on() { rt.refresh_account(true) }
            let synced = matches!(rt.states.get(&key), Some(SyncState::Synced { .. }));
            if settled { recount(&key, cx) }
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            if synced { crate::mirror_settings::synced(&key, cx) }
            #[cfg(any(target_os = "ios", target_os = "android"))]
            let _ = synced;
        }
        Event::Expired => {
            let _ = rt.home.update(|c| c.expired = true);
            rt.stop_all();
        }
        Event::Account { token, usage, sign_ins, libraries, sessions, deleted, export } => rt.took_account(token.as_deref(), usage, sign_ins, libraries, sessions, deleted, export),
        Event::Space(s) => {
            rt.usage = Some(s.usage);
            rt.deleted.retain(|d| s.deleted.iter().any(|x| x.id == d.library.id));
            let was = rt.space.take().unwrap_or_default();
            // The open list follows what was let go of (its rows, and whether it is still there).
            let reopen = was.open.as_ref().filter(|o| !o.unsupported && s.libraries.iter().any(|l| l.id == o.library && l.types.known)).map(|o| (o.library.clone(), o.list, o.kind, o.sort, o.all));
            let open = was.open.filter(|o| s.libraries.iter().any(|l| l.id == o.library));
            rt.space = Some(SpaceView { space: Some(s), busy: None, open, unused: was.unused });
            if let Some((lib, list, kind, sort, all)) = reopen { space_list(&lib, list, kind, sort, all, cx) }
        }
        Event::ExportLink(Ok(url)) => {
            if crate::devtools::scripted() { eprintln!("devtools: open {url}") } else { cx.open_url(&url) }
            if let Some(rt) = the(cx) { rt.refresh_account(true) }
        }
        Event::ExportLink(Err(m)) | Event::Failed(m) => toast(cx, crate::design::ToastTone::Error, m),
        Event::AccountDeleted => { sign_out(false, cx); }
        // A phone holds only the cloud's folders: one removed from the cloud leaves it too.
        Event::RemovedFromCloud(key) => if super::sync_first() && let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) {
            let _ = h.update(cx, |w, window, cx| w.drop_removed_folder(&key, window, cx));
        },
        Event::Restored(lib) => if let Some(rt) = the(cx) {
            let keys: Vec<String> = rt.home.load().folders.iter().filter(|l| l.library == lib).map(|l| l.key.clone()).collect();
            for k in keys { rt.states.insert(k.clone(), SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None }); rt.sync_now(Some(&k)) }
            rt.refresh_account(true);
        },
        Event::SignedIn(r) => {
            rt.signing_in = None;
            match r {
                Ok((_, token)) => { rt.token = Some(token); rt.sign_in_error = None; rt.libraries.clear(); rt.reconcile(); rt.refresh_account(true) }
                // cancelled on the page or sheet: back to signed out, nothing to say
                Err(m) => rt.sign_in_error = (m != "cancelled").then_some(m),
            }
        }
        Event::SignIns(r) => {
            let added = rt.adding.take().map(|(p, _)| p);
            match r {
                Ok(s) => {
                    let new = added.filter(|p| s.iter().any(|m| &m.provider == p) && !rt.sign_ins.iter().any(|m| &m.provider == p));
                    rt.sign_ins = s;
                    if let Some(p) = new { toast(cx, crate::design::ToastTone::Success, super::ui::page::added_text(&p)) }
                }
                Err(m) if m == "cancelled" => {}
                Err(m) => toast(cx, crate::design::ToastTone::Error, super::ui::page::link_error_text(&m)),
            }
        }
        Event::Revoked(r) => {
            if let Err(e) = r { runtime::log(&format!("cloud: sign a device out: {e}")) }
            rt.refresh_account(true)
        }
        Event::Linked(key, r) => {
            rt.linking.remove(&key);
            match r {
                Ok(link) => {
                    // nobody was asked which cloud folder (local::recognize): what was done, said once
                    let name = link.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let said = match rt.libraries.iter().find(|l| l.id == link.library) {
                        Some(l) if link.merge => Some(crate::localized_format!("已接上云端的「{}」，两边的文件合到了一起", "Connected to “{}” in the cloud; the files on both sides are together now", l.name)),
                        None if rt.libraries.iter().any(|l| l.name == name) => Some(crate::localized_format!("云端已有另一个「{}」，这个文件夹作为「{}」上传", "The cloud has another “{}”, so this folder goes up as “{}”", name, local::fresh_name(&name, &rt.libraries))),
                        _ => None,
                    };
                    rt.reconcile(); rt.refresh_account(true);
                    if let Some(m) = said { toast(cx, crate::design::ToastTone::Success, m) }
                }
                Err(e) => { let s = local::folder_state(&SyncState::Off, &Err(e)); rt.states.insert(key, s); }
            }
        }
        Event::Merged(key, r) => {
            rt.linking.remove(&key);
            match r {
                Ok((link, shot)) => {
                    rt.reconcile(); rt.refresh_account(true);
                    let name = rt.libraries.iter().find(|l| l.id == link.library).map(|l| l.name.clone()).unwrap_or_default();
                    let path = link.path.clone();
                    if let Some(w) = cx.windows().into_iter().find(|w| w.downcast::<crate::app::Workspace>().is_some()) {
                        let t = crate::design::Toast::new(crate::design::ToastTone::Success, crate::localized_format!("已和云端的「{}」合并", "Merged with “{}” in the cloud", name))
                            .description(crate::settings::tr("两边的文件放在了一起，内容不同的文件两份都留着。合并前这台电脑上的文件夹另存了一份，可以撤销。", "The files on both sides are together now; where a file differed, both copies are kept. The folder on this computer was saved first, so you can undo this."))
                            .action(crate::settings::tr("撤销", "Undo"), move |_, cx| undo_merge(&key, &path, &shot, cx))
                            .lasting();
                        crate::design::toast::show(w, t, cx);
                    }
                }
                Err(e) => { let s = local::folder_state(&SyncState::Off, &Err(e)); rt.states.insert(key, s); }
            }
        }
        Event::Unmerged(key, r) => match r {
            Ok(()) => { rt.states.remove(&key); rt.reconcile(); rt.refresh_account(true); toast(cx, crate::design::ToastTone::Success, crate::settings::tr("已撤销合并：这台电脑上的文件夹回到了合并前，不再同步。", "Merge undone: the folder on this computer is back as it was, and no longer syncs.").into()) }
            Err(e) => toast(cx, crate::design::ToastTone::Error, crate::localized_format!("没能撤销合并：{}", "Couldn’t undo the merge: {}", e)),
        },
        Event::Flush(ack) => { flush_windows(cx); let _ = ack.send(()); }
        Event::Server(info) => rt.server = Some(info),
        // The country found once the token page was left (or the deploy begun) changes nothing.
        Event::Setup(Some(Setup::Token { china })) => if matches!(rt.setup, Some(Setup::Token { .. })) { rt.setup = Some(Setup::Token { china }) },
        Event::Setup(s) => rt.setup = s,
        Event::Connected(base) => {
            rt.switch(&base);
            rt.setup = None;
            toast(cx, crate::design::ToastTone::Success, crate::localized_format!("已连接到 {}，现在可以打开文件夹的同步了。", "Connected to {}. You can turn sync on for your folders now.", local::host(&base).replace('_', ":")));
        }
        Event::E2ee(n) => {
            let with = rt.e2ee_with();
            let after = rt.e2ee.took(n, with);
            if after.refresh { rt.refresh_account(true) }
            if after.sync { rt.sync_now(None) }
            if let Some(m) = after.toast { toast(cx, crate::design::ToastTone::Success, m) }
        }
    }
}

/// A toast in the first window; the same words again within a minute are not shown twice (a list asked again
/// as the space refreshes, a retry).
pub(super) fn toast(cx: &mut App, tone: crate::design::ToastTone, m: String) {
    static LAST: std::sync::Mutex<Option<(String, std::time::Instant)>> = std::sync::Mutex::new(None);
    if let Ok(mut last) = LAST.lock() {
        if last.as_ref().is_some_and(|(t, at)| *t == m && at.elapsed() < std::time::Duration::from_secs(60)) { return }
        *last = Some((m.clone(), std::time::Instant::now()));
    }
    if let Some(w) = cx.windows().into_iter().find(|w| w.downcast::<crate::app::Workspace>().is_some()) {
        crate::design::toast::show(w, crate::design::Toast::new(tone, m), cx);
    }
}

/// Every window saves what it holds (sync is about to look at the files).
pub fn flush_windows(cx: &mut App) {
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
        let _ = h.update(cx, |w, _, cx| if !w.store.file_task_busy() && !w.tree_writes_pending() { w.flush(cx); });
    }
}

fn adopt_downloads(cx: &mut App) {
    let store = cx.global::<crate::shared_store::SharedStore>().clone();
    let Some(rt) = the(cx) else { return };
    let mut adopted = false;
    let home = rt.home.clone();
    let mut linked = vec![];
    rt.joining.retain(|(path, lib)| {
        let Some(key) = store.folder_of_path(path) else { return true };
        // Its first sync brings the library down (put together with the `.quiet/` Quiet just made there).
        let link = Link { key: key.clone(), path: path.clone(), library: lib.clone(), merge: true, paused: false, apart: false };
        if let Err(e) = home.update(|c| { c.folders.retain(|x| x.key != key); c.former.remove(&key); c.folders.push(link) }) { runtime::log(&format!("cloud: {e}")); return true }
        linked.push(key);
        adopted = true;
        false
    });
    for key in linked { rt.states.insert(key, SyncState::Syncing { phase: Phase::FirstDownload, done: 0, total: 0, bytes: None }); }
    if adopted { rt.reconcile(); rt.refresh_account(true) }
}

/// iOS keeps every folder of the account on the device: one in the cloud and not here yet (just
/// signed in, or made on a computer since) starts coming down at once, nothing to tap; an encrypted
/// one once this device has the keys (its name opens then).
fn join_all(cx: &mut App) {
    if !matches!(cx.global::<Cloud>().status.account, AccountState::SignedIn { .. }) { return }
    let libs: Vec<(String, String)> = cx.global::<Cloud>().status.elsewhere.iter().filter(|l| !super::locked(l)).map(|l| (l.id.clone(), l.name.clone())).collect();
    for (id, name) in libs { download(&id, super::default_place(&name, cx), cx) }
}

/// The status from the runtime, the config and the sidebar's folders.
pub fn rebuild(cx: &mut App) {
    let tops = cx.global::<crate::shared_store::SharedStore>().shown_tops();
    let conflicts = cx.global::<Cloud>().conflicts.clone();
    let (pair_seen, pairs) = cx.global::<Cloud>().pairs.clone();
    let Some(rt) = the(cx) else { return };
    let c = rt.home.load();
    let account = match &c.user {
        _ if rt.signing_in.is_some() => AccountState::SigningIn,
        Some(u) if c.expired => AccountState::Expired { email: u.email.clone() },
        // iOS, while the keychain is still being read: someone this config says is signed in sees their
        // folders' page at once (skeletons until the account answers), not a blank window; if the keychain
        // has no session after all, the sign-in page follows.
        Some(u) if rt.token.is_some() || (rt.device.is_none() && super::sync_first()) => AccountState::SignedIn { email: u.email.clone(), name: u.name.clone(), picture: u.picture.as_deref().map(|p| runtime::avatar_path(&rt.home, p)).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()) },
        _ => AccountState::SignedOut,
    };
    crate::profile::set_account(match &account { AccountState::SignedIn { name, picture, .. } => Some((name.clone(), picture.clone())), _ => None });
    let signed_in = matches!(account, AccountState::SignedIn { .. } | AccountState::Expired { .. });
    let folders = tops.iter().map(|(key, name, path, _)| {
        let link = c.link(key);
        let linking = link.is_none() && rt.linking.contains(key);
        // added to come down from the cloud and not linked yet: its first download, from the start
        let joining = link.is_none().then(|| rt.joining.iter().find(|(p, _)| p == path || (p.canonicalize().ok().is_some_and(|c| path.canonicalize().ok() == Some(c)))).map(|(_, l)| l.clone())).flatten();
        let state = match link {
            None if joining.is_some() => SyncState::Syncing { phase: Phase::FirstDownload, done: 0, total: 0, bytes: None },
            None if linking => rt.states.get(key).cloned().unwrap_or(SyncState::Syncing { phase: Phase::FirstUpload, done: 0, total: 0, bytes: None }),
            // a phone holds only the cloud's folders: one only here (an older build's) asks to be uploaded or taken off
            None if super::sync_first() && signed_in && !rt.states.get(key).is_some_and(|s| matches!(s, SyncState::Attention(_))) => SyncState::Attention(Reason::LocalOnly),
            None => rt.states.get(key).filter(|s| matches!(s, SyncState::Attention(_))).cloned().unwrap_or_default(),
            Some(_) if c.expired => SyncState::Attention(Reason::SignIn),
            Some(_) if rt.is_paused(key) => match rt.states.get(key) { Some(s @ SyncState::Paused { .. }) => s.clone(), _ => SyncState::Paused { done: 0, total: 0 } },
            Some(_) => rt.states.get(key).cloned().unwrap_or(SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None }),
        };
        FolderSync { key: key.clone(), name: name.clone(), library: link.map(|l| l.library.clone()).or(joining).or_else(|| linking.then(String::new)), state, conflicts: conflicts.get(key).map_or(0, Vec::len) }
    }).collect();
    let free: Vec<api::Library> = if signed_in { rt.libraries.iter().filter(|l| !c.folders.iter().any(|x| x.library == l.id) && !rt.joining.iter().any(|(_, j)| *j == l.id)).cloned().collect() } else { vec![] };
    // the folders here not syncing, and the cloud's free ones they may be (one folder, shown once)
    let unsynced: Vec<(String, PathBuf, String)> = tops.iter().filter(|(key, ..)| c.link(key).is_none() && !rt.linking.contains(key)).map(|(k, n, p, _)| (k.clone(), p.clone(), n.clone())).collect();
    let seen = format!("{:?}{:?}", unsynced.iter().map(|u| &u.0).collect::<Vec<_>>(), free.iter().map(|l| (&l.id, &l.head)).collect::<Vec<_>>());
    let paired: std::collections::BTreeMap<String, String> = pairs.into_iter().filter(|(k, l)| unsynced.iter().any(|u| &u.0 == k) && free.iter().any(|f| &f.id == l)).collect();
    let elsewhere = free.iter().filter(|l| !paired.values().any(|p| *p == l.id)).cloned().collect();
    let ask = (signed_in && seen != pair_seen && !unsynced.is_empty() && !free.is_empty() && !super::sync_first()).then(|| (rt.home.clone(), rt.http.clone(), rt.token.clone()));
    let sign_in_error = if signed_in { None } else { rt.sign_in_error.clone() };
    let devices = if signed_in { rt.sessions.clone() } else { vec![] };
    let (deleted, export) = if signed_in { (rt.deleted.clone(), rt.export.clone()) } else { (vec![], None) };
    let (sign_ins, adding) = if signed_in { (rt.sign_ins.clone(), rt.adding.as_ref().map(|(p, _)| p.clone())) } else { (vec![], None) };
    let server = rt.home.self_hosted().then(|| OwnServer { base: rt.home.base.clone(), info: rt.server.clone() });
    let space = if signed_in { rt.space.clone() } else { None };
    let pending = conflicts.iter().filter(|(_, l)| !l.is_empty()).map(|(k, l)| (k.clone(), l.clone())).collect();
    let e2ee = if signed_in { rt.e2ee.status(&rt.libraries, &c.encrypted) } else { Default::default() };
    let status = CloudStatus { pending, account, usage: if signed_in { rt.usage } else { None }, folders, elsewhere, paired, devices, sign_in_error, deleted, export, sign_ins, adding, server, setup: rt.setup.clone(), space, e2ee };
    if cx.global::<Cloud>().status != status { cx.update_global::<Cloud, _>(|c, _| c.status = status); }
    // which cloud folder each folder here is, looked at off the main thread when either side changed
    if let Some((home, http, Some(token))) = ask {
        cx.update_global::<Cloud, _>(|c, _| c.pairs.0 = seen.clone());
        cx.spawn(async move |cx| {
            let found = cx.background_spawn(async move {
                let mut api = home.api(http, local::platform());
                api.token = Some(token);
                local::pair(&api, &unsynced, &free.iter().collect::<Vec<_>>())
            }).await;
            cx.update(|cx| {
                // still what it was asked for
                if cx.global::<Cloud>().pairs.0 != seen { return }
                cx.update_global::<Cloud, _>(|c, _| c.pairs.1 = found.into_iter().collect());
                rebuild(cx);
            });
        }).detach();
    }
}

fn changed(cx: &mut App) { rebuild(cx) }

/// Google's or Apple's page (in the browser, or the system's sheet on iOS); the status goes SigningIn, then SignedIn.
pub fn sign_in(provider: Provider, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let cancel = Arc::new(AtomicBool::new(false));
    match super::auth::sign_in(provider, rt.home.clone(), rt.http.clone(), cancel.clone(), rt.events.clone()) {
        Ok(open) => {
            rt.signing_in = Some(cancel);
            rt.sign_in_error = None;
            show(open, cx);
        }
        Err(m) => rt.sign_in_error = Some(m),
    }
    changed(cx)
}

/// Opens a sign-in's page: in the system's sheet on iOS when it has a scheme to close on, else in the browser.
fn show(open: Option<(String, String)>, cx: &mut App) {
    #[cfg(target_os = "ios")]
    if let Some((url, scheme)) = open && !crate::ios_auth::present(&url, &scheme) { cx.open_url(&url) }
    #[cfg(not(target_os = "ios"))]
    if let Some((url, _)) = open { cx.open_url(&url) }
}

/// Adds a way to sign in to the account (Settings › Sync › 登录方式): the same page as signing in, then the service.
pub fn add_sign_in(provider: Provider, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    if let Some((_, c)) = rt.adding.take() { c.store(true, Ordering::SeqCst) }
    let cancel = Arc::new(AtomicBool::new(false));
    let name = provider.id();
    match super::auth::link(provider, rt.home.clone(), rt.http.clone(), token, cancel.clone(), rt.events.clone()) {
        Ok(open) => { rt.adding = Some((name.into(), cancel)); show(open, cx) }
        Err(m) => toast(cx, crate::design::ToastTone::Error, m),
    }
    changed(cx)
}

/// What went wrong with an email code, for `ui::email`: `wrong`, `expired`, `bad_email`, `rate_limited`, or words to show.
fn email_error(e: Error) -> String {
    use fdl_core::remote::cloud::api;
    match e {
        Error::Auth(m) if m == api::EMAIL_CODE_WRONG => "wrong".into(),
        Error::Auth(m) if m == api::EMAIL_CODE_EXPIRED => "expired".into(),
        Error::Other(m) if m.contains("email address") => "bad_email".into(),
        Error::RateLimited { .. } => "rate_limited".into(),
        // the closed beta's sentence alone: the page puts it in the person's language
        Error::Auth(m) => m,
        e => e.to_string(),
    }
}

/// Sends a sign-in code to `email` (`Cloud::email_send`).
pub fn email_send(email: String, cx: &mut App) -> Task<Result<u64, String>> {
    let Some(rt) = the(cx) else { return Task::ready(Err("unavailable".into())) };
    let api = rt.home.api(rt.http.clone(), local::platform());
    cx.background_spawn(async move { api.email_start(email.trim()).map(|s| s.resend_after).map_err(email_error) })
}

/// The code sent to `email` (`Cloud::email_verify`): a session as from Google's page (`Event::SignedIn`),
/// or, with `link`, the address added to the account (`Event::SignIns`, its toast). A wrong or spent code
/// comes back to the dialog, which stays open; anything else closes it, said by the page or a toast.
pub fn email_verify(email: String, code: String, link: bool, cx: &mut App) -> Task<Result<(), String>> {
    let Some(rt) = the(cx) else { return Task::ready(Err("unavailable".into())) };
    let (home, http, tx) = (rt.home.clone(), rt.http.clone(), rt.events.clone());
    let code = local::clean_code(&code);
    let email = email.trim().to_string();
    if !link {
        return cx.background_spawn(async move {
            let user = local::sign_in_email(&home, http, &email, &code, local::platform()).map_err(email_error)?;
            let _ = tx.send(Event::SignedIn(Ok((user, home.token().unwrap_or_default()))));
            Ok(())
        });
    }
    let Some(token) = rt.token.clone() else { return Task::ready(Err(super::ui::page::link_error_text("signed_out"))) };
    if let Some((_, c)) = rt.adding.take() { c.store(true, Ordering::SeqCst) }
    rt.adding = Some(("email".into(), Arc::new(AtomicBool::new(false))));
    cx.background_spawn(async move {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        match api.link(&fdl_core::remote::cloud::api::LinkSignIn::Email { email, code }) {
            Ok(s) => { let _ = tx.send(Event::SignIns(Ok(s))); Ok(()) }
            Err(e) => {
                let m = match e { Error::Auth(m) if m == fdl_core::remote::cloud::api::LINK_IN_USE => "in_use".into(), Error::Auth(m) if m == fdl_core::remote::cloud::api::LINK_HAS_ONE => "has_one".into(), e => email_error(e) };
                let back = matches!(m.as_str(), "wrong" | "expired" | "rate_limited");
                // a code to type again: the row stops waiting quietly; else its toast says why
                let _ = tx.send(Event::SignIns(Err(if back { "cancelled".into() } else { m.clone() })));
                if back { Err(m) } else { Ok(()) }
            }
        }
    })
}

/// Stops waiting for a way to sign in being added.
pub fn cancel_add(cx: &mut App) {
    #[cfg(target_os = "ios")]
    crate::ios_auth::close();
    if let Some(rt) = the(cx) && let Some((_, c)) = rt.adding.take() { c.store(true, Ordering::SeqCst) }
    changed(cx)
}

/// Takes a way to sign in away (never the last: the service refuses, and the page doesn't offer it).
pub fn remove_sign_in(provider: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let provider = provider.to_string();
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-unlink", move |api| Ok(Some(Event::SignIns(api.unlink(&provider).map_err(|e| e.to_string())))));
}

pub fn cancel_sign_in(cx: &mut App) {
    #[cfg(target_os = "ios")]
    crate::ios_auth::close();
    if let Some(rt) = the(cx) && let Some(c) = rt.signing_in.take() { c.store(true, Ordering::SeqCst) }
    changed(cx)
}

/// `everywhere`: every device of the account is signed out first (Settings › Sync, 退出所有设备).
pub fn sign_out(everywhere: bool, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    rt.stop_all();
    rt.states.clear();
    rt.libraries.clear();
    rt.usage = None;
    rt.sign_ins.clear();
    if let Some((_, c)) = rt.adding.take() { c.store(true, Ordering::SeqCst) }
    rt.sessions.clear(); rt.deleted.clear(); rt.export = None;
    rt.e2ee.reset();
    let token = rt.token.take();
    let (home, http) = (rt.home.clone(), rt.http.clone());
    // The keychain and the service off the main thread; the config at once, so the status reads signed out.
    let _ = home.update(|c| { c.user = None; c.expired = false; c.folders.clear(); c.former.clear() });
    runtime::background("cloud-sign-out", move || {
        if everywhere && let Some(t) = token {
            let mut api = home.api(http.clone(), local::platform());
            api.token = Some(t);
            if let Err(e) = api.revoke(None) { runtime::log(&format!("cloud: sign out everywhere: {e}")) }
        }
        if let Err(e) = local::sign_out(&home, http, local::platform()) { runtime::log(&format!("cloud: sign out: {e}")) }
    });
    // A phone's sign-in page has no choice of server: off one's own server it is Quiet's again (its
    // Google and Apple buttons go there), and 使用自己的服务器 connects back.
    if super::sync_first() && rt.home.self_hosted() {
        match local::select(&rt.home.data, None) { Ok(()) => rt.switch(&local::official_base()), Err(e) => runtime::log(&format!("cloud: back to Quiet's service: {e}")) }
    }
    changed(cx)
}

/// End-to-end encryption's actions (`Cloud::e2ee`).
pub fn e2ee(act: super::E2eeAct, cx: &mut App) {
    use super::E2eeAct as A;
    let Some(rt) = the(cx) else { return };
    let Some(w) = rt.e2ee_with() else { return };
    match act {
        A::Allow(id) => rt.e2ee.start(super::e2ee::Start::Allow(id), w),
        A::Answer(yes) => rt.e2ee.answer(yes),
        A::Cancel => rt.e2ee.cancel(),
        A::Retry => rt.e2ee.retry(w),
        A::ShowQr => rt.e2ee.start(super::e2ee::Start::Show, w),
        A::JoinQr(uri) => rt.e2ee.start(super::e2ee::Start::Join(uri), w),
        A::Recover(words) => rt.e2ee.start(super::e2ee::Start::Recover(words), w),
        A::RecoverPassword(pw) => rt.e2ee.start(super::e2ee::Start::Password(pw), w),
        A::Remove(id) => super::e2ee::revoke(w, id),
        A::Ignore(id) => rt.e2ee.ignore(id),
        A::Dismiss => { let home = rt.home.clone(); rt.e2ee.dismiss(&home) }
    }
    changed(cx)
}

/// A new recovery code (导出恢复码, `XXXX-XXXX-…`): made now, off the main thread (a few
/// requests to the service), the one before stops working (no device keeps one, cloud-e2ee.md §6.2).
pub fn new_recovery_code(cx: &mut App) -> Task<Result<String, String>> {
    let Some(rt) = the(cx) else { return Task::ready(Err(String::new())) };
    let (home, http, token) = (rt.home.clone(), rt.http.clone(), rt.token.clone());
    cx.background_spawn(async move {
        let mut api = home.api(http, local::platform());
        api.token = token;
        home.new_recovery_code(&api).map_err(|e| { runtime::log(&format!("cloud: a new recovery code: {e}")); e.to_string() })
    })
}

/// 恢复密码 on, changed or off (§6.4): Argon2id and the account's records off the main thread, then a fresh look.
pub fn set_recovery_password(password: Option<String>, cx: &mut App) -> Task<Result<(), String>> {
    let Some(w) = the(cx).and_then(|rt| rt.e2ee_with()) else { return Task::ready(Err(String::new())) };
    cx.background_spawn(async move {
        let api = w.api();
        w.home.set_recovery_password(&api, password.as_deref()).map_err(|e| { runtime::log(&format!("cloud: the recovery password: {e}")); e.to_string() })?;
        if let Some(l) = super::e2ee::look(&w.home, &api) { let _ = w.tx.send(runtime::Event::E2ee(super::e2ee::News::Look(l))); }
        Ok(())
    })
}

/// A toast in the first window (an error the page can't show itself).
pub fn failed(m: String, cx: &mut App) { toast(cx, crate::design::ToastTone::Error, m) }

/// Signs another device out (a session id from `GET /v1/sessions`); the list is asked for again after.
pub fn revoke_session(id: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    rt.sessions.retain(|s| s.id != id);
    let (home, http, tx, id) = (rt.home.clone(), rt.http.clone(), rt.events.clone(), id.to_string());
    runtime::background("cloud-revoke", move || {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        let _ = tx.send(Event::Revoked(api.revoke(Some(&id)).map(|_| ()).map_err(|e| e.to_string())));
    });
    changed(cx)
}

fn top_path(key: &str, cx: &App) -> Option<PathBuf> { cx.global::<crate::shared_store::SharedStore>().top_path(key) }

pub fn set_folder(key: &str, on: bool, join: Option<String>, cx: &mut App) {
    let path = top_path(key, cx);
    let Some(rt) = the(cx) else { return };
    if on {
        let (Some(path), Some(token)) = (path, rt.token.clone()) else { return };
        // One turn-on at a time: the switch reads on while it runs, so a second click can't make a second library.
        if rt.linking.contains(key) { return }
        if rt.home.other_sync(key) { rt.states.insert(key.into(), SyncState::Attention(Reason::OtherSync)); return changed(cx) }
        rt.states.insert(key.into(), SyncState::Syncing { phase: Phase::FirstUpload, done: 0, total: 0, bytes: None });
        rt.linking.insert(key.into());
        runtime::link(rt.home.clone(), rt.http.clone(), token, key.into(), path, join, rt.events.clone());
    } else {
        if rt.linking.contains(key) { return }
        rt.stop(key);
        let home = rt.home.clone();
        let _ = home.update(|c| { c.unlink(key); });
        let key = key.to_string();
        runtime::background("cloud-off", move || { let _ = local::turn_off(&home, &key); home.set_last_state(&key, &SyncState::Off); });
    }
    changed(cx)
}

/// 和云端那个分开: folder `key` stops syncing with its cloud folder and goes up as a new one (named apart when the
/// cloud has its name), in one go off the main thread so the two steps can't cross.
pub fn separate(key: &str, cx: &mut App) {
    let path = top_path(key, cx);
    let Some(rt) = the(cx) else { return };
    let (Some(path), Some(token)) = (path, rt.token.clone()) else { return };
    if rt.linking.contains(key) || rt.home.load().link(key).is_none() { return }
    rt.stop(key);
    rt.states.insert(key.into(), SyncState::Syncing { phase: Phase::FirstUpload, done: 0, total: 0, bytes: None });
    rt.linking.insert(key.into());
    let (home, http, tx, key) = (rt.home.clone(), rt.http.clone(), rt.events.clone(), key.to_string());
    runtime::background("cloud-separate", move || {
        let _ = local::turn_off(&home, &key);
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Quiet".into());
        let r = local::turn_on(&home, &api, &key, &path, &name, Some(""));
        let _ = tx.send(Event::Linked(key, r));
    });
    changed(cx)
}

/// 合并: folder `key` and cloud folder `library` put together (`local::merge_into`: a snapshot of the folder first,
/// for 撤销), from not syncing or from syncing with another cloud folder, off the main thread in one go.
pub fn merge(key: &str, library: &str, cx: &mut App) {
    let path = top_path(key, cx);
    let Some(rt) = the(cx) else { return };
    let (Some(path), Some(token)) = (path, rt.token.clone()) else { return };
    if rt.linking.contains(key) || rt.home.load().link(key).is_some_and(|l| l.library == library) { return }
    rt.stop(key);
    rt.states.insert(key.into(), SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None });
    rt.linking.insert(key.into());
    let (home, http, tx, key, library) = (rt.home.clone(), rt.http.clone(), rt.events.clone(), key.to_string(), library.to_string());
    runtime::background("cloud-merge", move || {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Quiet".into());
        let r = local::merge_into(&home, &api, &key, &path, &name, &library);
        let _ = tx.send(Event::Merged(key, r));
    });
    changed(cx)
}

/// 撤销合并: the folder back as the snapshot has it, not syncing; what it holds now goes where it can be had back.
pub fn undo_merge(key: &str, path: &Path, shot: &Path, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    rt.stop(key);
    let (home, tx, key, path, shot) = (rt.home.clone(), rt.events.clone(), key.to_string(), path.to_path_buf(), shot.to_path_buf());
    runtime::background("cloud-unmerge", move || {
        let r = local::undo_merge(&home, &key, &path, &shot, crate::guides::put_away);
        if r.is_ok() { home.set_last_state(&key, &SyncState::Off) }
        let _ = tx.send(Event::Unmerged(key, r));
    });
    changed(cx)
}

/// 用云端的: the folder here put away where it can be had back, the cloud's `library` downloaded in its place.
pub fn take_cloud(key: &str, library: &str, cx: &mut App) {
    let Some(path) = top_path(key, cx) else { return };
    if let Err(e) = crate::guides::put_away(&path) { return toast(cx, crate::design::ToastTone::Error, crate::localized_format!("没能把「{}」移走：{}", "Couldn’t move “{}” away: {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), e)) }
    let _ = cx.global::<crate::shared_store::SharedStore>().clone().remove_folder(key);
    if let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) { let _ = h.update(cx, |w, _, cx| w.tops_changed(cx)); }
    download(library, path, cx)
}

pub fn sync_now(key: Option<&str>, cx: &mut App) { if let Some(rt) = the(cx) { rt.sync_now(key) } }
/// Shown paused at once, where the progress was (the sync stops within a second, `Runtime::pause`).
pub fn pause(key: &str, paused: bool, cx: &mut App) {
    if let Some(rt) = the(cx) {
        rt.pause(key, paused);
        if paused && let Some(SyncState::Syncing { done, total, .. }) = rt.states.get(key).cloned() { rt.states.insert(key.into(), SyncState::Paused { done, total }); }
    }
    changed(cx)
}
pub fn saved(file: &Path, cx: &mut App) { if let Some(rt) = the(cx) { rt.saved(file) } }
pub fn watched(file: &Path, cx: &mut App) -> bool { the(cx).is_some_and(|rt| rt.watched(file)) }
pub fn focused(cx: &mut App) { if let Some(rt) = the(cx) { rt.pull_on_focus(); rt.refresh_account(false) } }

/// Brings cloud folder `library` to this computer at `into` in one step: the folder is made and listed in
/// the sidebar at once, linked, and its first sync downloads it (retried like any sync), the sidebar's
/// ring turning meanwhile.
pub fn download(library: &str, into: PathBuf, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    if rt.token.is_none() || rt.joining.iter().any(|(_, l)| l == library) || rt.home.load().folders.iter().any(|l| l.library == library) { return }
    if let Err(e) = std::fs::create_dir_all(&into) { runtime::log(&format!("cloud: {}: {e}", into.display())); return }
    rt.joining.push((into.clone(), library.into()));
    // Added as a folder picked in 添加文件夹 is; linked once it is listed. Deferred: the ask may come
    // from inside the window (the phone's folder list), which can't be updated while it is.
    cx.defer(move |cx| if let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) {
        let _ = h.update(cx, |w, window, cx| w.add_download_folder(&into, window, cx));
    });
    adopt_downloads(cx);
    changed(cx)
}


pub fn remove_from_cloud(key: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(link) = rt.home.load().link(key).cloned() else { return };
    let Some(token) = rt.token.clone() else { return };
    rt.stop(key);
    let (home, http, tx) = (rt.home.clone(), rt.http.clone(), rt.events.clone());
    runtime::background("cloud-remove", move || {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        match api.remove(&link.library) {
            Ok(()) => {
                let _ = local::turn_off(&home, &link.key); let _ = home.update(|c| { c.former.remove(&link.key); }); home.set_last_state(&link.key, &SyncState::Off);
                let _ = tx.send(Event::Folder(link.key.clone(), SyncState::Off));
                let _ = tx.send(Event::RemovedFromCloud(link.key.clone()));
            }
            Err(e) => { let _ = tx.send(Event::Folder(link.key.clone(), local::folder_state(&SyncState::Off, &Err(e)))); }
        }
    });
    rt.refresh_account(true);
    changed(cx)
}

/// 管理空间: where the account's space goes, by folder.
pub fn load_space(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    if rt.space.is_none() { rt.space = Some(SpaceView::default()) }
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-space", |api| Ok(Some(Event::Space(api.space()?))));
    changed(cx)
}

/// 清除历史版本 of a folder in the cloud: only its current files stay.
pub fn clear_history(library: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let id = library.to_string();
    rt.space.get_or_insert_default().busy = Some(id.clone());
    runtime::space_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-clear-history", move |api| api.clear_history(&id));
    changed(cx)
}

/// 清除历史版本 by time or by file (`what`); then the space again as the collection frees it.
pub fn clear_space(library: &str, what: api::ClearHistory, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let id = library.to_string();
    rt.space.get_or_insert_default().busy = Some(id.clone());
    runtime::space_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-clear-history", move |api| api.clear(&id, &what));
    changed(cx)
}

/// How many rows a list shows before 查看全部, and asks at a time after.
pub const FIRST_ROWS: u64 = 8;
pub const PAGE_ROWS: u64 = 50;

/// 云端空间's list of one folder: `list` of `kind`, in `sort` order; `all` once 查看全部 was asked (then
/// another page of it each time, the same query asked again keeping what was there). For a folder on this
/// device, the documents that use each listed file and which of them are here follow, read off the main thread.
pub fn space_list(library: &str, list: api::SpaceList, kind: Option<api::SpaceType>, sort: api::SpaceSort, all: bool, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let v = rt.space.get_or_insert_default();
    let same = v.open.as_ref().is_some_and(|o| o.library == library && o.list == list && o.kind == kind && o.sort == sort);
    // the same list asked again: another page of it when every row is wanted; else from the top
    let offset = if same && all && v.open.as_ref().is_some_and(|o| o.all) { v.open.as_ref().map_or(0, |o| o.items.len() as u64) } else { 0 };
    let limit = if all { PAGE_ROWS } else { FIRST_ROWS };
    let root = rt.home.load().folders.iter().find(|l| l.library == library).map(|l| l.path.clone());
    let keep = if same && offset > 0 { v.open.take() } else { None };
    v.open = Some(SpaceOpen { library: library.into(), list, kind, sort, all, loading: true, root: root.as_ref().map(|p| p.display().to_string()), ..keep.unwrap_or_default() });
    let (home, http, lib, which) = (rt.home.clone(), rt.http.clone(), library.to_string(), library.to_string());
    changed(cx);
    cx.spawn(async move |cx| {
        let got = cx.background_spawn(async move {
            let mut api = home.api(http, local::platform());
            api.token = Some(token);
            let page = api.space_files(&lib, list, kind, sort, offset, limit)?;
            // which documents use them, and which are here: read where the folder is
            let (users, here) = match &root {
                Some(r) => {
                    let paths: Vec<String> = page.items.iter().map(|i| i.path.clone()).collect();
                    let here = paths.iter().filter(|p| r.join(p).is_file()).cloned().collect::<std::collections::BTreeSet<_>>();
                    let users = if list == api::SpaceList::History { Default::default() } else { fdl_core::asset_users::asset_users(r, &paths) };
                    (users, here)
                }
                None => Default::default(),
            };
            Ok::<_, Error>((page, users, here))
        }).await;
        cx.update(|cx| {
            let Some(rt) = the(cx) else { return };
            // answered for the list still open, not one closed or changed meanwhile
            let Some(o) = rt.space.as_mut().and_then(|v| v.open.as_mut()).filter(|o| o.library == which && o.list == list && o.kind == kind && o.sort == sort) else { return };
            match got {
                Ok((page, users, here)) => {
                    if offset == 0 { o.items.clear(); o.users.clear(); o.here.clear(); }
                    o.items.extend(page.items);
                    o.total = page.total;
                    o.users.extend(users);
                    o.here.extend(here);
                    o.loading = false;
                }
                // a service without the lists: the folder says so, once, not as an error
                Err(e) if api::unsupported(&e) => { o.loading = false; o.unsupported = true; crate::logging::write(&format!("cloud: space list: {e}")); }
                Err(e) => { o.loading = false; crate::logging::write(&format!("cloud: space list: {e}")); toast(cx, crate::design::ToastTone::Error, super::ui::error_text(&e)); }
            }
            changed(cx);
        });
    }).detach();
}

/// The open list closed.
pub fn close_space_list(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    if let Some(v) = rt.space.as_mut() { v.open = None }
    changed(cx)
}

/// What this device found unused in folder `key` (its library `library`), for 快速释放.
pub fn note_unused(library: &str, key: &str, files: Vec<(String, u64)>, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let v = rt.space.get_or_insert_default();
    if files.is_empty() { v.unused.remove(library); } else { v.unused.insert(library.into(), (key.into(), files)); }
    changed(cx)
}

/// 从云端删除 a folder of the account that isn't on this device: restorable for 30 days.
pub fn remove_library(library: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let id = library.to_string();
    rt.libraries.retain(|l| l.id != id);
    rt.space.get_or_insert_default().busy = Some(id.clone());
    runtime::space_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-remove", move |api| { api.remove(&id)?; api.space() });
    rt.refresh_account(true);
    changed(cx)
}

/// A file deleted from a folder here, brought back from its last version in the cloud to where it was;
/// it syncs up again. Never over a file that is there.
pub fn restore_file(library: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<()>> {
    let key = the(cx).and_then(|rt| rt.home.load().folders.iter().find(|l| l.library == library).map(|l| (l.key.clone(), l.path.clone())));
    let Some((key, root)) = key else { return Task::ready(Err(anyhow::anyhow!("this folder isn't on this device"))) };
    let versions = history(&key, path, cx);
    let (path, k) = (path.to_string(), key.clone());
    cx.spawn(async move |cx| {
        let v = versions.await?;
        let last = v.into_iter().find(|v| v.sha.is_some()).ok_or_else(|| anyhow::anyhow!("no version of {path} is kept"))?;
        let bytes = cx.update(|cx| version_at(&k, &last.commit, &path, cx)).await?;
        let to = root.join(&path);
        if to.exists() { anyhow::bail!("{path} is there already") }
        if let Some(d) = to.parent() { std::fs::create_dir_all(d)? }
        std::fs::write(&to, bytes)?;
        cx.update(|cx| sync_now(Some(&k), cx));
        Ok(())
    })
}

/// 永久删除 a folder removed from the cloud, not waiting for its 30 days.
pub fn purge_library(library: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let id = library.to_string();
    rt.deleted.retain(|d| d.library.id != id);
    rt.space.get_or_insert_default().busy = Some(id.clone());
    runtime::space_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-purge", move |api| api.purge(&id));
    changed(cx)
}

/// Brings back a library removed from the cloud in the last 30 days; it shows in 云端的其他文件夹 again.
pub fn restore(library: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let id = library.to_string();
    rt.deleted.retain(|d| d.library.id != id);
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-restore", move |api| { api.undelete(&id)?; Ok(Some(Event::Restored(id))) });
    changed(cx)
}

/// Starts an export of every folder in the cloud (with older versions when `history`).
pub fn start_export(history: bool, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let tx = rt.events.clone();
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-export", move |api| {
        let x = api.start_export(history)?;
        let _ = tx.send(Event::Account { token: None, usage: None, sign_ins: None, libraries: None, sessions: None, deleted: None, export: Some(Some(x)) });
        Ok(None)
    });
    changed(cx)
}

/// Opens the latest ready export's one-time link in the browser, which downloads the zip.
pub fn download_export(id: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let id = id.to_string();
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-export-link", move |api| {
        let x = api.export(&id)?;
        Ok(Some(Event::ExportLink(x.url.ok_or_else(|| crate::settings::tr("这份导出已经过期，请重新导出。", "This export has expired; make a new one.").to_string()))))
    });
}

/// Deletes the account and everything in the cloud; this computer signs out, its folders and files stay.
pub fn delete_account(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    let Some(email) = rt.home.load().user.map(|u| u.email) else { return };
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-delete-account", move |api| { api.delete_account(&email)?; Ok(Some(Event::AccountDeleted)) });
}

pub fn moved(key: &str, path: &Path, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let path = path.to_path_buf();
    // Its threads (watching, syncing the old place) go; new ones start at the new place.
    let Some(library) = rt.home.update(|c| c.link_mut(key).map(|l| { l.path = path.clone(); l.library.clone() })).ok().flatten() else { return };
    rt.stop(key);
    rt.reconcile();
    // The library takes the folder's name: the web and a phone name their folder after it, and
    // 「云端的其他文件夹」 lists it so.
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(token) = rt.token.clone() && !name.is_empty() && rt.libraries.iter().find(|l| l.id == library).is_none_or(|l| l.name != name) {
        let home = rt.home.clone();
        runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-rename", move |api| { local::rename_library(&home, api, &library, &name)?; Ok(None) });
        rt.refresh_account(true);
    }
    changed(cx)
}

/// Folders [`twins`] has looked at this run (a cloud folder's key).
#[derive(Default)]
struct Twins(std::collections::HashSet<String>);
impl Global for Twins {}

/// A cloud folder that came down as 「<name> (2)」 beside an unsynced folder 「<name>」 (`super::twins`):
/// once it has synced, if the cloud's has everything the other holds, the other is put away
/// (`guides::put_away`, where it can be had back) and the cloud's takes the name; if not, both
/// stay and a note says which is which, once for what differs. Looked at once a run each.
fn twins(cx: &mut App) {
    let store = cx.global::<crate::shared_store::SharedStore>().clone();
    let Some(rt) = the(cx) else { return };
    if rt.token.is_none() { return }
    let c = rt.home.load();
    let names: std::collections::HashMap<String, String> = rt.libraries.iter().map(|l| (l.id.clone(), l.name.clone())).collect();
    let synced: Vec<Link> = c.folders.iter().filter(|l| matches!(rt.states.get(&l.key), Some(SyncState::Synced { .. }))).cloned().collect();
    let seen = &mut cx.default_global::<Twins>().0;
    let pairs = super::twins::pairs(&c.folders, &synced, &names, seen);
    for (link, base, other) in pairs {
        let (cloud, o, store) = (link.path.clone(), other.clone(), store.clone());
        let task = cx.background_spawn(async move { super::twins::compare(&o, &cloud) });
        cx.spawn(async move |cx| {
            let twin = task.await;
            cx.update(|cx| merge_twin(&link, &base, &other, twin, &store, cx));
        }).detach();
    }
}

fn merge_twin(link: &Link, base: &str, other: &Path, twin: super::twins::Twin, store: &crate::shared_store::SharedStore, cx: &mut App) {
    use super::twins::{Twin, set_told, told};
    let differs = match twin {
        Twin::Same => {
            runtime::log(&format!("cloud: {} holds nothing {} lacks; put away for the cloud's to take its name", other.display(), link.path.display()));
            // Its sync stops while the folders move; `moved` starts it again at the new place.
            if let Some(rt) = the(cx) { rt.stop(&link.key) }
            let other_key = store.folder_of_path(other);
            match crate::guides::put_away(other) {
                Ok(()) => {
                    if let Some(k) = &other_key { let _ = store.remove_folder(k); }
                    let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) else { if let Some(rt) = the(cx) { rt.reconcile() } return };
                    let (key, name) = (link.key.clone(), base.to_string());
                    let _ = h.update(cx, |w, window, cx| { w.tops_changed(cx); w.rename_folder_top(&key, &name, window, cx) });
                    if let Some(rt) = the(cx) { rt.reconcile() }
                    return
                }
                Err(e) => {
                    runtime::log(&format!("cloud: {}: {e}", other.display()));
                    if let Some(rt) = the(cx) { rt.reconcile() }
                    return
                }
            }
        }
        Twin::Differs(d) => d,
    };
    runtime::log(&format!("cloud: {} and {} both kept: {} differ ({})", other.display(), link.path.display(), differs.len(), differs.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
    if told(other, &link.path, &differs) { return }
    set_told(other, &link.path, &differs);
    let cloud_name = link.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let first = differs.first().cloned().unwrap_or_default();
    let title = crate::localized_format!("「{}」和「{}」都保留了", "Kept both “{}” and “{}”", base, cloud_name);
    let what = if differs.len() == 1 { crate::localized_format!("（{}）", " ({})", first) } else { crate::localized_format!("（{} 等，共 {} 项）", " ({} among {} items)", first, differs.len()) };
    let body = crate::localized_format!(
        "「{}」是云端的，在各设备间同步；「{}」只在这台设备上，里面有云端没有的内容{}。需要的内容可以挪进「{}」，再把「{}」移除。",
        "“{}” is the cloud’s, synced across your devices; “{}” is only on this device and holds things the cloud’s doesn’t{}. Move what you need into “{}”, then remove “{}”.",
        cloud_name, base, what, cloud_name, base);
    if let Some(w) = cx.windows().into_iter().find(|w| w.downcast::<crate::app::Workspace>().is_some()) {
        crate::design::toast::show(w, crate::design::Toast::new(crate::design::ToastTone::Info, title).description(body).close_button(), cx);
    }
}

pub fn merge_first(key: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let _ = rt.home.update(|c| if let Some(l) = c.link_mut(key) { l.merge = true });
    rt.states.insert(key.into(), SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None });
    rt.sync_now(Some(key));
    changed(cx)
}

/// Folder `key`'s conflict records read again (`conflict::pending`, which follows files moved
/// outside Quiet), and the files they are on for the sidebar.
fn recount(key: &str, cx: &mut App) {
    let list = top_path(key, cx).map(|root| conflict::pending(&Home::new().data, key, &root)).unwrap_or_default();
    let c = cx.global_mut::<Cloud>();
    if list.is_empty() { c.conflicts.remove(key); } else { c.conflicts.insert(key.into(), list); }
    let tops = cx.global::<crate::shared_store::SharedStore>().shown_tops();
    let files = cx.global::<Cloud>().conflicts.iter().flat_map(|(k, l)| { let root = tops.iter().find(|t| &t.0 == k).map(|t| t.2.clone()); l.iter().filter_map(move |p| root.as_ref().map(|r| r.join(&p.path))) }).collect();
    cx.global_mut::<Cloud>().conflicted = files;
}

pub fn conflicts(key: &str, path: &str) -> Vec<(PathBuf, Conflict)> { conflict::load(&Home::new().data, key, path) }

/// The top-level folder a record file belongs to: `<data>/roots/<key>/conflicts/<id>/<time>.json`.
fn record_key(record: &Path) -> Option<String> { record.parent()?.parent()?.parent()?.file_name()?.to_str().map(str::to_string) }

pub fn resolve(record: &Path, keep: Keep, cx: &mut App) -> anyhow::Result<()> {
    let key = record_key(record).ok_or_else(|| anyhow::anyhow!("not a conflict record: {}", record.display()))?;
    let root = top_path(&key, cx).ok_or_else(|| anyhow::anyhow!("folder {key} isn't open"))?;
    let pick = match keep { Keep::Mine => Pick::Mine, Keep::Theirs => Pick::Theirs, Keep::Both => Pick::Both };
    // The windows' edits first: the pick applies to what is on disk.
    flush_windows(cx);
    // the file gone (deleted or moved away), Theirs and Both bring theirs back
    conflict::settle(&root, record, pick)?;
    recount(&key, cx);
    if let Some(rt) = the(cx) { rt.sync_now(Some(&key)) }
    changed(cx);
    Ok(())
}

fn run_for(key: &str, cx: &mut App) -> anyhow::Result<(runtime::Ctx, String)> {
    let rt = the(cx).ok_or_else(|| anyhow::anyhow!("cloud sync isn't running"))?;
    let ctx = rt.ctx().ok_or_else(|| anyhow::anyhow!("not signed in"))?;
    let lib = rt.home.load().link(key).map(|l| l.library.clone()).ok_or_else(|| anyhow::anyhow!("this folder doesn't sync"))?;
    Ok((ctx, lib))
}

pub fn history(key: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<FileVersion>>> {
    let r = run_for(key, cx);
    let path = path.to_string();
    cx.background_spawn(async move {
        let (ctx, lib) = r?;
        let mut api = ctx.home.api(ctx.http.clone(), local::platform());
        api.token = Some(ctx.token.clone());
        // An encrypted folder's versions are worked out here: the service has no paths to ask about.
        if ctx.home.is_encrypted(&lib) {
            let src = fdl_core::remote::cloud::history::CloudHistory::new(&ctx.run(), api, &lib, None)?;
            return fdl_core::history_ops::Past::versions(&src, &path).map_err(|e| anyhow::anyhow!("{e}"))
        }
        api.history(&lib, &path).map_err(|e| anyhow::anyhow!("{e}"))
    })
}

pub fn version(key: &str, sha: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
    let r = run_for(key, cx);
    let sha = sha.to_string();
    cx.background_spawn(async move {
        let (ctx, lib) = r?;
        ctx_remote(&ctx, &lib).blob(&sha).map_err(|e| anyhow::anyhow!("{e}"))
    })
}

/// A version by its commit and path (large files too, whose pieces the commit's tree names).
pub fn version_at(key: &str, commit: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
    let r = run_for(key, cx);
    let (commit, path) = (commit.to_string(), path.to_string());
    cx.background_spawn(async move {
        let (ctx, lib) = r?;
        let remote = ctx_remote(&ctx, &lib);
        let (_, it) = remote.files(&commit).map_err(|e| anyhow::anyhow!("{e}"))?.into_iter().find(|(p, _)| *p == path).ok_or_else(|| anyhow::anyhow!("{path} isn't in that version"))?;
        remote.blob(&it.sha).map_err(|e: Error| anyhow::anyhow!("{e}"))
    })
}

/// Folder `key`'s history (its cloud history while history-and-sync.md §5 isn't there), for the 版本历史 drawer.
pub fn folder_history(key: &str, root: PathBuf, cx: &mut App) -> Task<anyhow::Result<fdl_core::history_ops::Hist>> {
    let r = run_for(key, cx);
    cx.background_spawn(async move {
        let (ctx, lib) = r?;
        let mut api = ctx.home.api(ctx.http.clone(), local::platform());
        api.token = Some(ctx.token.clone());
        let src = fdl_core::remote::cloud::history::CloudHistory::new(&ctx.run(), api, &lib, Some(root.clone()))?;
        fdl_core::history_ops::Hist::open(Box::new(src), root)
    })
}

/// Where the folders' Git mirrors are kept (history-and-sync.md §6.2), beside the cloud's state; None signed out.
pub fn mirror_place(cx: &mut App) -> Option<fdl_core::mirror::Place> {
    let rt = the(cx)?;
    rt.ctx().map(|c| fdl_core::mirror::place_in(&c.home.dir(), c.home.keychain()))
}

/// The cloud commit folder `key` last synced to (its mirror pushes when this moves).
pub fn synced_commit(key: &str, cx: &mut App) -> Option<String> {
    let rt = the(cx)?;
    fdl_core::remote::engine::State::load(&rt.home.state_dir(key)).ok()?.commit
}

/// Push folder `key`'s mirror now: its cloud history exported, what is new pushed (as `quiet sync mirror --now`).
pub fn mirror_push(key: &str, root: PathBuf, force: bool, cx: &mut App) -> Task<anyhow::Result<fdl_core::mirror::Report>> {
    let r = run_for(key, cx);
    let key = key.to_string();
    cx.background_spawn(async move {
        let (ctx, lib) = r?;
        let place = fdl_core::mirror::place_in(&ctx.home.dir(), ctx.home.keychain());
        let m = place.get(&key).ok_or_else(|| anyhow::anyhow!("no mirror"))?;
        let mut api = ctx.home.api(ctx.http.clone(), local::platform());
        api.token = Some(ctx.token.clone());
        let src = fdl_core::remote::cloud::history::CloudHistory::new(&ctx.run(), api, &lib, Some(root))?;
        // iOS has no `http_for` (its HTTP is NSURLSession's): the app's own client reaches the repository too
        #[cfg(target_os = "ios")]
        let http = { let _ = &m; ctx.http.clone() };
        #[cfg(not(target_os = "ios"))]
        let http = local::http_for(&m.url, None);
        place.run(&key, &src, &*http, force)
    })
}

fn ctx_remote(ctx: &runtime::Ctx, lib: &str) -> fdl_core::remote::cloud::QuietCloud {
    let s = fdl_core::remote::cloud::Session { base: ctx.home.base.clone(), token: ctx.token.clone(), device_id: ctx.device.id.clone(), device_name: ctx.device.name.clone(), app: local::app_header(local::platform()) };
    fdl_core::remote::cloud::QuietCloud::new(ctx.http.clone(), s, lib).with_cache(ctx.home.objects(&ctx.user))
}

/// The keychain has been read (`Event::Boot`): signed in or not is known.
/// Whether the account is known well enough to draw: once the keychain was read, or on iOS at once
/// (the config says who was signed in; see `rebuild`), so the first screen never waits on the keychain.
pub fn ready(cx: &App) -> bool { super::sync_first() || cx.try_global::<Rt>().is_none_or(|r| r.0.device.is_some()) }

pub fn sign_in_error(cx: &App) -> Option<String> { cx.try_global::<Rt>().and_then(|r| r.0.sign_in_error.clone()) }

// ------------------------------------------------------------ a server of one's own (cloud-self-host.md)

fn setup(s: Option<Setup>, cx: &mut App) { if let Some(rt) = the(cx) { rt.setup = s } changed(cx) }

fn setup_failed(m: impl Into<String>) -> Event { Event::Setup(Some(Setup::Failed { message: m.into() })) }

/// Connects to a server of the person's own with its link (or address and key), pasted or from a
/// `quietmd://…connect=` link: pairs off the main thread, then syncs with it from now on.
pub fn connect(text: &str, cx: &mut App) {
    let Some(c) = local::Connection::parse(text) else {
        let message = if super::sync_first() { crate::settings::tr("在已经连接的电脑上打开「设置 › 同步」，点「添加设备」，用相机扫它显示的二维码；或者拷贝连接链接，再点「使用自己的服务器」。", "On a computer that’s already connected, open Settings › Sync, choose Add Device and scan its QR code with the Camera; or copy the connection link, then tap Use Your Own Server.") }
            else { crate::settings::tr("这不是连接链接。请粘贴完整的链接（https://…/pair#…），或者地址和密钥。", "That isn’t a connection link. Paste the whole link (https://…/pair#…), or the address and the key.") };
        return setup(Some(Setup::Failed { message: message.into() }), cx);
    };
    let Some(rt) = the(cx) else { return };
    let (http, tx) = (rt.http_to(&c.base), rt.events.clone());
    rt.setup = Some(Setup::Connecting);
    runtime::background("cloud-connect", move || {
        let home = Home::for_base(&c.base);
        let r = local::connect_in(&home, http, &c, local::platform()).and_then(|_| local::select(&home.data, Some(&c.base)));
        let _ = tx.send(match r { Ok(()) => Event::Connected(c.base.clone()), Err(e) => setup_failed(connect_error(&e)) });
    });
    changed(cx)
}

fn connect_error(e: &Error) -> String {
    match e {
        Error::Auth(_) => crate::settings::tr("密钥或配对码不对：可能已经更换了密钥，或者配对码用过、过期了。在已连接的设备上点「添加设备」拿一个新的。", "The key or code didn’t work: the key may have been replaced, or the code used or expired. Get a new one with Add Device on a connected device.").into(),
        Error::Offline(m) => crate::localized_format!("连不上这台服务器：{}", "Can’t reach the server: {}", m),
        e => e.to_string(),
    }
}

/// Deploys Quiet's sync server to the person's Cloudflare account with `token` (Settings › Sync ›
/// 自己的服务器 › 部署到 Cloudflare), then connects this computer to it; the token is kept for upgrades.
pub fn deploy(token: &str, domain: Option<String>, cx: &mut App) {
    use fdl_core::remote::cloud::deploy::{self, Options, Step};
    let token = token.trim().to_string();
    if token.is_empty() { return }
    let Some(rt) = the(cx) else { return };
    let (http, tx) = (rt.http_to(deploy::API), rt.events.clone());
    let proxy_http = rt.http.clone();
    rt.setup = Some(Setup::Deploying { step: 0, of: Step::ALL.len() });
    let version = env!("CARGO_PKG_VERSION").to_string();
    runtime::background("cloud-deploy", move || {
        let mut o = Options::new(&version);
        o.domain = domain.filter(|d| !d.trim().is_empty());
        let step_tx = tx.clone();
        let step = move |s: Step| { let i = Step::ALL.iter().position(|x| *x == s).unwrap_or(0); let _ = step_tx.send(Event::Setup(Some(Setup::Deploying { step: i, of: Step::ALL.len() }))); };
        let d = match deploy::deploy(&*http, &token, &o, &step) { Ok(d) => d, Err(e) => { runtime::log(&format!("cloud: deploy: {e}")); let _ = tx.send(setup_failed(e.to_string())); return } };
        let home = Home::for_base(&d.connection.base);
        let r = local::connect_in(&home, proxy_http, &d.connection, local::platform()).and_then(|_| local::select(&home.data, Some(&d.connection.base)));
        if let Err(e) = home.set_cloudflare_token(&token) { runtime::log(&format!("cloud: keep the Cloudflare token: {e}")) }
        let _ = home.update(|c| c.worker = Some(d.name.clone()));
        // The key is in the link alone: a connection that fails still leaves it with the person, to connect with later.
        let _ = tx.send(match r { Ok(()) => Event::Connected(d.connection.base.clone()), Err(e) => setup_failed(crate::localized_format!("{}\n服务器已经部署好了，稍后可以在「连接已有的服务器」里用这个链接连接（别给别人）：{}", "{}\nThe server is up; connect to it later under Connect to a server you have, with this link (keep it to yourself): {}", connect_error(&e), d.connection.link())) });
    });
    changed(cx)
}

/// A one-time link and QR code to add another device (添加设备), good for ten minutes.
pub fn pair_device(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-pair", move |api| {
        let p = api.pair_code()?;
        let app_link = local::Connection::parse(&p.link).map(|c| c.app_link()).unwrap_or_else(|| p.link.clone());
        Ok(Some(Event::Setup(Some(Setup::Link { link: p.link, app_link, expires: Some(p.expires), key: false }))))
    });
}

/// A new server key (更换密钥): the old link stops working; devices already connected stay. Shown once.
pub fn rotate_key(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some(token) = rt.token.clone() else { return };
    runtime::account_action(rt.home.clone(), rt.http.clone(), token, rt.events.clone(), "cloud-rotate-key", move |api| {
        let k = api.rotate_key()?;
        let app_link = local::Connection::parse(&k.link).map(|c| c.app_link()).unwrap_or_else(|| k.link.clone());
        Ok(Some(Event::Setup(Some(Setup::Link { link: k.link, app_link, expires: None, key: true }))))
    });
}

/// Brings the server to this version of Quiet with the Cloudflare token kept at deploying (升级服务器).
pub fn upgrade_server(cx: &mut App) {
    use fdl_core::remote::cloud::deploy;
    let Some(rt) = the(cx) else { return };
    let home = rt.home.clone();
    let Some(token) = home.cloudflare_token() else { return toast(cx, crate::design::ToastTone::Error, crate::settings::tr("这台电脑没有保存 Cloudflare 令牌。在部署它的电脑上升级，或者用命令行 quiet sync upgrade-server。", "This computer has no Cloudflare token saved. Upgrade from the computer that deployed it, or with quiet sync upgrade-server.").into()) };
    let Some(name) = deploy::worker_name(&home.base).or_else(|| home.load().worker.clone()) else { return };
    let (http, own, tx) = (rt.http_to(deploy::API), rt.http.clone(), rt.events.clone());
    runtime::background("cloud-upgrade", move || {
        match deploy::upgrade(&*http, &token, None, &name, env!("CARGO_PKG_VERSION")) {
            Ok(()) => {
                // The new version answers within a few seconds.
                for _ in 0..20 {
                    if let Ok(s) = home.api(own.clone(), local::platform()).status() && let Some(info) = s.server && info.version == env!("CARGO_PKG_VERSION") { let _ = tx.send(Event::Server(info)); return }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
            Err(e) => { let _ = tx.send(Event::Failed(e.to_string())); }
        }
    });
}

/// Goes back to Quiet's service (None) or to a server of one's own connected before; each keeps its folders.
pub fn use_server(base: Option<&str>, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    // Quiet's service already: only the setup shown goes.
    if base.is_none() && !rt.home.self_hosted() { return setup(None, cx) }
    if let Err(e) = local::select(&rt.home.data, base) { return toast(cx, crate::design::ToastTone::Error, e.to_string()) }
    let base = base.map(String::from).unwrap_or_else(local::official_base);
    rt.switch(&base);
    rt.setup = None;
    changed(cx)
}

/// 自己的服务器 picked: back to the one connected before, else connecting to or deploying one.
pub fn use_own(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    if rt.home.self_hosted() { return }
    match local::last_own(&rt.home.data).filter(|b| Home::for_base(b).token().is_some()) {
        Some(b) => use_server(Some(&b), cx),
        None => setup(Some(Setup::Choose), cx),
    }
}

/// Cloudflare's token page opened (部署到 Cloudflare): waiting for the token. Whether this computer is in
/// mainland China is looked up meanwhile (Cloudflare's trace), there a domain of one's own being needed.
pub fn await_token(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let (http, tx) = (rt.http_to("https://www.cloudflare.com"), rt.events.clone());
    rt.setup = Some(Setup::Token { china: false });
    runtime::background("cloud-country", move || {
        if fdl_core::remote::cloud::deploy::country_here(&*http).as_deref() == Some("CN") { let _ = tx.send(Event::Setup(Some(Setup::Token { china: true }))); }
    });
    changed(cx)
}

/// A connection link from outside, to ask about (`Setup::Offer`).
pub fn offer(link: String, cx: &mut App) { setup(Some(Setup::Offer { link }), cx) }

/// Closes what the Sync page shows of a setup (a link shown, a failure).
pub fn dismiss_setup(cx: &mut App) { setup(None, cx) }
