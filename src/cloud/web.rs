//! [`super::Cloud`] in the browser (app.quiet.md, cloud-sync.md §12): the
//! page's side of the web client. Sync runs in a Web Worker
//! (`web/sync-worker.js`, the `quiet_web_sync` crate): it keeps the cloud
//! libraries open in this browser (in memory and in OPFS), syncs them and
//! listens for other devices. The page holds the same folders in its own
//! memory (`fdl_core::vfs`), one top-level folder per library (its key the
//! library's id, listed in `folders.json`), and the two trade files:
//!
//! - what the editor writes is noted by the vfs journal and goes to the worker
//!   every 150 ms, with the generation of the file it was made on;
//! - what the worker wrote (another device's edit, a merge, a conflict record)
//!   comes back with its generation and is put in unnoted; the app's own look
//!   every two seconds takes it in as it takes in any outside change.
//!
//! Signing in is app.quiet.md's (its cookie goes with the worker's requests). A server of the
//! person's own (docs/design/cloud-self-host.md §1.3) is connected with its link on Settings › Sync
//! instead: the worker pairs with it, keeps the session token in OPFS beside the copies, and syncs
//! with it across origins; the page's own calls go there with the token too. Nothing goes through
//! quiet.md, and signing out (断开连接) clears the token with the copies.
//! Signed out, the app opens all the same, on the folders only in this browser
//! (`/Local`, kept in OPFS by the worker too; the guides on a first visit), and
//! the sidebar's footer offers to sign in (src/sidebar.rs).

use super::{Cloud, Keep};
use fdl_core::remote::cloud::api::{self, DeletedLibrary, Export, FileVersion, Library, Session, Usage, User};
use fdl_core::remote::cloud::conflict::{self, Conflict, Pick};
use fdl_core::remote::cloud::status::*;
use fdl_core::vfs::{self, PathExt};
use futures::channel::{mpsc, oneshot};
use gpui::{App, BorrowAppContext as _, Task};
use js_sys::{Array, Object, Reflect, Uint8Array};
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// A library open in this browser, as the worker says.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Opened { pub id: String, pub name: String, pub path: PathBuf }

#[derive(Default)]
struct Page {
    user: Option<User>,
    /// 云端空间, once asked for (docs/design/cloud-space.md).
    space: Option<SpaceView>,
    usage: Option<Usage>,
    libraries: Vec<Library>,
    opened: Vec<Opened>,
    /// The libraries the worker has ready to show as folders (`Worker::listed`): not one whose
    /// marker hasn't come yet (the app would make one of its own there).
    listed: Vec<String>,
    states: HashMap<String, SyncState>,
    /// The generation of each file as the worker last sent it.
    vers: HashMap<PathBuf, u64>,
    /// Top-level folders the app has shown: one that leaves it was closed here.
    shown: HashSet<String>,
    next_req: u64,
    waiting: HashMap<u64, oneshot::Sender<Result<JsValue, String>>>,
    /// Files came since the last frame.
    arrived: bool,
    status_changed: bool,
    /// Libraries coming down for the first time (the window opened before them), and whether
    /// the loading layer (`crate::loading`) is up for them.
    fetching: HashSet<String>,
    loading: bool,
    /// A first download under way (`fetching` seen); `loading`: shown with the layer.
    waiting_fetch: bool,
    /// This browser and the account's encrypted folders (the worker's `Unlock`; None: not known yet).
    unlock: Option<Unlock>,
    /// 用恢复码找回 sent to the worker and not answered yet; what the last one said, if it failed.
    recovering: bool,
    recover_error: Option<String>,
    /// The session ended with files here that hadn't reached the cloud: the page asks what to do with them.
    stale: Option<Vec<String>>,
    /// Settings › Sync's account pieces, asked of the service by the page itself (`refresh_account`):
    /// where the account is signed in, folders removed in the last 30 days, the latest export.
    devices: Vec<Session>,
    deleted: Vec<DeletedLibrary>,
    /// The ways to sign in to the account (`GET /v1/me`).
    sign_ins: Vec<api::SignInMethod>,
    export: Option<Export>,
    /// When they were last asked for (ms); an export being packed is asked after every 4 s.
    account_at: f64,
    /// Libraries whose nameless devices have been looked for this visit (`tidy_devices`).
    tidied: HashSet<String>,
    /// A server of the person's own, as the worker said (its address; `info` from its `/v1/status`),
    /// and the session's token there, which the page's own calls carry. None: Quiet's service.
    server: Option<OwnServer>,
    token: Option<String>,
    /// Connecting to one, a link to add a device with, or why that didn't work (Settings › Sync).
    setup: Option<Setup>,
    /// Library folders renamed this visit (from, to): what the journal still names at the old
    /// place (written just before) goes to the worker at the new one (`send_edits`).
    moves: Vec<(PathBuf, PathBuf)>,
    /// Folders renamed by the worker (elsewhere, then followed): the top-level folder's new place,
    /// for the windows (`follow_renames`).
    renamed: Vec<(String, PathBuf)>,
}

/// `p` under `from` is at `to` now.
fn moved_under(p: &Path, from: &Path, to: &Path) -> Option<PathBuf> { p.strip_prefix(from).ok().map(|r| if r.as_os_str().is_empty() { to.to_path_buf() } else { to.join(r) }) }

impl Page {
    /// The libraries open here that are listed as folders.
    fn shown_opened(&self) -> Vec<Opened> { self.opened.iter().filter(|o| self.listed.contains(&o.id)).cloned().collect() }
}

/// This browser as a device in the folders' metadata (`fdl_core::store::device`): the worker's
/// id (made once, kept in OPFS, signing out too) and name, before any folder opens; the page
/// keeps nothing of its own across a reload, and would be a new, nameless device every time.
fn use_device(d: &serde_json::Value) {
    let (Some(id), Some(name)) = (d.get("id").and_then(|v| v.as_str()), d.get("name").and_then(|v| v.as_str())) else { return };
    if id.is_empty() { return }
    let f = fdl_core::store::local_data_dir().join("device.json");
    if vfs::read(&f).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_none_or(|v| v.get("id").and_then(|i| i.as_str()) != Some(id)) {
        if let Some(dir) = f.parent() { let _ = vfs::create_dir_all(dir); }
        let _ = vfs::write(&f, serde_json::to_vec_pretty(&serde_json::json!({ "id": id, "name": name, "platform": "web" })).expect("encodes"));
    }
    fdl_core::store::set_device_name(name);
}

/// A file of the worker's OPFS copy (`quiet/<path>`), read by the page itself.
async fn opfs_read(path: &str) -> Result<Vec<u8>, JsValue> {
    use wasm_bindgen_futures::JsFuture;
    let call = |o: &JsValue, m: &str, args: &[JsValue]| -> Result<js_sys::Promise, JsValue> {
        let f: js_sys::Function = Reflect::get(o, &m.into())?.dyn_into()?;
        Ok(f.apply(o, &args.iter().collect::<Array>())?.unchecked_into())
    };
    let storage = Reflect::get(&Reflect::get(&js_sys::global(), &"navigator".into())?, &"storage".into())?;
    let mut dir = JsFuture::from(call(&storage, "getDirectory", &[])?).await?;
    let parts: Vec<&str> = std::iter::once("quiet").chain(path.split('/').filter(|s| !s.is_empty())).collect();
    let (name, dirs) = parts.split_last().ok_or(JsValue::NULL)?;
    for d in dirs { dir = JsFuture::from(call(&dir, "getDirectoryHandle", &[(*d).into()])?).await?; }
    let file = JsFuture::from(call(&JsFuture::from(call(&dir, "getFileHandle", &[(*name).into()])?).await?, "getFile", &[])?).await?;
    Ok(Uint8Array::new(&JsFuture::from(call(&file, "arrayBuffer", &[])?).await?).to_vec())
}

/// A file the page hasn't read, from the worker's copy (`lazy_url`: where it is there).
pub(crate) async fn read_kept(url: &str) -> Result<Vec<u8>, String> { opfs_read(url).await.map_err(|e| format!("{url}: {e:?}")) }

/// `vfs`'s fetcher here: a picture the worker sent as `lazy` (in OPFS, its url the path it is at
/// there), put in unnoted when shown; never all of them (the page holds only what it showed).
/// The worker may be writing it just then, or not have put it where it went yet (a picture
/// moved before it was shown): asked again a few times before it counts as missing. One the
/// worker has sent meanwhile stays as sent.
fn fetch_lazy(path: PathBuf, url: String) {
    // a guide's picture: put in when assets-late.bin comes (`guide_pictures`)
    if url.starts_with(LATE) { return }
    wasm_bindgen_futures::spawn_local(async move {
        let mut r = opfs_read(&url).await;
        for wait in [150, 400, 1000, 2500] {
            if r.is_ok() || !vfs::lazy(&path) { break }
            sleep(wait).await;
            // Moved meanwhile: from where it is now.
            let url = vfs::lazy_url(&path).unwrap_or_else(|| url.clone());
            r = opfs_read(&url).await;
        }
        match r {
            Ok(b) if vfs::lazy(&path) => { vfs::unjournaled(|| vfs::seed(&path, b)); PAGE.with(|p| p.borrow_mut().arrived = true); }
            Ok(_) => {}
            Err(_) if !vfs::lazy(&path) => {}
            Err(e) => { log::warn!("cloud: {} isn't in this browser's copy: {e:?}", path.display()); vfs::unjournaled(|| { let _ = vfs::remove_file(&path); }); PAGE.with(|p| p.borrow_mut().arrived = true); }
        }
    });
}

async fn sleep(ms: i32) {
    let p = js_sys::Promise::new(&mut |done, _| { if let Some(w) = web_sys::window() { let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms); } });
    let _ = wasm_bindgen_futures::JsFuture::from(p).await;
}

struct Bridge { worker: web_sys::Worker, _on: Closure<dyn FnMut(web_sys::MessageEvent)>, inbox: RefCell<mpsc::UnboundedReceiver<JsValue>> }

