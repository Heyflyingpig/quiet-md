//! The web client's sync worker (docs/design/cloud-sync.md §12): cloud sync
//! for app.quiet.md, run in a Web Worker (`web/sync-worker.js`) beside the
//! editor so the engine keeps its blocking shape. HTTP is the worker's
//! synchronous XMLHttpRequest to the page's own origin, which carries the
//! session cookie (`fetch` can't be waited on without SharedArrayBuffer and
//! cross-origin isolation), or across origins to a server of the person's
//! own with a bearer token (docs/design/cloud-self-host.md §1.3); the folders are kept in memory (`fdl_core::vfs`)
//! and, by the script, in the origin private file system. [`core`] is the
//! logic; the rest is the binding the script calls.

pub mod core;

#[cfg(target_family = "wasm")]
mod xhr;

#[cfg(target_family = "wasm")]
mod bind {
    use super::core::{Edit, Worker, files_under};
    use super::xhr::Xhr;
    use fdl_core::remote::Error;
    use fdl_core::vfs::{self, PathExt};
    use js_sys::{Array, Object, Reflect, Uint8Array};
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use wasm_bindgen::prelude::*;

    fn err(e: &Error) -> Value {
        let kind = match e { Error::Offline(_) => "offline", Error::Auth(_) => "auth", Error::NotFound(_) => "not_found", Error::Quota(_) => "quota", Error::Upgrade => "upgrade", Error::RateLimited { .. } => "rate_limited", Error::Locked(_) => "locked", _ => "other" };
        json!({ "error": { "kind": kind, "message": e.to_string() } })
    }

    fn set(o: &Object, k: &str, v: &JsValue) { let _ = Reflect::set(o, &k.into(), v); }

    /// A file as the page (or OPFS) takes it: `{path, ver, bytes}`, `bytes` null when it is gone,
    /// `dir` for a folder; `lazy` (the page, with the files kept in OPFS): a picture the page
    /// reads from OPFS itself when it shows it, without bytes here.
    fn entry(w: &Worker, p: &Path, lazy: bool) -> JsValue {
        let o = Object::new();
        set(&o, "path", &p.to_string_lossy().as_ref().into());
        set(&o, "gen", &(w.ver(p) as f64).into());
        if p.fs_is_dir() { set(&o, "dir", &true.into()); set(&o, "bytes", &JsValue::NULL); }
        else if lazy && picture(p) && p.fs_is_file() { set(&o, "lazy", &true.into()); set(&o, "bytes", &JsValue::NULL); }
        else { set(&o, "bytes", &vfs::read(p).map(|b| Uint8Array::from(&b[..]).into()).unwrap_or(JsValue::NULL)); }
        o.into()
    }