thread_local! {
    static SETTINGS_ASKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    static SIGNING_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

/// The worker's directory in the origin's private file system (web/sync-worker.js `ROOT`).
const CLOUD_DIR: &str = "quiet";
/// Where the worker opens libraries (crates/web-sync: `/Cloud/<name>`).
const CLOUD_ROOT: &str = "/Cloud";
/// Folders only in this browser (crates/web-sync `LOCAL`): kept, never synced.
const LOCAL_ROOT: &str = "/Local";

/// The page is the web client (web/cloud.html sets `QUIET_CLOUD`), not the site's demo.
pub fn active() -> bool {
    web_sys::window().and_then(|w| Reflect::get(&w, &"QUIET_CLOUD".into()).ok()).is_some_and(|v| v.is_truthy())
}

fn get(o: &JsValue, k: &str) -> JsValue { Reflect::get(o, &k.into()).unwrap_or(JsValue::UNDEFINED) }
fn set(o: &Object, k: &str, v: &JsValue) { let _ = Reflect::set(o, &k.into(), v); }
fn json<T: serde::de::DeserializeOwned>(v: &JsValue) -> Option<T> { v.as_string().and_then(|s| serde_json::from_str(&s).ok()) }

fn post(t: &str, f: impl FnOnce(&Object)) {
    let o = Object::new();
    set(&o, "t", &t.into());
    f(&o);
    BRIDGE.with(|b| if let Some(b) = b.borrow().as_ref() { let _ = b.worker.post_message(&o); });
}

fn post_transfer(t: &str, f: impl FnOnce(&Object), transfer: &Array) {
    let o = Object::new();
    set(&o, "t", &t.into());
    f(&o);
    BRIDGE.with(|b| if let Some(b) = b.borrow().as_ref() { let _ = b.worker.post_message_with_transfer(&o, transfer); });
}

fn status_text(text: &str) {
    if let Some(el) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("status")) { el.set_text_content(Some(text)); }
}

fn go(url: &str) { if let Some(w) = web_sys::window() { let _ = w.location().set_href(url); } }

/// What the page starts with, once the worker has the libraries ready: whether anything is
/// here to open (cloud libraries or folders of this browser).
pub struct Booted { pub folders: usize, pub signed_in: bool }

/// Starts the worker and waits until the libraries are here (from OPFS, or downloaded):
/// their files are in memory and listed in `folders.json`.
pub async fn boot() -> Result<Booted, String> {
    use futures::StreamExt as _;
    // Before the app first reads its folders (src/web.rs starts it after this).
    fdl_core::top_folders::set_web_listed();
    vfs::set_fetcher(fetch_lazy);
    // web/boot.js starts the worker before the editor downloads (it reads this browser's copies
    // and asks who is signed in meanwhile) and keeps what it says until now; the demo's page doesn't.
    let early = web_sys::window().and_then(|w| Reflect::get(&w, &"quietSync".into()).ok()).filter(|v| v.is_object());
    let (worker, said) = match &early {
        Some(e) => (get(e, "worker").unchecked_into::<web_sys::Worker>(), get(e, "early").unchecked_into::<Array>()),
        None => {
            let opts = web_sys::WorkerOptions::new();
            opts.set_type(web_sys::WorkerType::Module);
            (web_sys::Worker::new_with_options("sync-worker.js", &opts).map_err(|e| format!("{e:?}"))?, Array::new())
        }
    };
    let (tx, rx) = mpsc::unbounded();
    // In the same task as taking over its messages: none comes in between.
    for m in said.iter() { let _ = tx.unbounded_send(m); }
    let on = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
        // When files last came, for tests and debugging (`quietFilesAt`): messages arrive in a background tab too.
        if get(&e.data(), "t").as_string().as_deref() == Some("files") && let Some(w) = web_sys::window() { let _ = Reflect::set(&w, &"quietFilesAt".into(), &js_sys::Date::now().into()); }
        let _ = tx.unbounded_send(e.data());
    });
    worker.set_onmessage(Some(on.as_ref().unchecked_ref()));
    BRIDGE.with(|b| *b.borrow_mut() = Some(Bridge { worker, _on: on, inbox: RefCell::new(rx) }));
    if early.is_none() {
        let library = web_sys::window().and_then(|w| w.location().search().ok()).and_then(|q| web_sys::UrlSearchParams::new_with_str(&q).ok()).and_then(|p| p.get("library"));
        post("hello", |o| set(o, "library", &library.map(JsValue::from).unwrap_or(JsValue::NULL)));
    }
    loop {
        let next = futures::future::poll_fn(|cx| BRIDGE.with(|b| match b.borrow().as_ref() {
            Some(b) => b.inbox.borrow_mut().poll_next_unpin(cx),
            None => std::task::Poll::Ready(None),
        })).await;
        let Some(msg) = next else { return Err("the sync worker stopped".into()) };
        let t = get(&msg, "t").as_string().unwrap_or_default();
        match t.as_str() {
            "ready" => {
                handle(&msg);
                let n = PAGE.with(|p| p.borrow().opened.len()) + local_folders().len();
                return Ok(Booted { folders: n, signed_in: PAGE.with(|p| p.borrow().user.is_some()) });
            }
            "progress" => status_text(&get(&msg, "text").as_string().unwrap_or_default()),
            "fatal" => return Err(get(&msg, "message").as_string().unwrap_or_default()),
            _ => handle(&msg),
        }
    }
}

/// One message from the worker.
fn handle(msg: &JsValue) {
    let t = get(msg, "t").as_string().unwrap_or_default();
    match t.as_str() {
        "files" => {
            let files: Array = get(msg, "files").unchecked_into();
            let mut top = 0u64;
            vfs::unjournaled(|| for f in files.iter() {
                let Some(path) = get(&f, "path").as_string().map(PathBuf::from) else { continue };
                let ver = get(&f, "gen").as_f64().unwrap_or(0.0) as u64;
                top = top.max(ver);
                let bytes = get(&f, "bytes");
                if get(&f, "dir").is_truthy() { let _ = vfs::create_dir_all(&path); }
                // A picture left in OPFS: read from there when shown (what was here goes).
                else if get(&f, "lazy").is_truthy() {
                    let _ = vfs::remove_file(&path);
                    if let Some(d) = path.parent() { let _ = vfs::create_dir_all(d); }
                    vfs::add_lazy(&path, path.to_string_lossy().into_owned());
                }
                else if bytes.is_null() || bytes.is_undefined() {
                    if path.fs_is_dir() { let _ = vfs::remove_dir_all(&path); } else { let _ = vfs::remove_file(&path); }
                } else { vfs::seed(&path, Uint8Array::new(&bytes).to_vec()) }
                PAGE.with(|p| { p.borrow_mut().vers.insert(path, ver); });
            });
            PAGE.with(|p| { let mut p = p.borrow_mut(); p.arrived = true; p.status_changed = true; });
            if top > 0 { post("ack", |o| set(o, "gen", &(top as f64).into())) }
        }
        // A library's folder renamed (here, the worker answering; or elsewhere, followed): the
        // copy here moves too, unnoted (the worker has it there), with what is known of its files.
        "renamed" => {
            let (Some(id), Some(from), Some(to)) = (get(msg, "id").as_string(), get(msg, "from").as_string().map(PathBuf::from), get(msg, "to").as_string().map(PathBuf::from)) else { return };
            follow_rename(&id, &from, &to);
            // Pictures not read yet are read from the new place in OPFS (the worker moved them there).
            for p in vfs::lazy_under(&to) {
                if let Some(at) = vfs::lazy_url(&p).and_then(|u| moved_under(Path::new(&u), &from, &to)) { vfs::add_lazy(&p, at.to_string_lossy().into_owned()) }
            }
            PAGE.with(|p| { let mut p = p.borrow_mut(); p.renamed.push((id, to)); p.status_changed = true; });
        }
        "ready" | "status" => {
            if let Some(d) = json::<serde_json::Value>(&get(msg, "device")) { use_device(&d) }
            PAGE.with(|p| {
                let mut p = p.borrow_mut();
                // Said once, at start (connecting starts the page over).
                if t == "ready" && let Some(v) = json::<serde_json::Value>(&get(msg, "server")) && let Some(base) = v.get("base").and_then(|b| b.as_str()) {
                    p.server = Some(OwnServer { base: base.into(), info: None, cloudflare: false });
                    p.token = v.get("token").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).map(String::from);
                }
                if let Some(u) = json(&get(msg, "user")) { p.user = Some(u) }
                // Opened before asking who is signed in: who was, last time, until the answer.
                else if get(msg, "early").is_truthy() && p.user.is_none() { p.user = cached_user() }
                if let Some(u) = json(&get(msg, "usage")) { p.usage = Some(u) }
                if let Some(l) = json(&get(msg, "libraries")) { p.libraries = l }
                if let Some(s) = json(&get(msg, "states")) { p.states = s }
                if get(msg, "signed_out").is_truthy() { p.user = None }
                let listed = json::<Vec<String>>(&get(msg, "listed")).filter(|l| *l != p.listed);
                let opened = json::<Vec<Opened>>(&get(msg, "opened")).filter(|o| *o != p.opened || t == "ready");
                if listed.is_some() || opened.is_some() {
                    if let Some(l) = listed { p.listed = l }
                    if let Some(o) = opened { p.opened = o }
                    list_folders(&p.shown_opened());
                }
                p.status_changed = true;
            });
            // The service says who is signed in (not the name kept from last time).
            if json::<User>(&get(msg, "user")).is_some() && !get(msg, "signed_out").is_truthy() { drop_guides() }
        }
        "fetching" => {
            let ids: Array = get(msg, "ids").unchecked_into();
            PAGE.with(|p| p.borrow_mut().fetching.extend(ids.iter().filter_map(|i| i.as_string())));
        }
        // How a first download goes, while the worker is busy with it.
        "state" => PAGE.with(|p| {
            let mut p = p.borrow_mut();
            if let (Some(id), Some(s)) = (get(msg, "id").as_string(), json::<SyncState>(&get(msg, "state"))) { p.states.insert(id, s); p.status_changed = true; }
        }),
        // Let in to the account's encrypted folders, or waiting for 允许 (off, or not known: None).
        "e2ee" => PAGE.with(|p| { let mut p = p.borrow_mut(); let u = json::<Unlock>(&get(msg, "unlock")); if p.unlock != u { p.unlock = u; p.status_changed = true; } }),
        "recovered" => PAGE.with(|p| { let mut p = p.borrow_mut(); p.recovering = false; p.recover_error = get(msg, "error").as_string().map(|e| super::ui::e2ee::stopped_text(&e)); p.status_changed = true; }),
        "fetched" => PAGE.with(|p| { let mut p = p.borrow_mut(); if let Some(id) = get(msg, "id").as_string() { p.fetching.remove(&id); } p.status_changed = true; }),
        "res" => {
            let id = get(msg, "id").as_f64().unwrap_or(-1.0) as u64;
            let r = if get(msg, "ok").is_truthy() { Ok(get(msg, "value")) } else { Err(get(msg, "error").as_string().unwrap_or_default()) };
            if let Some(tx) = PAGE.with(|p| p.borrow_mut().waiting.remove(&id)) { let _ = tx.send(r); }
        }
        // The session ended: the folders stay, nothing syncs, the footer offers to sign in again.
        "signed_out" => PAGE.with(|p| { let mut p = p.borrow_mut(); p.user = None; p.status_changed = true; }),
        // The copies here are gone: end the session and go.
        "forgotten" => sign_out_now(),
        "stale" => {
            let files: Vec<String> = Array::from(&get(msg, "files")).iter().filter_map(|f| f.as_string()).collect();
            PAGE.with(|p| p.borrow_mut().stale = Some(files));
        }
        "download" => if let (Some(url), Some(name)) = (get(msg, "url").as_string(), get(msg, "name").as_string()) { save_as(&url, &name) },
        "progress" => {}
        _ => log::warn!("cloud: unknown message {t}"),
    }
}