    /// A picture in a folder's `.assets/`: what the page reads only when it shows it (pictures,
    /// covers and thumbnails ask for it and wait). Attachments, tables and the rest come whole:
    /// the page reads those as it goes (a card's size, a preview, an embedded table).
    fn picture(p: &Path) -> bool {
        const EXT: [&str; 11] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "heic", "tif", "tiff"];
        p.to_string_lossy().contains("/.assets/") && p.extension().is_some_and(|e| EXT.iter().any(|x| e.eq_ignore_ascii_case(x)))
    }

    /// A file left in OPFS, read by the script's `quietRead(path)` (synchronously, in the worker).
    fn load(key: &Path) -> Option<Vec<u8>> {
        let f = Reflect::get(&js_sys::global(), &"quietRead".into()).ok()?.dyn_into::<js_sys::Function>().ok()?;
        let v = f.call1(&JsValue::NULL, &key.to_string_lossy().as_ref().into()).ok()?;
        if v.is_null() || v.is_undefined() { return None }
        Some(Uint8Array::new(&v).to_vec())
    }

    /// Puts a file kept in OPFS back into memory at start, unnoted, with its time there
    /// (`modified`, ms): a sync after a reload knows it unchanged without reading it again.
    #[wasm_bindgen]
    pub fn seed(path: &str, bytes: &[u8], modified: Option<f64>) {
        vfs::unjournaled(|| { vfs::seed(Path::new(path), bytes.to_vec()); if let Some(t) = modified { let _ = vfs::set_modified(Path::new(path), (t / 1000.) as u64); } })
    }
    /// A big file kept in OPFS, left there (`len` bytes, `modified` ms): read from there when
    /// asked for (`quietRead`), never held.
    #[wasm_bindgen]
    pub fn seed_backed(path: &str, len: f64, modified: f64) {
        vfs::seed_backed(Path::new(path), Path::new(path), len as u64, modified as u64);
    }
    /// A file just written to OPFS, `len` bytes: let go of it here (read from there from now on).
    #[wasm_bindgen]
    pub fn evict(path: &str, len: f64) -> bool { vfs::evict(Path::new(path), len as u64) }
    /// A folder kept in OPFS (an empty one would otherwise not come back).
    #[wasm_bindgen]
    pub fn seed_dir(path: &str) { vfs::unjournaled(|| { let _ = vfs::create_dir_all(path); }) }

    /// What IndexedDB kept of this browser's end-to-end keys (`account` → the secret, opened by the
    /// script with its key WebCrypto won't export), before the first sync reads them.
    #[wasm_bindgen]
    pub fn keychain_seed(account: &str, value: &str) { fdl_core::remote::cloud::local::web_keychain_seed(account, value) }

    /// Each change to those keys goes to the script's `quietKeep(account, value | null)`, which seals and keeps it.
    fn keep_keys() {
        fdl_core::remote::cloud::local::set_web_keychain(Box::new(|account, value| {
            let Some(f) = Reflect::get(&js_sys::global(), &"quietKeep".into()).ok().and_then(|f| f.dyn_into::<js_sys::Function>().ok()) else { return };
            let _ = f.call2(&JsValue::NULL, &account.into(), &value.map(JsValue::from).unwrap_or(JsValue::NULL));
        }));
    }

    /// Where libraries open, in memory and in OPFS: `/Cloud/Notes` (shown as `Notes`).
    const ROOT: &str = "/Cloud";

    #[wasm_bindgen]
    /// `requester`: the browser's id and this tab's mark, its requests' `Quiet-Device`.
    pub struct QuietSync { w: Worker, requester: String }

    #[wasm_bindgen]
    impl QuietSync {
        /// `origin`: the page's origin (its `/v1` reaches Quiet's service with the session cookie),
        /// unless a server of the person's own is connected (`connect`): then that server, across
        /// origins, with the token kept here; `device`: this browser's name in commits (`Chrome on
        /// macOS`); `tab`: this tab's own mark, added to the browser's id in its requests and its live
        /// feeds, so that another tab of the same browser hears of this one's commits (the service
        /// echoes nothing to the device that made one).
        #[wasm_bindgen(constructor)]
        pub fn new(origin: &str, device: &str, tab: &str) -> Result<QuietSync, JsValue> {
            console_panics();
            vfs::set_loader(load);
            keep_keys();
            let data = fdl_core::store::local_data_dir();
            let base = super::core::server_base(&data, origin);
            let base = base.as_str();
            // Noted from here on: this browser's id, made once, goes into OPFS with the rest (and
            // so is the same after a reload, until signing out clears the copies).
            vfs::journal(true);
            let id = Worker::new(&data, Path::new(ROOT), base, Arc::new(Xhr { device: String::new() }), device).map_err(|e| JsValue::from_str(&e.to_string()))?.device.id;
            let requester = format!("{id}-{tab}");
            let w = Worker::new(&data, Path::new(ROOT), base, Arc::new(Xhr { device: requester.clone() }), device).map_err(|e| JsValue::from_str(&e.to_string()))?;
            Ok(QuietSync { w, requester })
        }

        /// Where the worker syncs: the page's origin, or a server of the person's own.
        #[wasm_bindgen(getter)]
        pub fn base(&self) -> String { self.w.home.base.clone() }
        /// A server of the person's own is connected (cloud-self-host.md §1.3).
        #[wasm_bindgen(getter)]
        pub fn own(&self) -> bool { fdl_core::remote::cloud::local::selected(&self.w.home.data).is_some() }
        /// The session's token on a server of one's own (the live feed offers it as a subprotocol,
        /// the page sends it with its own calls); none for Quiet's service, whose cookie the browser keeps.
        #[wasm_bindgen(getter)]
        pub fn token(&self) -> Option<String> { if self.own() { self.w.home.token() } else { None } }

        /// Connects this browser to a server of the person's own with a connection link: `{base}` or
        /// `{error}`. Not over an account's copies (signed in, or a session that ended with them
        /// here): those go first, by signing out.
        pub fn connect(&self, link: &str) -> String {
            if self.had_account() { return json!({ "error": { "kind": "signed_in", "message": "sign out first" } }).to_string() }
            // Listed on the server (已连接的设备) by this browser's name, as in its commits.
            fdl_core::store::set_device_name(&self.w.device.name);
            match super::core::connect(&self.w.home.data, Arc::new(Xhr { device: String::new() }), link) { Ok(base) => json!({ "base": base }).to_string(), Err(e) => err(&e).to_string() }
        }

        /// The protocol this engine speaks (`api::PROTOCOL`): the live feed's `?protocol=`, as a
        /// browser's WebSocket can't send the header; an encrypted library's feed needs 3.
        #[wasm_bindgen(getter)]
        pub fn protocol(&self) -> u32 { fdl_core::remote::cloud::api::PROTOCOL }
        /// This browser holds device keys: false again once another device removed it (the
        /// engine let them go), and the script asks `keys` to ask to be let in again.
        #[wasm_bindgen(getter)]
        pub fn has_keys(&self) -> bool { self.w.home.device_keys().is_some() }
        #[wasm_bindgen(getter)]
        pub fn device_id(&self) -> String { self.w.device.id.clone() }
        #[wasm_bindgen(getter)]
        pub fn device_name(&self) -> String { self.w.device.name.clone() }
        /// Where this browser's device id is kept (`fdl_core::store::device`): what signing out
        /// leaves, so this browser stays one device in the folders' metadata, as a computer does.
        #[wasm_bindgen(getter)]
        pub fn device_file(&self) -> String { fdl_core::store::local_data_dir().join("device.json").to_string_lossy().into_owned() }

        /// `{user, usage, libraries, opened}` or `{error}`.
        pub fn boot(&mut self) -> String {
            match self.w.boot() {
                Ok((user, usage, libraries)) => json!({ "user": user, "usage": usage, "libraries": libraries, "opened": self.w.opened }).to_string(),
                Err(e) => err(&e).to_string(),
            }
        }

        /// `{usage, libraries}` or `{error}`.
        pub fn account(&self) -> String {
            match self.w.account() { Ok((usage, libraries)) => json!({ "usage": usage, "libraries": libraries }).to_string(), Err(e) => err(&e).to_string() }
        }

        pub fn opened(&self) -> String { serde_json::to_string(&self.w.opened).expect("encodes") }
        /// The ids of the libraries the page lists as folders (`Worker::listed`).
        pub fn listed(&self) -> String { serde_json::to_string(&self.w.listed()).expect("encodes") }

        /// Opens a library (JSON as `/v1/libraries` lists it): `{opened}` or `{error}`.
        pub fn open(&mut self, library: &str) -> String {
            let Ok(lib) = serde_json::from_str(library) else { return json!({ "error": { "kind": "other", "message": "bad library" } }).to_string() };
            match self.w.open(&lib) { Ok(o) => json!({ "opened": o }).to_string(), Err(e) => err(&e).to_string() }
        }

        /// The page renamed library `id`'s folder to `to`, named `name` (`Worker::rename`; the
        /// service told, or asked again later): `{from, to}` or `{error}`. The script moves the
        /// copy in OPFS (`files_under`, `dirs_under`).
        pub fn rename(&mut self, id: &str, to: &str, name: &str) -> String {
            match self.w.rename(id, Some(PathBuf::from(to)), name) {
                Ok((from, to)) => { let _ = self.w.tell_name(id, name); json!({ "from": from, "to": to }).to_string() }
                Err(e) => err(&e).to_string(),
            }
        }
        /// The account's libraries (JSON as `/v1/libraries` lists them): folders here of those renamed
        /// elsewhere follow (`Worker::follow_names`). `[{id, from, to}]`.
        pub fn follow_names(&mut self, libraries: &str) -> String {
            let libs: Vec<fdl_core::remote::cloud::api::Library> = serde_json::from_str(libraries).unwrap_or_default();
            let moves: Vec<Value> = self.w.follow_names(&libs).into_iter().map(|(id, from, to)| json!({ "id": id, "from": from, "to": to })).collect();
            Value::Array(moves).to_string()
        }
        /// Every file under `dir` here, the ones left in OPFS too.
        pub fn files_under(&self, dir: &str) -> Array { files_under(Path::new(dir)).into_iter().map(|p| JsValue::from(p.to_string_lossy().as_ref())).collect() }
        /// The folders under `dir` with nothing in them (made in OPFS too, as they are here).
        pub fn dirs_under(&self, dir: &str) -> Array {
            fn walk(d: &Path, out: &Array) {
                let mut any = false;
                for e in vfs::read_dir(d).into_iter().flatten().flatten() { any = true; let p = e.path(); if p.fs_is_dir() { walk(&p, out) } }
                if !any { out.push(&JsValue::from(d.to_string_lossy().as_ref())); }
            }
            let out = Array::new();
            walk(Path::new(dir), &out);
            out
        }

        pub fn close(&mut self, id: &str) -> String { match self.w.close(id) { Ok(()) => "{}".into(), Err(e) => err(&e).to_string() } }
        pub fn forget_all(&mut self) { let _ = self.w.forget_all(); }
        /// Whether an account was signed in here (its copies, or its name in the page's shell, are here).
        #[wasm_bindgen(getter)]
        pub fn had_account(&self) -> bool { self.w.user.is_some() || !self.w.opened.is_empty() }
        /// What would be lost with the copies here: `[path]` (see `Worker::unsynced`).
        pub fn unsynced(&self) -> String { serde_json::to_string(&self.w.unsynced()).expect("encodes") }
        /// Those files, as a zip to download.
        pub fn unsynced_zip(&self) -> Uint8Array { Uint8Array::from(&self.w.zip_of(&self.w.unsynced())[..]) }
        /// Folders where libraries open that are none of theirs go (`Worker::tidy`).
        pub fn tidy(&mut self) { self.w.tidy() }
        pub fn remove(&mut self, id: &str) -> String { match self.w.remove(id) { Ok(()) => "{}".into(), Err(e) => err(&e).to_string() } }

        /// The page's edits: `[{path, ver, bytes, dir, from}]`; `from`: a file the page never read
        /// (a picture copied or moved before it was shown), taken from where it is here. All of
        /// those are read before any edit goes in (one may remove where another comes from).
        pub fn apply(&mut self, edits: Array) -> String {
            let edits: Vec<Edit> = edits.iter().filter_map(|e| {
                let get = |k: &str| Reflect::get(&e, &k.into()).ok();
                let path = PathBuf::from(get("path")?.as_string()?);
                let ver = get("gen").and_then(|g| g.as_f64()).unwrap_or(0.0) as u64;
                // Not here either: nothing to copy (and nothing to remove).
                if let Some(from) = get("from").and_then(|f| f.as_string()) { return vfs::read(&from).ok().map(|b| Edit { path, ver, bytes: Some(b), dir: false }) }
                let bytes = get("bytes").filter(|b| !b.is_null() && !b.is_undefined()).map(|b| Uint8Array::new(&b).to_vec());
                let dir = get("dir").and_then(|d| d.as_bool()).unwrap_or(false);
                Some(Edit { path, ver, bytes, dir })
            }).collect();
            match self.w.apply(edits) { Ok(()) => "{}".into(), Err(e) => err(&e).to_string() }
        }

        pub fn ack(&mut self, ver: f64) { self.w.ack(ver as u64) }

        /// A first download's next files, for the script to fetch side by side before the next step
        /// (`Worker::ahead`): `{url, headers: [[name, value]], groups: [[sha]]}` (no groups: nothing
        /// to fetch ahead) or `{error}`. Each answer goes to `take_ahead`.
        pub fn ahead(&self, id: &str, room: f64) -> String {
            match self.w.ahead(id, room as u64) {
                Ok(mut a) => { if !a.groups.is_empty() { a.headers.push(("Quiet-Device".into(), self.requester.clone())) } serde_json::to_string(&a).expect("encodes") }
                Err(e) => err(&e).to_string(),
            }
        }
        /// An answer of a request `ahead` asked for, kept for the next step: how many files came (-1: a bad answer).
        pub fn take_ahead(&self, body: &[u8]) -> i32 { self.w.home.ahead.keep(body).map_or(-1, |n| n as i32) }

        /// `{state, retry_in, signed_out, changed, more}`. A first download stops after about `budget` ms
        /// (`more`: keep what came, then sync again); meanwhile `progress(state)` hears how it goes,
        /// ten times a second at most (JSON, as `states()` has it).
        pub fn sync(&mut self, id: &str, edit: bool, budget: Option<f64>, progress: &js_sys::Function) -> String {
            let last = std::cell::Cell::new(0.0);
            let on = |s: &fdl_core::remote::cloud::status::SyncState| {
                let t = js_sys::Date::now();
                let end = matches!(s, fdl_core::remote::cloud::status::SyncState::Syncing { done, total, .. } if done >= total);
                if t - last.get() < 100.0 && !end { return }
                last.set(t);
                let _ = progress.call1(&JsValue::NULL, &serde_json::to_string(s).expect("encodes").into());
            };
            serde_json::to_string(&self.w.sync(id, edit, budget.map(|b| b as u64), &on)).expect("encodes")
        }

        /// Where this browser stands on end-to-end encryption (`Worker::keys`): `{state: off | ready |
        /// asking, pairing, digits}` or `{error}`; asking, the script calls `ask_step` every few seconds.
        pub fn keys(&mut self) -> String { match self.w.keys() { Ok(u) => serde_json::to_string(&u).expect("encodes"), Err(e) => err(&e).to_string() } }
        pub fn ask_step(&mut self) -> String { match self.w.ask_step() { Ok(u) => serde_json::to_string(&u).expect("encodes"), Err(e) => err(&e).to_string() } }
        pub fn stop_asking(&mut self) { self.w.stop_asking() }
        /// 用恢复码找回: the recovery code, or the recovery password. As `keys`.
        pub fn recover(&mut self, text: &str, password: bool) -> String { match self.w.recover(text, password) { Ok(u) => serde_json::to_string(&u).expect("encodes"), Err(e) => err(&e).to_string() } }
        /// Let in: the encrypted libraries that waited for it open (`Worker::open_waiting`), with the
        /// account's list as `account` has it. `[opened]`.
        pub fn open_waiting(&mut self, libraries: &str) -> String {
            let libs: Vec<fdl_core::remote::cloud::api::Library> = serde_json::from_str(libraries).unwrap_or_default();
            serde_json::to_string(&self.w.open_waiting(&libs)).expect("encodes")
        }

        pub fn states(&self) -> String { serde_json::to_string(&self.w.states).expect("encodes") }

        /// What changed since the last call: `{persist: [{path, bytes}], page: [{path, ver, bytes}]}`,
        /// every change for OPFS, and those the page should have (`lazy`: as `entry`).
        pub fn take(&mut self, lazy: bool) -> Object {
            let journal = vfs::take_journal();
            let page = self.w.for_page(journal.clone());
            let persist = Array::new();
            for p in &journal { persist.push(&entry(&self.w, p, false)); }
            let to_page = Array::new();
            for p in &page {
                // A folder that came (a rename) goes with what is in it.
                if p.fs_is_dir() { for f in files_under(p) { to_page.push(&entry(&self.w, &f, lazy)); } }
                to_page.push(&entry(&self.w, p, lazy));
            }
            let o = Object::new();
            set(&o, "persist", &persist);
            set(&o, "page", &to_page);
            o
        }

        /// Every file the page should start with: the folders and what goes with them, not the worker's own.
        pub fn all(&self, lazy: bool) -> Array {
            let out = Array::new();
            // The folders first, so one with nothing in it (yet, or any more) is there too.
            for d in self.w.page_dirs() { out.push(&entry(&self.w, &d, lazy)); }
            for p in files_under(Path::new("/")) { if !self.w.private(&p) { out.push(&entry(&self.w, &p, lazy)); } }
            out
        }

        pub fn file(&self, path: &str) -> JsValue { vfs::read(path).map(|b| Uint8Array::from(&b[..]).into()).unwrap_or(JsValue::NULL) }

        pub fn history(&self, lib: &str, path: &str) -> String {
            match self.w.history(lib, path) { Ok(v) => json!({ "versions": v }).to_string(), Err(e) => err(&e).to_string() }
        }
        pub fn version(&self, lib: &str, sha: &str) -> Result<Uint8Array, JsValue> {
            self.w.version(lib, sha).map(|b| Uint8Array::from(&b[..])).map_err(|e| JsValue::from_str(&e.to_string()))
        }
        pub fn version_at(&self, lib: &str, commit: &str, path: &str) -> Result<Uint8Array, JsValue> {
            self.w.version_at(lib, commit, path).map(|b| Uint8Array::from(&b[..])).map_err(|e| JsValue::from_str(&e.to_string()))
        }
    }

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = console, js_name = error)]
        fn console_error(s: &str);
    }

    fn console_panics() {
        std::panic::set_hook(Box::new(|info| console_error(&format!("sync worker: {info}"))));
    }
}