/// The folders only in this browser (`/Local/<name>`).
fn local_folders() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vfs::read_dir(LOCAL_ROOT).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.fs_is_dir()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// The guides, as a folder of this browser: what a first visit opens on when nothing else is
/// here (signed out, or no cloud folders yet). Their bundle must have come (src/web.rs).
pub fn seed_guides(chinese: bool) -> anyhow::Result<()> {
    let name = fdl_core::guides::folder_name(chinese);
    let root = Path::new(LOCAL_ROOT).join(name);
    for n in [false, true].map(fdl_core::guides::folder_name) { let r = Path::new(LOCAL_ROOT).join(n); if r.fs_exists() && !guides_mark(n).fs_exists() { let _ = vfs::remove_dir_all(&r); } }
    if guides_mark(name).fs_exists() { return Ok(()) }
    crate::guides::initialize(&root, chinese)?;
    // Their pictures come after the first frame (assets-late.bin): meanwhile each is a lazy file of
    // the size it will have, so a guide lays out as it will be and shows them loading.
    let mut waiting = false;
    for (rel, size) in crate::assets::guide_pictures() {
        let p = root.join(rel);
        if !p.fs_exists() { if let Some(d) = p.parent() { let _ = vfs::create_dir_all(d); } vfs::add_lazy_sized(&p, format!("{LATE}{rel}"), *size); waiting = true }
    }
    // The worker keeps them in order: the mark, after every file, says the copy is whole.
    send_edits();
    if waiting { wasm_bindgen_futures::spawn_local(guide_pictures(root, name)) } else { vfs::write(guides_mark(name), b"")?; send_edits(); }
    let opened = PAGE.with(|p| p.borrow().shown_opened());
    list_folders(&opened);
    Ok(())
}

/// The url of a guide's picture not here yet: it comes in assets-late.bin (`guide_pictures`), not
/// from the worker, which is sent it once it is here.
const LATE: &str = "late:";

/// The guides' pictures, put in as they come in assets-late.bin, then the mark that says the copy is
/// whole. Gone meanwhile (signed in): nothing.
async fn guide_pictures(root: PathBuf, name: &'static str) {
    if !crate::web::late_ready().await { return }
    if !root.fs_exists() { return }
    for p in vfs::lazy_under(&root) {
        let Some(rel) = vfs::lazy_url(&p).and_then(|u| u.strip_prefix(LATE).map(str::to_string)) else { continue };
        if let Some(b) = fdl_core::guides::picture(&rel) { let _ = vfs::write(&p, b); }
    }
    PAGE.with(|p| p.borrow_mut().arrived = true);
    send_edits();
    if root.fs_exists() && vfs::write(guides_mark(name), b"").is_ok() { send_edits() }
}

thread_local! { static EDITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// The app is up and what it changes goes to the worker (src/web.rs, after the journal is on):
/// signed in, the guides go.
pub fn editing() {
    EDITING.with(|e| e.set(true));
    if PAGE.with(|p| p.borrow().user.is_some()) { drop_guides() }
}

/// Signed in, the guides (only welcome filler for a first visit) leave this browser: the
/// account's own folders are what it opens on. Removed through the worker, so a reload doesn't
/// bring them back; seeded again only for a visit signed out with nothing here.
fn drop_guides() {
    if !EDITING.with(|e| e.get()) { return }
    let mut gone = false;
    for n in [false, true].map(fdl_core::guides::folder_name) {
        let r = Path::new(LOCAL_ROOT).join(n);
        if r.fs_exists() { let _ = vfs::remove_dir_all(&r); gone = true }
        if guides_mark(n).fs_exists() { let _ = vfs::remove_file(guides_mark(n)); gone = true }
    }
    if gone { let opened = PAGE.with(|p| p.borrow().shown_opened()); list_folders(&opened); }
}

fn guides_mark(name: &str) -> PathBuf { Path::new(LOCAL_ROOT).join(format!(".whole-{name}")) }

/// The guides here without their mark: a first visit closed before the worker had kept them
/// all. They are put in again.
pub fn guides_partial() -> bool {
    [false, true].iter().map(|&zh| fdl_core::guides::folder_name(zh)).any(|n| Path::new(LOCAL_ROOT).join(n).fs_exists() && !guides_mark(n).fs_exists())
}

/// `folders.json` from the libraries open here and the folders of this browser (the app follows it).
fn list_folders(opened: &[Opened]) {
    // A library just made has no files yet to bring its folder: listed without one, it would
    // open as gone from the disk until the next visit.
    for o in opened { if !o.path.fs_exists() { let _ = vfs::create_dir_all(&o.path); } }
    let local = local_folders();
    let list = serde_json::json!({ "v": 1, "folders": opened.iter().map(|o| serde_json::json!({ "key": o.id, "path": o.path, "added": 0 }))
        .chain(local.iter().map(|p| serde_json::json!({ "key": format!("local-{}", p.file_name().unwrap_or_default().to_string_lossy()), "path": p, "added": 0 }))).collect::<Vec<_>>() });
    let f = fdl_core::top_folders::TopFolders::list_file();
    if let Some(d) = f.parent() { let _ = vfs::create_dir_all(d); }
    let _ = vfs::write(&f, serde_json::to_vec_pretty(&list).expect("encodes"));
}

/// What the next visit draws before the editor has downloaded (web/boot.js) and shows until
/// the worker says who is signed in: the sidebar's folders, the account's name.
fn save_shell(folders: Vec<String>, user: Option<&User>) {
    // Signing out: localStorage has just been cleared, and the next visit mustn't take the account's name from it.
    if leaving() { return }
    let shell = serde_json::json!({ "folders": folders, "signin": crate::settings::tr("登录", "Sign in"), "user": user.map(|u| serde_json::json!({ "name": u.name, "email": u.email, "picture": u.picture })) });
    if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) { let _ = s.set_item("quiet.shell", &shell.to_string()); }
}

fn cached_user() -> Option<User> {
    let s = web_sys::window()?.local_storage().ok()??.get_item("quiet.shell").ok()??;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let u = v.get("user")?;
    Some(User { id: String::new(), email: u.get("email")?.as_str()?.into(), name: u.get("name")?.as_str().unwrap_or_default().into(), picture: u.get("picture").and_then(|p| p.as_str()).map(Into::into), plan: String::new() })
}

pub fn init(cx: &mut App) {
    rebuild(cx);
    // A tab put in the background runs its timers about once a minute, and a closed one not at
    // all: what the editor holds goes to the worker (which isn't held back) as the tab goes.
    let app = cx.to_async();
    let away = Closure::<dyn FnMut()>::new(move || {
        app.update(|cx| { flush_windows(cx); send_edits(); crate::web_state::save_now(cx); });
    });
    if let Some(w) = web_sys::window() {
        if let Some(d) = w.document() { let _ = d.add_event_listener_with_callback("visibilitychange", away.as_ref().unchecked_ref()); }
        let _ = w.add_event_listener_with_callback("pagehide", away.as_ref().unchecked_ref());
    }
    away.forget();
}

/// Every frame or so (src/web.rs): the worker's messages in, the editor's writes out.
pub fn pump(cx: &mut App) {
    loop {
        let m = BRIDGE.with(|b| b.borrow().as_ref().and_then(|b| b.inbox.borrow_mut().try_recv().ok()));
        let Some(m) = m else { break };
        handle(&m);
    }
    follow_renames(cx);
    send_edits();
    account_tick();
    notice_closed(cx);
    tidy_devices(cx);
    open_made(cx);
    // Opened to Settings › Sync (`/?settings=sync`): once there is a window to open it in.
    if !SETTINGS_ASKED.get() && let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) {
        SETTINGS_ASKED.set(true);
        // Back from adding a way to sign in (the worker's `/auth/{google,apple}?link=1`): what came of it.
        let linked = query("linked").map(|p| (crate::design::ToastTone::Success, super::ui::page::added_text(&p)))
            .or_else(|| query("link_error").filter(|e| e != "cancelled").map(|e| (crate::design::ToastTone::Error, super::ui::page::link_error_text(&e))));
        if take_settings_wanted() { let _ = h.update(cx, |ws, _, cx| ws.open_settings(crate::settings::Page::Sync, cx)); }
        if let Some((kind, text)) = linked { let _ = h.update(cx, |ws, _, cx| ws.show_toast_with(crate::design::Toast::new(kind, text), cx)); }
        if take_query(SIGNED_OUT_ELSEWHERE) {
            let _ = h.update(cx, |ws, _, cx| ws.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Info, crate::settings::tr("这个浏览器已在别处退出登录", "This browser was signed out elsewhere"))
                .description(crate::settings::tr("这里的副本已清除，云端的文件夹都还在。重新登录就能接着用。", "Its copies here are cleared; your folders are still in the cloud. Sign in again to pick up where you left off.")), cx));
        }
    }
    // The session ended with unsynced files here: sign in again, download them, or clear (src/trash.rs).
    if let Some(files) = PAGE.with(|p| p.borrow_mut().stale.take()) {
        let shown: Vec<String> = files.iter().map(|f| f.trim_start_matches(CLOUD_ROOT).trim_start_matches(LOCAL_ROOT).trim_start_matches('/').to_string()).collect();
        if let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) {
            let _ = h.update(cx, |ws, _, cx| { ws.confirm = Some(crate::app::Confirm::ClearBrowser(shown)); cx.notify() });
        }
    }
    let (arrived, changed) = PAGE.with(|p| { let mut p = p.borrow_mut(); (std::mem::take(&mut p.arrived), std::mem::take(&mut p.status_changed)) });
    if changed { rebuild(cx) }
    // A library's first download: the loading layer while it comes (only over an empty window:
    // other folders here stay in view), then the windows list what came, rather than at their
    // next look, as it fades out.
    let (fetching, waiting, layer, others) = PAGE.with(|p| { let p = p.borrow(); (!p.fetching.is_empty(), p.waiting_fetch, p.loading, p.opened.iter().any(|o| !p.fetching.contains(&o.id))) });
    if fetching && !waiting {
        let layer = !others && local_folders().is_empty();
        PAGE.with(|p| { let mut p = p.borrow_mut(); p.waiting_fetch = true; p.loading = layer; });
        if layer { crate::loading::begin_remote(cx) }
    }
    // …and until the app has taken in the folders that came (it follows `folders.json` every couple of seconds).
    let taken = || { let shown: HashSet<String> = cx.global::<crate::shared_store::SharedStore>().top_keys_dirs().into_iter().map(|(k, _)| k).collect(); PAGE.with(|p| p.borrow().listed.iter().all(|k| shown.contains(k))) };
    if !fetching && waiting && taken() {
        PAGE.with(|p| { let mut p = p.borrow_mut(); p.waiting_fetch = false; p.loading = false; });
        let entries = cx.global::<crate::shared_store::SharedStore>().clone().list();
        if layer { crate::loading::end_remote(cx) }
        for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
            let entries = entries.clone();
            let _ = h.update(cx, |ws, window, cx| ws.loaded(entries, window, cx));
        }
    }
    if arrived { cx.refresh_windows() }
}

/// Devices with neither a name nor a platform in a library's metadata are this browser's own from
/// builds that gave the page a new id at every reload: once a library is in step, each goes
/// (移除已停用的设备: what it still wins becomes this browser's, so no pin or order is lost), and
/// their folders leave the cloud with the next sync.
fn tidy_devices(cx: &mut App) {
    let due: Vec<String> = PAGE.with(|p| { let p = p.borrow(); p.shown_opened().into_iter()
        .filter(|o| !p.tidied.contains(&o.id) && !p.fetching.contains(&o.id) && matches!(p.states.get(&o.id), Some(SyncState::Synced { .. }))).map(|o| o.id).collect() });
    if due.is_empty() { return }
    let shared = cx.global::<crate::shared_store::SharedStore>().clone();
    if shared.loading() { return }
    shared.each(|s| {
        if !due.iter().any(|k| k == s.key()) { return }
        PAGE.with(|p| p.borrow_mut().tidied.insert(s.key().to_string()));
        let me = fdl_core::store::device().id;
        for d in s.devices().into_iter().filter(|d| d.device.id != me && d.device.name.trim().is_empty() && matches!(d.device.platform.as_str(), "" | "unknown")) {
            if let Err(e) = s.retire_device(&d.device.id) { log::warn!("cloud: device {}: {e}", d.device.id) }
        }
    });
}

/// What the editor wrote since the last look, to the worker.
fn send_edits() {
    // The folders and their conflict records; the page's own files (settings, locks) stay here.
    let roots = fdl_core::store::local_data_dir().join("roots");
    let moves = PAGE.with(|p| p.borrow().moves.clone());
    let mut journal: Vec<PathBuf> = vfs::take_journal().into_iter().map(|p| moves.iter().fold(p, |p, (a, b)| moved_under(&p, a, b).unwrap_or(p)))
        .filter(|p| p.starts_with(CLOUD_ROOT) || p.starts_with(LOCAL_ROOT) || p.starts_with(&roots)).collect();
    // What the app still wrote into a library that just left this browser (closed, removed from
    // the cloud) before its folder left the sidebar: dropped here as in the worker, so nothing of
    // it lingers unseen or takes the name when the library comes back.
    let opened: Vec<PathBuf> = PAGE.with(|p| p.borrow().opened.iter().map(|o| o.path.clone()).collect());
    journal.retain(|p| {
        let orphan = p.starts_with(CLOUD_ROOT) && p.as_path() != Path::new(CLOUD_ROOT) && !opened.iter().any(|o| p.starts_with(o));
        if orphan { vfs::unjournaled(|| { let _ = if p.fs_is_dir() { vfs::remove_dir_all(p) } else { vfs::remove_file(p) }; }) }
        !orphan
    });
    // A folder that came (a rename, as the guides are put in) goes with what is in it, the
    // pictures not read here too.
    fn under(d: &Path, out: &mut Vec<PathBuf>) { for e in vfs::read_dir(d).into_iter().flatten().flatten() { let p = e.path(); if p.fs_is_dir() { under(&p, out) } out.push(p) } }
    let mut inner = Vec::new();
    for d in journal.iter().filter(|p| p.fs_is_dir()) { under(d, &mut inner); inner.extend(vfs::lazy_under(d)) }
    journal.extend(inner);
    journal.sort(); journal.dedup();
    if journal.is_empty() { return }
    let edits = Array::new();
    let transfer = Array::new();
    PAGE.with(|p| {
        let p = p.borrow();
        for path in journal {
            let o = Object::new();
            set(&o, "path", &path.to_string_lossy().as_ref().into());
            set(&o, "gen", &(p.vers.get(&path).copied().unwrap_or(0) as f64).into());
            if path.fs_is_dir() { set(&o, "dir", &true.into()); set(&o, "bytes", &Uint8Array::new_with_length(0)); }
            else if let Ok(b) = vfs::read(&path) { let a = Uint8Array::from(&b[..]); transfer.push(&a.buffer()); set(&o, "bytes", &a); }
            // A picture copied or moved before it was shown: the worker takes it from where it
            // has it, and from then on it is read from here. Already here: nothing to send.
            else if let Some(url) = vfs::lazy_url(&path) {
                // a guide's picture still to come: sent once it is here
                if url.starts_with(LATE) { continue }
                let here = path.to_string_lossy().into_owned();
                if url == here { continue }
                set(&o, "from", &url.as_str().into());
                vfs::add_lazy(&path, here);
            }
            else { set(&o, "bytes", &JsValue::NULL); }
            edits.push(&o);
        }
    });
    post_transfer("edits", |o| set(o, "files", &edits), &transfer);
}

/// A top-level folder removed in the app (移除文件夹) is a library closed in this browser. The
/// sidebar's folders changing (one removed from the cloud goes a moment after the worker says so)
/// redo Settings › Sync's list of the folders here.
fn notice_closed(cx: &mut App) {
    let shown: HashSet<String> = cx.global::<crate::shared_store::SharedStore>().top_keys_dirs().into_iter().map(|(k, _)| k).collect();
    let closed: Vec<String> = PAGE.with(|p| {
        let mut p = p.borrow_mut();
        let gone = p.shown.iter().filter(|k| !shown.contains(*k) && p.opened.iter().any(|o| &o.id == *k)).cloned().collect();
        if p.shown != shown { p.status_changed = true }
        p.shown = shown;
        gone
    });
    for id in closed { post("close", |o| set(o, "id", &id.as_str().into())) }
}

/// The status from what the worker said and the sidebar's folders.
fn rebuild(cx: &mut App) {
    let tops = cx.global::<crate::shared_store::SharedStore>().shown_tops();
    let data = fdl_core::store::local_data_dir();
    let mut pending = std::collections::BTreeMap::new();
    let status = PAGE.with(|p| {
        let p = p.borrow();
        // A server of one's own has no account to show (its one user is `Quiet`): the server, by its address.
        let user = p.user.as_ref().map(|u| match &p.server {
            Some(srv) => User { name: crate::settings::tr("自己的服务器", "Your own server").into(), email: super::ui::own::host(&srv.base), picture: None, ..u.clone() },
            None => u.clone(),
        });
        let account = match &user { Some(u) => AccountState::SignedIn { email: u.email.clone(), name: u.name.clone(), picture: u.picture.clone() }, None => AccountState::SignedOut };
        let folders = tops.iter().map(|(key, name, root, _)| {
            let open = p.opened.iter().any(|o| &o.id == key);
            let list = if open { conflict::pending(&data, key, root) } else { vec![] };
            let n = list.len();
            if n > 0 { pending.insert(key.clone(), list); }
            let state = if open { p.states.get(key).cloned().unwrap_or(SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None }) } else { SyncState::Off };
            FolderSync { key: key.clone(), name: name.clone(), library: open.then(|| key.clone()), state, conflicts: n }
        }).collect();
        // An encrypted folder this browser can't open yet has no name to show: the unlock card says why.
        let elsewhere = p.libraries.iter().filter(|l| !p.opened.iter().any(|o| o.id == l.id) && !(l.encrypted() && l.name.is_empty())).cloned().collect();
        save_shell(tops.iter().map(|(_, name, _, _)| name.clone()).collect(), user.as_ref());
        let signed_in = p.user.is_some();
        CloudStatus { account, usage: p.usage, folders, elsewhere, devices: if signed_in { p.devices.clone() } else { vec![] }, sign_ins: if signed_in && p.server.is_none() { p.sign_ins.clone() } else { vec![] },
            deleted: if signed_in { p.deleted.clone() } else { vec![] }, export: if signed_in { p.export.clone() } else { None }, space: if signed_in { p.space.clone() } else { None }, pending: std::mem::take(&mut pending), e2ee: if signed_in { E2ee { recovering: p.recovering, recover_error: p.recover_error.clone(), ..e2ee_status(p.unlock.as_ref(), &p.libraries) } } else { E2ee::default() }, server: p.server.clone(), setup: p.setup.clone(), ..Default::default() }
    });
    let files = status.pending.iter().flat_map(|(k, l)| { let root = tops.iter().find(|t| &t.0 == k).map(|t| t.2.clone()); l.iter().filter_map(move |p| root.as_ref().map(|r| r.join(&p.path))) }).collect();
    cx.update_global::<Cloud, _>(|c, _| c.conflicted = files);
    if cx.global::<Cloud>().status != status { cx.update_global::<Cloud, _>(|c, _| c.status = status); }
}

// ------------------------------------------------------------ Cloud's actions

/// Signing in happens on app.quiet.md's own page.
pub fn sign_in(provider: super::Provider, _: &mut App) { go(&format!("/auth/{}?next=%2F", provider.id())) }
/// Adding a way to sign in too: the worker's page, then back to Settings › Sync (`linked=` or `link_error=`).
pub fn add_sign_in(provider: super::Provider, _: &mut App) { go(&format!("/auth/{}?link=1", provider.id())) }
pub fn cancel_add(_: &mut App) {}
/// Takes a way to sign in away; the account's list comes back from the service.
pub fn remove_sign_in(provider: &str, _: &mut App) {
    let path = format!("/v1/me/sign-ins/{provider}");
    wasm_bindgen_futures::spawn_local(async move {
        match call("DELETE", &path, None).await.and_then(|v| serde_json::from_value::<api::SignIns>(v).map_err(|e| e.to_string())) {
            Ok(s) => PAGE.with(|p| { let mut p = p.borrow_mut(); p.sign_ins = s.sign_ins; p.status_changed = true; }),
            Err(e) => crate::logging::write(&format!("cloud: removing a way to sign in: {e}")),
        }
    });
}
pub fn sign_in_error(_: &App) -> Option<String> { None }
pub fn cancel_sign_in(_: &mut App) {}

/// The copies in this browser go first (a shared computer), then the session; `everywhere`: every
/// other device's session ends before.
pub fn sign_out(everywhere: bool, _: &mut App) {
    wasm_bindgen_futures::spawn_local(async move {
        if everywhere { let _ = call("DELETE", "/v1/sessions", None).await; }
        // A server of one's own (断开连接): its session ends there too; the cookie's ends with `end_session`.
        else if own() { let _ = call("POST", "/v1/auth/logout", None).await; }
        forget_here().await
    });
}
/// Signing out, from the page: the worker stops where it is (it may be in the middle of a sync,
/// whose requests are synchronous: a message would wait for the whole pass, and the click seemed to
/// do nothing); its copies (OPFS `quiet/`) go while the session ends, then the page starts over.
async fn forget_here() {
    if SIGNING_OUT.with(|s| s.replace(true)) { return }
    BRIDGE.with(|b| if let Some(b) = b.borrow_mut().take() { b.worker.terminate() });
    futures::join!(clear_copies(), clear_keys(), end_session());
    go("/");
}

/// This browser's end-to-end keys (IndexedDB `quiet-keys`, web/sync-worker.js) go with its copies. A
/// stopped worker may still hold the database open a moment: deleting waits for it to let go.
async fn clear_keys() {
    let Some(idb) = web_sys::window().and_then(|w| Reflect::get(&w, &"indexedDB".into()).ok()).filter(|v| !v.is_undefined()) else { return };
    let Ok(req) = js_call(&idb, "deleteDatabase", &["quiet-keys".into()]) else { return };
    let (tx, rx) = oneshot::channel::<()>();
    let tx = std::rc::Rc::new(RefCell::new(Some(tx)));
    let done = { let tx = tx.clone(); Closure::<dyn FnMut()>::new(move || { if let Some(t) = tx.borrow_mut().take() { let _ = t.send(()); } }) };
    for ev in ["onsuccess", "onerror"] { let _ = Reflect::set(&req, &ev.into(), done.as_ref()); }
    let _ = futures::future::select(rx, Box::pin(sleep(5000))).await;
    drop(done);
}

/// This browser's copies (OPFS `quiet/`) go, all but its device id (`fdl_core::store::device`): signed
/// in again it is the same device, not one more in every folder's metadata, as a computer stays one
/// across signing out (the worker's own `forget` keeps it too). A stopped worker's open files are let
/// go of a moment later, and a busy one's (signing out mid-download) can take seconds: tried until
/// they go, or the next visit would find a half-cleared copy (its config still listing the library,
/// none of it there) and open on an empty window instead of the guides.
async fn clear_copies() {
    use wasm_bindgen_futures::JsFuture;
    let storage = web_sys::window().and_then(|w| Reflect::get(&w.navigator(), &"storage".into()).ok());
    let root = match storage.and_then(|s| js_call(&s, "getDirectory", &[]).ok()) {
        Some(p) => JsFuture::from(js_sys::Promise::from(p)).await.ok(),
        None => None,
    };
    let Some(root) = root else { return };
    let Ok(p) = js_call(&root, "getDirectoryHandle", &[CLOUD_DIR.into()]) else { return };
    // Never made here (no folder synced): nothing to clear.
    let Ok(dir) = JsFuture::from(js_sys::Promise::from(p)).await else { return };
    let keep = fdl_core::store::local_data_dir().join("device.json").to_string_lossy().trim_start_matches('/').to_string();
    for wait in [0, 50, 150, 300, 600, 1000, 1500, 2000, 3000, 4000] {
        sleep(wait).await;
        match clear_except(dir.clone(), String::new(), &keep).await {
            Ok(()) => break,
            Err(e) => log::warn!("cloud: clearing this browser's copies: {e:?}"),
        }
    }
}

/// `o.m(args…)`.
fn js_call(o: &JsValue, m: &str, args: &[JsValue]) -> Result<JsValue, JsValue> {
    let f: js_sys::Function = Reflect::get(o, &m.into())?.dyn_into()?;
    f.apply(o, &args.iter().collect::<Array>())
}

/// Everything in the OPFS folder `dir` (at `prefix` under `quiet/`) goes but the file at `keep` and the folders on its way.
fn clear_except<'a>(dir: JsValue, prefix: String, keep: &'a str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), JsValue>> + 'a>> {
    Box::pin(async move {
        use wasm_bindgen_futures::JsFuture;
        let names = js_call(&dir, "keys", &[])?;
        let mut all = vec![];
        loop {
            let r = JsFuture::from(js_sys::Promise::from(js_call(&names, "next", &[])?)).await?;
            if Reflect::get(&r, &"done".into())?.is_truthy() { break }
            if let Some(n) = Reflect::get(&r, &"value".into())?.as_string() { all.push(n) }
        }
        for name in all {
            let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if path == keep { continue }
            if keep.starts_with(&format!("{path}/")) && let Ok(sub) = JsFuture::from(js_sys::Promise::from(js_call(&dir, "getDirectoryHandle", &[name.as_str().into()])?)).await {
                clear_except(sub, path, keep).await?;
                continue
            }
            let opts = Object::new();
            set(&opts, "recursive", &true.into());
            match JsFuture::from(js_sys::Promise::from(js_call(&dir, "removeEntry", &[name.as_str().into(), opts.into()])?)).await {
                Err(e) if Reflect::get(&e, &"name".into()).ok().and_then(|n| n.as_string()).as_deref() != Some("NotFoundError") => return Err(e),
                _ => {}
            }
        }
        Ok(())
    })
}

/// What the page keeps in localStorage goes (the account row, the pictures of the sidebar and the
/// window, the settings and the window as left: nothing of the account stays on a shared computer;
/// web/boot.js keeps no more pictures from here on, one being encoded is dropped), then the
/// session. The request says this browser is cleared already (`Quiet-Cleared`), so the site sends
/// no Clear-Site-Data, over which Chrome took 13–16 s.
async fn end_session() {
    let Some(w) = web_sys::window() else { return };
    let _ = Reflect::set(&w, &"quietNoPictures".into(), &true.into());
    if let Ok(Some(s)) = w.local_storage() { let _ = s.clear(); }
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    if let Ok(h) = web_sys::Headers::new() { let _ = h.set("Quiet-Cleared", "1"); init.set_headers(&h); }
    let _ = wasm_bindgen_futures::JsFuture::from(w.fetch_with_str_and_init("/auth/sign-out", &init)).await;
}

/// Whether the page is signing out: nothing more is kept (src/web_state.rs).
pub fn leaving() -> bool { SIGNING_OUT.with(|s| s.get()) }

/// Signs another device out (this browser's own: as signing out here).
pub fn revoke_session(id: &str, _: &mut App) {
    PAGE.with(|p| { let mut p = p.borrow_mut(); p.devices.retain(|d| d.id != id); p.status_changed = true; });
    let path = format!("/v1/sessions/{id}");
    wasm_bindgen_futures::spawn_local(async move {
        let r = call("DELETE", &path, None).await.ok().and_then(|v| serde_json::from_value::<api::Revoked>(v).ok());
        if r.is_some_and(|r| r.current) { return forget_here().await }
        refresh_account();
    });
}

/// A server of the person's own is what this browser syncs with.
fn own() -> bool { PAGE.with(|p| p.borrow().server.is_some()) }

/// The service's `/v1` from the page (the worker's engine has its own, synchronous): the session
/// cookie goes along; to a server of one's own, across origins with the token. The body of a 2xx, or why not.
async fn call(method: &str, path: &str, body: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    use wasm_bindgen_futures::JsFuture;
    let w = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    let h = web_sys::Headers::new().map_err(|e| format!("{e:?}"))?;
    let _ = h.set(api::H_PROTOCOL, &api::PROTOCOL.to_string());
    let _ = h.set(api::H_APP, &fdl_core::remote::cloud::local::app_header("web"));
    let (base, token) = PAGE.with(|p| { let p = p.borrow(); (p.server.as_ref().map(|s| s.base.clone()).unwrap_or_default(), p.token.clone()) });
    if let Some(t) = &token { let _ = h.set("Authorization", &format!("Bearer {t}")); }
    let path = &format!("{base}{path}");
    if let Some(b) = &body { let _ = h.set("Content-Type", "application/json"); init.set_body(&b.to_string().into()); }
    init.set_headers(&h);
    let r: web_sys::Response = JsFuture::from(w.fetch_with_str_and_init(path, &init)).await.map_err(|e| format!("{e:?}"))?.unchecked_into();
    let text = JsFuture::from(r.text().map_err(|e| format!("{e:?}"))?).await.ok().and_then(|t| t.as_string()).unwrap_or_default();
    let v: serde_json::Value = if text.is_empty() { serde_json::Value::Null } else { serde_json::from_str(&text).unwrap_or(serde_json::Value::Null) };
    if r.ok() { Ok(v) } else { Err(v.pointer("/error/message").and_then(|m| m.as_str()).map_or_else(|| format!("HTTP {}", r.status()), str::to_string)) }
}

/// Settings › Sync's account pieces, asked again (signed in only); the worker asks for the
/// account's folders too (云端的其他文件夹: one made or removed on another device shows up).
pub fn refresh_account() {
    if PAGE.with(|p| { let mut p = p.borrow_mut(); if p.user.is_none() { return true } p.account_at = js_sys::Date::now(); false }) { return }
    post("account", |_| {});
    wasm_bindgen_futures::spawn_local(async {
        // A server of one's own: what it runs (the server card) in place of the ways to sign in, which it has none of.
        let about = if own() { "/v1/status" } else { "/v1/me" };
        let (s, d, x, me) = futures::join!(call("GET", "/v1/sessions", None), call("GET", "/v1/libraries?deleted=1", None), call("GET", "/v1/me/export", None), call("GET", about, None));
        PAGE.with(|p| {
            let mut p = p.borrow_mut();
            if let Some(srv) = p.server.as_mut() {
                if let Some(st) = me.as_ref().ok().and_then(|v| serde_json::from_value::<api::Status>(v.clone()).ok()) { srv.info = st.server }
            }
            if p.server.is_none() && let Some(me) = me.ok().and_then(|v| serde_json::from_value::<api::Me>(v).ok()) { p.sign_ins = me.sign_ins }
            if let Some(s) = s.ok().and_then(|v| serde_json::from_value::<api::Sessions>(v).ok()) { p.devices = s.sessions }
            if let Some(d) = d.ok().and_then(|v| serde_json::from_value::<api::DeletedLibraries>(v).ok()) { p.deleted = d.libraries }
            if let Some(x) = x.ok().and_then(|v| serde_json::from_value::<api::Exports>(v).ok()) { p.export = x.exports.into_iter().next() }
            p.status_changed = true;
        });
    });
}
/// Asked for again after a minute, or every 4 s while an export is being packed.
fn account_tick() {
    let due = PAGE.with(|p| { let p = p.borrow(); p.user.is_some() && js_sys::Date::now() - p.account_at > if p.export.as_ref().is_some_and(|x| x.status == "running") { 4_000. } else { 60_000. } });
    if due { refresh_account() }
}

/// Brings back a folder removed from the cloud in the last 30 days; the worker lists it again.
/// 云端空间 as the desktop has it (docs/design/cloud-space.md): asked from the page; this browser has no files
/// of its own to look in, so no pictures, 用在 or unused assets.
pub fn load_space(_: &mut App) {
    PAGE.with(|p| { let mut p = p.borrow_mut(); if p.space.is_none() { p.space = Some(SpaceView::default()); p.status_changed = true; } });
    wasm_bindgen_futures::spawn_local(async { if let Some(s) = call("GET", "/v1/me/space", None).await.ok().and_then(|v| serde_json::from_value::<api::Space>(v).ok()) { took_space(s) } });
}
/// The space as the service says, the open list kept (and asked again: what it lists may have gone).
fn took_space(s: api::Space) {
    let again = PAGE.with(|p| {
        let mut p = p.borrow_mut();
        p.usage = Some(s.usage);
        let was = p.space.take().unwrap_or_default();
        let open = was.open.filter(|o| s.libraries.iter().any(|l| l.id == o.library));
        let again = open.as_ref().filter(|o| !o.unsupported && s.libraries.iter().any(|l| l.id == o.library && l.types.known)).map(|o| (o.library.clone(), o.list, o.kind, o.sort, o.all));
        p.space = Some(SpaceView { space: Some(s), busy: None, open, unused: Default::default() });
        p.status_changed = true;
        again
    });
    if let Some((lib, list, kind, sort, all)) = again { list_space(lib, list, kind, sort, all) }
}
/// Something let go of: the space now, and again as the collection frees it.
fn space_act(library: &str, method: &'static str, path: String, body: Option<serde_json::Value>) {
    PAGE.with(|p| { let mut p = p.borrow_mut(); p.space.get_or_insert_default().busy = Some(library.to_string()); p.status_changed = true; });
    wasm_bindgen_futures::spawn_local(async move {
        match call(method, &path, body).await {
            Ok(v) => if let Ok(s) = serde_json::from_value::<api::Space>(v) { took_space(s) } else if let Some(s) = call("GET", "/v1/me/space", None).await.ok().and_then(|v| serde_json::from_value::<api::Space>(v).ok()) { took_space(s) },
            Err(e) => { warn(&e); if let Some(s) = call("GET", "/v1/me/space", None).await.ok().and_then(|v| serde_json::from_value::<api::Space>(v).ok()) { took_space(s) } }
        }
        for wait in [4_000, 15_000, 45_000] {
            sleep(wait).await;
            if let Some(s) = call("GET", "/v1/me/space", None).await.ok().and_then(|v| serde_json::from_value::<api::Space>(v).ok()) { took_space(s) }
        }
    });
}
fn warn(e: &str) { crate::logging::write(&format!("cloud: {e}")) }
pub fn clear_history(library: &str, _: &mut App) { space_act(library, "POST", format!("/v1/libraries/{library}/history/clear"), None) }
pub fn clear_space(library: &str, what: api::ClearHistory, _: &mut App) {
    let body = (!what.all()).then(|| serde_json::to_value(&what).unwrap_or_default());
    space_act(library, "POST", format!("/v1/libraries/{library}/history/clear"), body)
}
pub fn purge_library(library: &str, _: &mut App) {
    PAGE.with(|p| p.borrow_mut().deleted.retain(|d| d.library.id != library));
    space_act(library, "POST", format!("/v1/libraries/{library}/purge"), None)
}
pub fn remove_library(library: &str, _: &mut App) {
    PAGE.with(|p| p.borrow_mut().libraries.retain(|l| l.id != library));
    space_act(library, "DELETE", format!("/v1/libraries/{library}"), None);
    refresh_account();
}
pub fn space_list(library: &str, list: api::SpaceList, kind: Option<api::SpaceType>, sort: api::SpaceSort, all: bool, _: &mut App) { list_space(library.to_string(), list, kind, sort, all) }
fn list_space(library: String, list: api::SpaceList, kind: Option<api::SpaceType>, sort: api::SpaceSort, all: bool) {
    let offset = PAGE.with(|p| {
        let mut p = p.borrow_mut();
        let v = p.space.get_or_insert_default();
        let same = v.open.as_ref().is_some_and(|o| o.library == library && o.list == list && o.kind == kind && o.sort == sort);
        let offset = if same && all && v.open.as_ref().is_some_and(|o| o.all) { v.open.as_ref().map_or(0, |o| o.items.len() as u64) } else { 0 };
        let keep = if same && offset > 0 { v.open.take() } else { None };
        v.open = Some(SpaceOpen { library: library.clone(), list, kind, sort, all, loading: true, ..keep.unwrap_or_default() });
        p.status_changed = true;
        offset
    });
    let limit = if all { 50 } else { 8 };
    let path = format!("/v1/libraries/{library}/space/files?view={}&type={}&sort={}&offset={offset}&limit={limit}", list.key(), kind.map_or("all", |k| k.key()), sort.key());
    wasm_bindgen_futures::spawn_local(async move {
        let got = call("GET", &path, None).await.and_then(|v| serde_json::from_value::<api::SpaceFiles>(v).map_err(|e| e.to_string()));
        PAGE.with(|p| {
            let mut p = p.borrow_mut();
            let Some(o) = p.space.as_mut().and_then(|v| v.open.as_mut()).filter(|o| o.library == library && o.list == list && o.kind == kind && o.sort == sort) else { return };
            o.loading = false;
            match got {
                Ok(page) => { if offset == 0 { o.items.clear() } o.items.extend(page.items); o.total = page.total; }
                Err(e) => { if e.starts_with("no route") { o.unsupported = true } warn(&e) }
            }
            p.status_changed = true;
        });
    });
}
pub fn close_space_list(_: &mut App) { PAGE.with(|p| { let mut p = p.borrow_mut(); if let Some(v) = p.space.as_mut() { v.open = None } p.status_changed = true; }) }
pub fn note_unused(_: &str, _: &str, _: Vec<(String, u64)>, _: &mut App) {}
pub fn restore_file(_: &str, _: &str, _: &mut App) -> Task<anyhow::Result<()>> { Task::ready(Err(anyhow::anyhow!("restoring a file needs the folder on this device"))) }

pub fn restore(library: &str, _: &mut App) {
    PAGE.with(|p| { let mut p = p.borrow_mut(); p.deleted.retain(|d| d.library.id != library); p.status_changed = true; });
    let path = format!("/v1/libraries/{library}/undelete");
    wasm_bindgen_futures::spawn_local(async move { let _ = call("POST", &path, None).await; post("focus", |_| {}); refresh_account(); });
}
/// Starts an export of every folder in the cloud (with older versions when `history`); the zip's
/// file times in this browser's local time (its minutes east of UTC).
pub fn start_export(history: bool, _: &mut App) {
    let tz_offset = -js_sys::Date::new_0().get_timezone_offset() as i32;
    wasm_bindgen_futures::spawn_local(async move {
        if let Some(x) = call("POST", "/v1/me/export", Some(serde_json::json!({ "history": history, "tz_offset": tz_offset }))).await.ok().and_then(|v| serde_json::from_value::<Export>(v).ok()) {
            PAGE.with(|p| { let mut p = p.borrow_mut(); p.export = Some(x); p.account_at = js_sys::Date::now(); p.status_changed = true; });
        }
    });
}
/// A ready export's one-time link: the browser downloads the zip.
pub fn download_export(id: &str, _: &mut App) {
    let path = format!("/v1/me/export/{id}");
    wasm_bindgen_futures::spawn_local(async move {
        // Named by the day it was made here, not in UTC.
        if let Some(x) = call("GET", &path, None).await.ok().and_then(|v| serde_json::from_value::<Export>(v).ok()) && let Some(url) = &x.url {
            let d = js_sys::Date::new(&(x.created as f64).into());
            go(&format!("{url}?day={:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date()));
        }
        refresh_account();
    });
}
/// Deletes the account through the site's own form (it wants a recent sign-in, and asks for one
/// again otherwise), which signs out and clears this browser.
pub fn delete_account(cx: &mut App) {
    let AccountState::SignedIn { email, .. } = &cx.global::<Cloud>().status.account else { return };
    let Some(d) = web_sys::window().and_then(|w| w.document()) else { return };
    let (Ok(f), Ok(i)) = (d.create_element("form"), d.create_element("input")) else { return };
    let _ = f.set_attribute("method", "post");
    let _ = f.set_attribute("action", "/settings/account/delete");
    let _ = i.set_attribute("type", "hidden");
    let _ = i.set_attribute("name", "confirm");
    let _ = i.set_attribute("value", email);
    let _ = f.append_child(&i);
    if let Some(b) = d.body() { let _ = b.append_child(&f); }
    if let Ok(submit) = Reflect::get(&f, &"submit".into()) && let Ok(s) = submit.dyn_into::<js_sys::Function>() { let _ = s.call0(&f); }
}

/// The page was opened to Settings › Sync (`/?settings=sync`: where the account page's old address
/// and the site's links go): once, then the address is just `/` again.
pub fn take_settings_wanted() -> bool { take_query(("settings", "sync")) }

/// Where the page goes when the service ended its session (`sign_out_now`): it says so once there.
const SIGNED_OUT_ELSEWHERE: (&str, &str) = ("signed-out", "elsewhere");

/// The value of `key` in the page's address, if any (left there).
fn query(key: &str) -> Option<String> {
    web_sys::window()?.location().search().ok().and_then(|q| web_sys::UrlSearchParams::new_with_str(&q).ok()).and_then(|p| p.get(key))
}

/// The page was opened with `key=value`: once, then the address is just `/` again.
fn take_query((key, value): (&str, &str)) -> bool {
    let Some(w) = web_sys::window() else { return false };
    let wanted = w.location().search().ok().and_then(|q| web_sys::UrlSearchParams::new_with_str(&q).ok()).and_then(|p| p.get(key)).is_some_and(|v| v == value);
    if wanted && let Ok(h) = Reflect::get(&w, &"history".into()) && let Ok(f) = Reflect::get(&h, &"replaceState".into()) && let Ok(f) = f.dyn_into::<js_sys::Function>() { let _ = f.call3(&h, &JsValue::NULL, &"".into(), &"/".into()); }
    wanted
}

/// The worker's zip of what didn't reach the cloud, saved by the browser.
pub fn export_unsynced() { post("export_unsynced", |_| {}) }

fn save_as(url: &str, name: &str) {
    let Some(d) = web_sys::window().and_then(|w| w.document()) else { return };
    let Ok(a) = d.create_element("a") else { return };
    let _ = a.set_attribute("href", url);
    let _ = a.set_attribute("download", name);
    if let Ok(click) = Reflect::get(&a, &"click".into()) && let Ok(f) = click.dyn_into::<js_sys::Function>() { let _ = f.call0(&a); }
}

/// The worker has cleared its copies (the service ended the session: signed out on another device,
/// run out, the account deleted): the rest goes, then the page starts over signed out and says why.
fn sign_out_now() {
    SIGNING_OUT.with(|s| s.set(true));
    wasm_bindgen_futures::spawn_local(async { end_session().await; go(&format!("/?{}={}", SIGNED_OUT_ELSEWHERE.0, SIGNED_OUT_ELSEWHERE.1)) });
}

/// Off: the library closes in this browser (it stays in the cloud and on other computers).
/// The web has no folders of its own to send up again.
pub fn separate(_: &str, _: &mut App) {}
pub fn set_folder(key: &str, on: bool, _join: Option<String>, _: &mut App) { if !on { post("close", |o| set(o, "id", &key.into())) } }
pub fn sync_now(key: Option<&str>, _: &mut App) { post("now", |o| set(o, "id", &key.map(JsValue::from).unwrap_or(JsValue::NULL))) }
pub fn pause(_: &str, _: bool, _: &mut App) {}
thread_local! {
    /// A folder just made here (`new_folder`), to open once the sidebar lists it; why making one failed.
    static WANT_OPEN: RefCell<Option<String>> = const { RefCell::new(None) };
    static MAKE_FAILED: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

/// 新建文件夹 (the web's 添加文件夹): signed in, a folder in the cloud, made through the service and
/// opened here by the worker; signed out, a folder of this browser. The window opens it once listed.
pub fn new_folder(name: &str) {
    let name: String = name.trim().chars().map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c }).collect();
    let name = if name.is_empty() || name.starts_with('.') { crate::settings::tr("未命名文件夹", "Untitled folder").to_string() } else { name };
    if PAGE.with(|p| p.borrow().user.is_none()) {
        let taken = |n: &str| Path::new(LOCAL_ROOT).join(n).fs_exists();
        let name = if taken(&name) { (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap_or_default() } else { name };
        if let Err(e) = vfs::create_dir_all(Path::new(LOCAL_ROOT).join(&name)) { MAKE_FAILED.with(|f| *f.borrow_mut() = Some((made_failed(), e.to_string()))); return }
        send_edits();
        list_folders(&PAGE.with(|p| p.borrow().opened.clone()));
        WANT_OPEN.with(|w| *w.borrow_mut() = Some(format!("local-{name}")));
        return;
    }
    wasm_bindgen_futures::spawn_local(async move {
        let made = call("POST", "/v1/libraries", Some(serde_json::json!({ "name": name, "format": api::FORMAT }))).await
            .and_then(|v| serde_json::from_value::<Library>(v).map_err(|e| e.to_string()));
        match made {
            Ok(lib) => {
                WANT_OPEN.with(|w| *w.borrow_mut() = Some(lib.id.clone()));
                post("open", |o| { set(o, "library", &lib.id.as_str().into()); set(o, "made", &serde_json::to_string(&lib).expect("encodes").into()); });
            }
            Err(e) => MAKE_FAILED.with(|f| *f.borrow_mut() = Some((made_failed(), e))),
        }
    });
}

fn made_failed() -> String { crate::settings::tr("新建文件夹失败", "Couldn’t create the folder").to_string() }

/// The folder `new_folder` made opens once the sidebar has it; a failure (of that, or of another action here) is said.
fn open_made(cx: &mut App) {
    let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) else { return };
    if let Some((title, e)) = MAKE_FAILED.with(|f| f.borrow_mut().take()) {
        let _ = h.update(cx, |ws, _, cx| ws.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Error, title).description(e), cx));
    }
    let Some(key) = WANT_OPEN.with(|w| w.borrow().clone()) else { return };
    if !cx.global::<crate::shared_store::SharedStore>().shown_tops().iter().any(|t| t.0 == key) { return }
    WANT_OPEN.with(|w| w.borrow_mut().take());
    let _ = h.update(cx, |ws, window, cx| { ws.open_folder(&crate::shared_store::top_row(&key), window, cx); });
}

/// A library from the cloud opens in this browser (no place to pick: it lives here).
pub fn download(library: &str, _into: PathBuf, _: &mut App) { post("open", |o| set(o, "library", &library.into())) }
/// The worker removes it and lists the account's folders again; 最近从云端删除 is asked again here.
pub fn remove_from_cloud(key: &str, cx: &mut App) { let t = request("remove", &[key]); cx.spawn(async move |_| { let _ = t.await; refresh_account(); }).detach(); }
pub fn merge_first(_: &str, _: &mut App) {}
/// The app renamed library `key`'s folder (`TopFolders::rename`, unnoted): the worker moves its
/// copy and tells the service the name; meanwhile what the journal names at the old place goes
/// to the new one.
pub fn moved(key: &str, path: &std::path::Path, _: &mut App) {
    let Some(from) = PAGE.with(|p| p.borrow().opened.iter().find(|o| o.id == key).map(|o| o.path.clone())) else { return };
    if from == path { return }
    follow_rename(key, &from, path);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    post("rename", |o| { set(o, "id", &key.into()); set(o, "to", &path.to_string_lossy().as_ref().into()); set(o, "name", &name.as_str().into()); });
}

/// Library `id`'s folder is at `to` now, not `from`: moved here if it isn't yet, and listed there.
fn follow_rename(id: &str, from: &Path, to: &Path) {
    if from == to { return }
    if from.fs_exists() && !to.fs_exists() { let _ = vfs::unjournaled(|| vfs::rename(from, to)); }
    PAGE.with(|p| {
        let mut p = p.borrow_mut();
        if !p.moves.iter().any(|(a, b)| a == from && b == to) { p.moves.push((from.to_path_buf(), to.to_path_buf())) }
        let ks: Vec<PathBuf> = p.vers.keys().filter(|k| k.starts_with(from)).cloned().collect();
        for k in ks { if let (Some(v), Some(n)) = (p.vers.remove(&k), moved_under(&k, from, to)) { p.vers.insert(n, v); } }
        let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(o) = p.opened.iter_mut().find(|o| o.id == id) { o.path = to.to_path_buf(); o.name = name }
        list_folders(&p.shown_opened());
    });
}

/// Folders the worker renamed (followed from elsewhere): the top-level folder takes its new place
/// in every window, as one renamed here does.
fn follow_renames(cx: &mut App) {
    let moved = PAGE.with(|p| std::mem::take(&mut p.borrow_mut().renamed));
    for (key, to) in moved {
        let store = cx.global::<crate::shared_store::SharedStore>().clone();
        if store.top_path(&key).is_none_or(|p| p == to) { continue }
        store.moved_elsewhere(&key, &to);
        for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) { let _ = h.update(cx, |w, _, cx| w.top_renamed(&key, cx)); }
    }
}
/// The web client's worker pushes on its own clock.
pub fn saved(_: &Path, _: &mut App) {}
pub fn watched(_: &Path, _: &mut App) -> bool { false }
pub fn focused(_: &mut App) { post("focus", |_| {}); refresh_account() }

pub fn conflicts(key: &str, path: &str) -> Vec<(PathBuf, Conflict)> { conflict::load(&fdl_core::store::local_data_dir(), key, path) }

/// The pick applies to the page's file; both the file and the record's removal go to the worker as edits.
pub fn resolve(record: &Path, keep: Keep, cx: &mut App) -> anyhow::Result<()> {
    let key = record.parent().and_then(|p| p.parent()).and_then(|p| p.parent()).and_then(|p| p.file_name()).and_then(|n| n.to_str()).map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("not a conflict record: {}", record.display()))?;
    let root = cx.global::<crate::shared_store::SharedStore>().top_path(&key).ok_or_else(|| anyhow::anyhow!("folder {key} isn't open"))?;
    let pick = match keep { Keep::Mine => Pick::Mine, Keep::Theirs => Pick::Theirs, Keep::Both => Pick::Both };
    flush_windows(cx);
    // the file gone (deleted or moved away), Theirs and Both bring theirs back
    conflict::settle(&root, record, pick)?;
    send_edits();
    sync_now(Some(&key), cx);
    PAGE.with(|p| p.borrow_mut().status_changed = true);
    rebuild(cx);
    Ok(())
}

/// Every window saves what it holds (the pick applies to what is written).
fn flush_windows(cx: &mut App) {
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
        let _ = h.update(cx, |w, _, cx| if !w.store.file_task_busy() && !w.tree_writes_pending() { w.flush(cx); });
    }
}

/// Asks the worker; the answer is its `value`.
fn request(op: &str, args: &[&str]) -> oneshot::Receiver<Result<JsValue, String>> {
    let (tx, rx) = oneshot::channel();
    let id = PAGE.with(|p| { let mut p = p.borrow_mut(); p.next_req += 1; let id = p.next_req; p.waiting.insert(id, tx); id });
    let a = Array::new();
    for s in args { a.push(&(*s).into()); }
    post("req", |o| { set(o, "id", &(id as f64).into()); set(o, "op", &op.into()); set(o, "args", &a); });
    rx
}

fn answer(r: Result<Result<JsValue, String>, oneshot::Canceled>) -> anyhow::Result<JsValue> {
    r.map_err(|_| anyhow::anyhow!("the sync worker stopped"))?.map_err(|e| anyhow::anyhow!("{e}"))
}

fn library_of(key: &str) -> anyhow::Result<String> {
    PAGE.with(|p| p.borrow().opened.iter().find(|o| o.id == key).map(|o| o.id.clone())).ok_or_else(|| anyhow::anyhow!("this folder doesn't sync"))
}

pub fn history(key: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<FileVersion>>> {
    let rx = library_of(key).map(|lib| request("history", &[&lib, path]));
    cx.spawn(async move |_| {
        let v = answer(rx?.await)?;
        #[derive(Deserialize)] struct H { versions: Vec<FileVersion> }
        Ok(json::<H>(&v).ok_or_else(|| anyhow::anyhow!("bad answer"))?.versions)
    })
}

pub fn version(key: &str, sha: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
    let rx = library_of(key).map(|lib| request("version", &[&lib, sha]));
    cx.spawn(async move |_| Ok(Uint8Array::new(&answer(rx?.await)?).to_vec()))
}

pub fn version_at(key: &str, commit: &str, path: &str, cx: &mut App) -> Task<anyhow::Result<Vec<u8>>> {
    let rx = library_of(key).map(|lib| request("version_at", &[&lib, commit, path]));
    cx.spawn(async move |_| Ok(Uint8Array::new(&answer(rx?.await)?).to_vec()))
}


// ---- a server of one's own (docs/design/cloud-self-host.md §1.3): connected with its link on Settings ›
// Sync (signed out of Quiet's service); the worker pairs, keeps the token in OPFS and the page starts
// over on the server. One at a time, as on a computer: to go back, 断开连接 (the copies and the token
// go) and sign in. No deploying from here (Cloudflare's API takes no calls from a web page).

fn set_setup(s: Option<Setup>) { PAGE.with(|p| { let mut p = p.borrow_mut(); p.setup = s; p.status_changed = true; }) }

fn own_failed(message: impl Into<String>) { set_setup(Some(Setup::Failed { message: message.into() })) }

/// 自己的服务器 picked: its link is asked for.
pub fn use_own(_cx: &mut App) { if !own() { set_setup(Some(Setup::Choose)) } }
/// Quiet 账号 picked (only offered while none is connected): back to signing in.
pub fn use_server(_base: Option<&str>, _cx: &mut App) { set_setup(None) }

/// Connects to a server of the person's own with a connection link (or address and key), pasted: the
/// worker pairs (across origins, nothing through quiet.md), then the page starts over on it, at
/// Settings › Sync, where its folders come down.
pub fn connect(text: &str, _cx: &mut App) {
    use fdl_core::remote::cloud::local::Connection;
    let Some(c) = Connection::parse(text) else {
        // the server's address alone: what's missing and where to get it
        if let Some(base) = Connection::address_only(text) { return set_setup(Some(Setup::Address { base, cloudflare: false })) }
        return own_failed(super::ui::own::not_a_link());
    };
    if PAGE.with(|p| p.borrow().user.is_some()) {
        return own_failed(crate::settings::tr("先退出 Quiet 账号，再连接自己的服务器。", "Sign out of your Quiet account first, then connect to your own server."));
    }
    set_setup(Some(Setup::Connecting));
    let host = super::ui::own::host(&c.base);
    let rx = request("connect", &[&c.link()]);
    wasm_bindgen_futures::spawn_local(async move {
        match rx.await {
            Ok(Ok(_)) => { send_edits(); go("/?settings=sync") }
            Ok(Err(e)) => own_failed(connect_error(&e, &host)),
            Err(_) => own_failed("the sync worker stopped"),
        }
    });
}

/// Why connecting didn't work, from the worker's `{kind, message}`.
fn connect_error(e: &str, host: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(e).unwrap_or_default();
    let message = v.get("message").and_then(|m| m.as_str()).unwrap_or(e).to_string();
    match v.get("kind").and_then(|k| k.as_str()) {
        Some("auth") => crate::settings::tr("密钥或配对码不对：可能已经更换了密钥，或者配对码用过、过期了。在已连接的设备上点「添加设备」拿一个新的。", "The key or code didn’t work: the key may have been replaced, or the code used or expired. Get a new one with Add Device on a connected device.").into(),
        // A network error, or the server's CORS not letting this page in (the browser says no more).
        Some("offline") => {
            let m = crate::localized_format!("连不上 {}。检查地址是否正确；如果服务器设置了 ALLOWED_ORIGINS，要把 https://app.quiet.md 加进去。", "Can’t reach {}. Check the address; if the server sets ALLOWED_ORIGINS, it needs to include https://app.quiet.md.", host);
            if host.ends_with(".workers.dev") { format!("{m}{}", crate::settings::tr("workers.dev 的地址在部分地区（比如中国大陆）连接不稳定，可以给服务器绑一个自己的域名。", " workers.dev addresses are unreliable in some regions (such as mainland China); a domain of your own for the server helps.")) } else { m }
        }
        Some("signed_in") => crate::settings::tr("先退出 Quiet 账号，再连接自己的服务器。", "Sign out of your Quiet account first, then connect to your own server.").into(),
        _ => message,
    }
}

/// A connection link from outside, asked about (`Setup::Offer`).
pub fn offer(link: String, _cx: &mut App) { set_setup(Some(Setup::Offer { link })) }

/// A one-time link (and its QR code) to add another device (添加设备), good for ten minutes.
pub fn pair_device(_cx: &mut App) {
    wasm_bindgen_futures::spawn_local(async {
        match call("POST", "/v1/pair", None).await.and_then(|v| serde_json::from_value::<api::PairCode>(v).map_err(|e| e.to_string())) {
            Ok(p) => set_setup(Some(Setup::Link { app_link: app_link(&p.link), link: p.link, expires: Some(p.expires), key: false })),
            Err(e) => toast_failed(crate::settings::tr("没能生成配对链接", "Couldn’t make a link"), e),
        }
    });
}

/// A new server key (更换密钥): the old link stops working; devices already connected stay. Shown once.
pub fn rotate_key(_cx: &mut App) {
    wasm_bindgen_futures::spawn_local(async {
        match call("POST", "/v1/selfhost/key", None).await.and_then(|v| serde_json::from_value::<api::NewKey>(v).map_err(|e| e.to_string())) {
            Ok(k) => set_setup(Some(Setup::Link { app_link: app_link(&k.link), link: k.link, expires: None, key: true })),
            Err(e) => toast_failed(crate::settings::tr("没能更换密钥", "Couldn’t change the key"), e),
        }
    });
}

/// The `quietmd://` link a phone's camera opens Quiet with.
fn app_link(link: &str) -> String { fdl_core::remote::cloud::local::Connection::parse(link).map(|c| c.app_link()).unwrap_or_else(|| link.to_string()) }

fn toast_failed(title: &str, e: String) { MAKE_FAILED.with(|f| *f.borrow_mut() = Some((title.to_string(), e))) }

/// Closes what the Sync page shows of a setup (a link shown, a failure).
pub fn dismiss_setup(_cx: &mut App) { set_setup(None) }

/// Deploying and finding a key again with Cloudflare are the app's (Cloudflare's API takes no calls from a web page).
pub fn await_token(_recover: Option<String>, _cx: &mut App) {}
pub fn recover(_token: Option<&str>, _base: &str, _cx: &mut App) {}
/// A browser holds one server at a time and nothing of one it left: what's needed to connect to it.
pub fn reconnect(base: &str, _cx: &mut App) { set_setup(Some(Setup::Address { base: base.to_string(), cloudflare: false })) }
/// What the worker says of this browser and the account's keys (`quiet_web_sync::core::Unlock`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Unlock {
    Off, NeedsApp, Ready, Asking { pairing: String, digits: Option<String> },
    /// The request stopped (the other device said no, it ran out, the service didn't answer): said
    /// at once with 再试一次; the worker asks again by itself a little later.
    Error { #[serde(default)] message: String },
}

/// 设置 › 同步's end-to-end encryption, from the worker's word (cloud-e2ee.md §9.3): let in, waiting for
/// 允许 on a device with the keys (its request, for a phone to scan; the digits once it answered),
/// or waiting for the account's first device. The browser answers the digits by itself: they're
/// compared, and 允许 tapped, on the device with the keys.
fn e2ee_status(u: Option<&Unlock>, libraries: &[Library]) -> E2ee {
    use fdl_core::remote::cloud::status::Pairing;
    let encrypted = libraries.iter().filter(|l| l.encrypted()).map(|l| l.id.clone()).collect();
    match u {
        None | Some(Unlock::Off) => E2ee::default(),
        Some(Unlock::Ready) => E2ee { on: true, encrypted, ..Default::default() },
        Some(Unlock::NeedsApp) => E2ee { on: true, waiting: true, needs_app: true, encrypted, ..Default::default() },
        Some(Unlock::Asking { pairing, digits }) => E2ee { on: true, waiting: true, encrypted, request: Some(pairing.clone()), pairing: Some(Pairing::Asking { digits: digits.clone() }), ..Default::default() },
        Some(Unlock::Error { message }) => E2ee { on: true, waiting: true, encrypted, pairing: Some(Pairing::Stopped(super::ui::e2ee::stopped_text(message))), ..Default::default() },
    }
}

/// The browser asks by itself, and asks again when a request ends: the page looks again now
/// (再试一次), or lets it in by the recovery code.
pub fn e2ee(act: super::E2eeAct, _cx: &mut App) {
    let password = matches!(act, super::E2eeAct::RecoverPassword(_));
    match act {
        super::E2eeAct::Retry => post("keys", |_| {}),
        // 用恢复码找回 (the fallback, cloud-e2ee.md §9.3): the worker answers `recovered`.
        super::E2eeAct::Recover(text) | super::E2eeAct::RecoverPassword(text) => {
            PAGE.with(|p| { let mut p = p.borrow_mut(); p.recovering = true; p.recover_error = None; p.status_changed = true; });
            post("recover", |o| { set(o, "text", &text.as_str().into()); set(o, "password", &password.into()); });
        }
        _ => {}
    }
}
pub fn new_recovery_code(_cx: &mut App) -> Task<Result<String, String>> { Task::ready(Err(String::new())) }
pub fn failed(_m: String, _cx: &mut App) {}
pub fn set_recovery_password(_password: Option<String>, _cx: &mut App) -> Task<Result<(), String>> { Task::ready(Err(String::new())) }
