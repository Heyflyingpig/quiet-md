//! What the sync worker does, apart from the browser (so it is tested
//! natively, on real temporary folders): the libraries open in this
//! browser, each a top-level folder synced by `local::sync_in` exactly as the
//! desktop syncs one; the page's edits taken in; one sync of a library.
//!
//! The page (the editor) and the worker each hold a copy of the folders. A
//! file the worker changes (a sync wrote it) gets a generation, sent along to
//! the page; the page's edits come back with the generation they were made
//! on. An edit made on an older one crossed a change on its way (another
//! device's paragraph came in while this one was being typed): the worker
//! merges the two over what the page had, as a sync merges two devices, and
//! keeps a conflict record where they changed the same blocks.

use fdl_core::merge_file::{self, FileMerge, Kind};
use fdl_core::remote::cloud::api::{self, FileVersion, Library, Usage, User};
use fdl_core::remote::cloud::conflict;
use fdl_core::remote::cloud::e2ee::account::{Asked, Asking, DeviceKeys};
use fdl_core::remote::cloud::local::{self, Api, Device, Done, Home, Keys, Link, Run};
use fdl_core::remote::cloud::status::{Phase, SyncState};
use fdl_core::remote::cloud::{QuietCloud, now};
use fdl_core::remote::engine::{Dir, Folder, Local, Outcome};
use fdl_core::remote::{Error, Http, Result, SyncRemote};
use fdl_core::vfs::{self, PathExt};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Folders that are only in this browser (signed out, the guides): kept in OPFS beside the
/// libraries, never synced.
pub const LOCAL: &str = "/Local";

/// A library open in this browser, and its folder (in memory, and in OPFS).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened { pub id: String, pub name: String, pub path: PathBuf }

/// A file the page wrote (None: removed; a folder removed goes as its path), on generation `ver`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit { pub path: PathBuf, pub ver: u64, pub bytes: Option<Vec<u8>>, pub dir: bool }

/// How a sync went, for the page and for the worker's clock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Synced {
    pub state: SyncState,
    /// Try again in this many milliseconds; None: not until something changes.
    pub retry_in: Option<u64>,
    /// The service refused the session: the page signs in again.
    pub signed_out: bool,
    /// Files this sync wrote into the folder, for the page.
    pub changed: usize,
    /// A first download stopped at its time (`budget`): what came is to be kept, then sync again.
    pub more: bool,
}

/// What [`Worker::ahead`] wants fetched: `POST url` with `headers` and `{"shas": group}` for each group,
/// each answer handed to the home's [`fdl_core::remote::cloud::Ahead::keep`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ahead { pub url: String, pub headers: Vec<(String, String)>, pub groups: Vec<Vec<String>> }

pub struct Worker {
    pub home: Home,
    /// Where libraries open as folders (`/` in the browser's memory).
    root: PathBuf,
    http: Arc<dyn Http + Send + Sync>,
    pub device: Device,
    pub user: Option<User>,
    pub opened: Vec<Opened>,
    /// The generation of each file the worker changed; files the page has as they came are 0.
    gens: HashMap<PathBuf, u64>,
    next_ver: u64,
    /// What a file was before each change the worker made to it (by that change's generation),
    /// until the page says it has the change: the base for merging an edit that crossed it.
    replaced: HashMap<PathBuf, Vec<(u64, Option<Vec<u8>>)>>,
    pub states: HashMap<String, SyncState>,
    failures: HashMap<String, u32>,
    /// Files the page wrote since the last look (not sent back), and those to send back anyway (merged).
    from_page: HashSet<PathBuf>,
    resend: HashSet<PathBuf>,
    /// Libraries a sync has gone through here (this run): an empty one is shown all the same.
    done: HashSet<String>,
    /// Library folders renamed here this run (from, to): what the page still sends for the old
    /// place (written before it heard) goes to the new one, not dropped as a closed library's.
    moves: Vec<(PathBuf, PathBuf)>,
    /// Names given here the service hasn't taken yet (offline): asked again, and not undone by
    /// the account's list still saying the old one ([`Worker::follow_names`]).
    naming: HashMap<String, String>,
    /// This browser asking a device with the keys to let it in (允许), and the digits it showed.
    asking: Option<(Asking, Option<String>)>,
    /// Encrypted libraries' names, opened (by id, with the sealed name they came from).
    names: RefCell<HashMap<String, (String, String)>>,
}

/// Where this browser stands on end-to-end encryption, for the page (cloud-e2ee.md §6.3: every
/// browser is let in by a device that has the keys, or by a phone scanning the page's code).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Unlock {
    /// The service doesn't encrypt.
    Off,
    /// The account has no device with keys yet: a browser isn't the first to hold them (its code
    /// comes from the server), so the person opens Quiet on a computer or phone first.
    NeedsApp,
    /// This browser has the keys.
    Ready,
    /// Waiting for 允许 on a device with the keys (`pairing`: the request, for the code to scan);
    /// `digits` once the other device answered, to compare with its screen.
    Asking { pairing: String, digits: Option<String> },
}

fn other(e: impl std::fmt::Display) -> Error { Error::Local(e.to_string()) }

/// The service this browser syncs with (`data`: the worker's app data, kept in OPFS): a server of
/// the person's own when one is connected (`local::select`), else Quiet's, reached through the page's
/// own origin (`origin`) with its cookie.
pub fn server_base(data: &Path, origin: &str) -> String { local::selected(data).unwrap_or_else(|| origin.to_string()) }

/// Connects this browser to a server of the person's own (cloud-self-host.md §1.3) with a connection
/// link (`https://<server>/pair#<key or code>`): pairs, keeps the session token beside the copies
/// (`<data>/cloud/<host>/session`, in OPFS) and syncs with it from now on. The worker starts over
/// on it. `http` reaches the server across origins; nothing goes through quiet.md.
pub fn connect(data: &Path, http: Arc<dyn Http + Send + Sync>, link: &str) -> Result<String> {
    let c = local::Connection::parse(link).ok_or_else(|| Error::Other("not a connection link".into()))?;
    local::connect_in(&Home::at(data, &c.base), http, &c, "web")?;
    local::select(data, Some(&c.base))?;
    Ok(c.base)
}

impl Worker {
    /// The worker for the service at `base` (the page's own origin), its state in `data`
    /// (the app data folder in memory, `fdl_core::store::local_data_dir()`), folders in `root`.
    pub fn new(data: &Path, root: &Path, base: &str, http: Arc<dyn Http + Send + Sync>, device_name: &str) -> Result<Worker> {
        let home = Home::at(data, base);
        let id = home.device()?.id;
        let opened = vfs::read(home.dir().join("web").join("opened.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let user = home.load().user;
        Ok(Worker { home, root: root.into(), http, device: Device { id, name: device_name.into() }, user, opened, gens: HashMap::new(), next_ver: 1, replaced: HashMap::new(),
            states: HashMap::new(), failures: HashMap::new(), from_page: HashSet::new(), resend: HashSet::new(), done: HashSet::new(), moves: vec![], naming: HashMap::new(), asking: None, names: RefCell::new(HashMap::new()) })
    }

    /// The account's calls with the browser's session: a cookie for Quiet's service (app.quiet.md's
    /// own `/v1`), the token kept here for a server of the person's own (cloud-self-host.md §1.3).
    pub fn api(&self) -> Api { Api { http: self.http.clone(), base: self.home.base.clone(), token: self.home.token(), app: local::app_header("web") } }

    fn run(&self) -> Result<Run<'_>> {
        let user = self.user.as_ref().ok_or_else(|| Error::Auth("sign in".into()))?.id.clone();
        Ok(Run { home: &self.home, http: self.http.clone(), token: self.home.token().unwrap_or_default(), user, device: self.device.clone(), stop: None, app: local::app_header("web") })
    }

    /// Who is signed in and the account's libraries; Auth when the session ran out.
    pub fn boot(&mut self) -> Result<(User, Usage, Vec<Library>)> {
        let api = self.api();
        let me = api.me()?;
        // Another account signed in on this browser since: what the last one left goes. So do copies
        // of nobody known (signing out cleared the account but not all of them before the page left).
        if self.user.as_ref().map_or(!self.opened.is_empty(), |u| u.id != me.user.id) { self.forget_all()? }
        let u = me.user.clone();
        self.home.update(|c| { c.user = Some(u); c.expired = false })?;
        self.user = Some(me.user.clone());
        let libs = api.libraries()?;
        Ok((me.user, me.usage, self.named(libs)))
    }

    /// The account's space and libraries, again.
    pub fn account(&self) -> Result<(Usage, Vec<Library>)> { let api = self.api(); Ok((api.me()?.usage, self.named(api.libraries()?))) }

    /// The libraries with an encrypted one's name opened (the service has it sealed, `meta`); left
    /// empty while this browser has no keys (such a library isn't opened until it does).
    pub fn named(&self, mut libs: Vec<Library>) -> Vec<Library> {
        for l in libs.iter_mut().filter(|l| l.encrypted()) { if let Some(n) = self.name_of(l) { l.name = n } }
        libs
    }

    /// A library's name: an encrypted one's opened with its key, once (`None`: no keys here yet).
    fn name_of(&self, lib: &Library) -> Option<String> {
        if !lib.encrypted() { return Some(lib.name.clone()) }
        let meta = lib.meta.clone()?;
        if let Some((m, n)) = self.names.borrow().get(&lib.id) && *m == meta { return Some(n.clone()) }
        let api = self.api();
        let u = self.home.unlocked(&api).ok()??;
        let v = self.home.vault(&api, &lib.id).ok()?;
        let n = u.lock().unwrap().open_name(&v, &meta).ok()?;
        self.names.borrow_mut().insert(lib.id.clone(), (meta, n.clone()));
        Some(n)
    }

    /// Makes sure this browser has the account's keys (`Home::ensure_keys`: what is kept here); else
    /// asks a device with them to let it in. An account with none yet isn't set up from a browser.
    pub fn keys(&mut self) -> Result<Unlock> {
        if let Some((a, d)) = &self.asking { return Ok(Unlock::Asking { pairing: a.id().to_string(), digits: d.clone() }) }
        let api = self.api();
        // Never set up here: with no device on the account's list, the apps go first (under `default`;
        // under `opt-in` such an account simply has nothing encrypted, and nothing is said).
        let mode = self.home.e2ee_mode(&api);
        if self.home.device_keys().is_none() && mode != "off"
            && fdl_core::remote::cloud::e2ee::account::KeyService::key_log(&api, 0).map_err(|e| Error::Locked(e.0))?.is_empty() {
            return Ok(if mode == "default" { Unlock::NeedsApp } else { Unlock::Off })
        }
        match self.home.ensure_keys(&api, &self.device)? {
            Keys::Off => Ok(Unlock::Off),
            Keys::Ready => Ok(Unlock::Ready),
            Keys::NeedsDevice => {
                let a = Asking::start(&self.api(), DeviceKeys::generate(&self.device.id), &self.device.name).map_err(|e| Error::Locked(e.0))?;
                let pairing = a.id().to_string();
                self.asking = Some((a, None));
                Ok(Unlock::Asking { pairing, digits: None })
            }
        }
    }

    /// One look at the request (the script, every few seconds while it's open). The digits are
    /// answered here at once: the device with the keys is where they are compared, and 允许 there
    /// is what lets this browser in. A request that failed (stopped there, run out) goes: `keys` asks again.
    pub fn ask_step(&mut self) -> Result<Unlock> {
        let api = self.api();
        let Some((a, digits)) = self.asking.as_mut() else { return self.keys() };
        let r: fdl_core::remote::cloud::e2ee::Result<Option<fdl_core::remote::cloud::e2ee::account::Unlocked>> = (|| loop {
            match a.step(&api)? {
                Asked::Waiting => return Ok(None),
                Asked::Digits(d) => { *digits = Some(d); a.confirm(&api, true)? }
                Asked::Done(u) => return Ok(Some(u)),
            }
        })();
        match r {
            Ok(None) => Ok(Unlock::Asking { pairing: a.id().to_string(), digits: digits.clone() }),
            Ok(Some(u)) => {
                self.asking = None;
                self.home.keep_unlocked(u);
                Ok(Unlock::Ready)
            }
            Err(e) => { self.asking = None; Err(Error::Locked(e.0)) }
        }
    }

    /// 用恢复码找回 (cloud-e2ee.md §9.3, the fallback): the recovery code (or an older one's 24 words), or the recovery password
    /// (`password`), let this browser in without another device; the request it had open goes.
    /// The errors start `recovery: ` / `password: `, as the apps' do (what the page says of them).
    pub fn recover(&mut self, text: &str, password: bool) -> Result<Unlock> {
        let api = self.api();
        let r = if password { self.home.recover_with_password(&api, &self.device, text).map_err(|e| Error::Locked(format!("password: {}", e)))
        } else {
            let rk = fdl_core::remote::cloud::e2ee::recovery::RecoveryKey::parse(text).map_err(|e| Error::Locked(format!("recovery: {}", e.0)))?;
            fdl_core::remote::cloud::e2ee::account::recover(&api, &rk, DeviceKeys::generate(&self.device.id), &self.device.name).map(|u| { self.home.keep_unlocked(u); }).map_err(|e| Error::Locked(format!("recovery: {}", e.0)))
        };
        r?;
        self.stop_asking();
        Ok(Unlock::Ready)
    }

    /// The page left (signing out) or gave up: the request goes.
    pub fn stop_asking(&mut self) { if let Some((mut a, _)) = self.asking.take() { a.refuse(&self.api()) } }

    /// Encrypted libraries asked to open before this browser was let in: opened once it is.
    pub fn waiting(&self) -> Vec<String> { vfs::read(self.home.dir().join("web").join("waiting.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn save_waiting(&self, ids: &[String]) -> Result<()> {
        let p = self.home.dir().join("web").join("waiting.json");
        if ids.is_empty() { let _ = vfs::remove_file(&p); return Ok(()) }
        if let Some(d) = p.parent() { vfs::create_dir_all(d).map_err(other)? }
        vfs::write(&p, serde_json::to_vec(ids).expect("encodes")).map_err(other)
    }
    /// Let in: those waiting are opened now, with the account's list (`libraries`, named). The ones opened.
    pub fn open_waiting(&mut self, libraries: &[Library]) -> Vec<Opened> {
        let mut out = vec![];
        let mut left = vec![];
        for id in self.waiting() {
            match libraries.iter().find(|l| l.id == id).map(|l| self.open(&l.clone())) {
                Some(Ok(o)) => out.push(o),
                Some(Err(Error::Locked(_))) => left.push(id),
                _ => {}
            }
        }
        let _ = self.save_waiting(&left);
        out
    }

    fn save_opened(&self) -> Result<()> {
        let p = self.home.dir().join("web").join("opened.json");
        if let Some(d) = p.parent() { vfs::create_dir_all(d).map_err(other)? }
        vfs::write(&p, serde_json::to_vec_pretty(&self.opened).expect("encodes")).map_err(other)
    }

    /// Opens `lib` here: a top-level folder of its name (`Notes (2)` beside another `Notes`), linked to it.
    pub fn open(&mut self, lib: &Library) -> Result<Opened> {
        if let Some(o) = self.opened.iter().find(|o| o.id == lib.id) { return Ok(o.clone()) }
        // Encrypted, and this browser not let in yet: opened once it is (`waiting`).
        let Some(name) = self.name_of(lib) else {
            let mut w = self.waiting();
            if !w.contains(&lib.id) { w.push(lib.id.clone()); let _ = self.save_waiting(&w); }
            return Err(Error::Locked("this browser isn't let in to the account's encrypted folders yet".into()))
        };
        let base = sanitize(&name);
        let path = (1..).map(|n| self.root.join(if n == 1 { base.clone() } else { format!("{base} ({n})") }))
            .find(|p| !p.fs_exists() && !self.opened.iter().any(|o| &o.path == p)).expect("a free name");
        vfs::create_dir_all(&path).map_err(other)?;
        let link = Link { key: lib.id.clone(), path: path.clone(), library: lib.id.clone(), merge: true, paused: false, apart: false };
        self.home.update(|c| { c.folders.retain(|l| l.key != lib.id); c.folders.push(link) })?;
        let o = Opened { id: lib.id.clone(), name, path };
        self.opened.push(o.clone());
        self.save_opened()?;
        Ok(o)
    }

    /// Library `id`'s folder is at `to` from now on (by default the library's `name`, `Notes (2)`
    /// beside another `Notes`), named `name`: moved here in memory, unnoted (the script moves
    /// the copy in OPFS, `files_under`), with what this browser knows of it. (from, to); the same
    /// for both when it stays where it is.
    pub fn rename(&mut self, id: &str, to: Option<PathBuf>, name: &str) -> Result<(PathBuf, PathBuf)> {
        let o = self.opened.iter().find(|o| o.id == id).cloned().ok_or_else(|| other(format!("{id} isn't open here")))?;
        let to = match to {
            Some(t) => t,
            None => {
                let base = sanitize(name);
                (1..).map(|n| self.root.join(if n == 1 { base.clone() } else { format!("{base} ({n})") }))
                    .find(|p| *p == o.path || (!p.fs_exists() && !self.opened.iter().any(|x| &x.path == p))).expect("a free name")
            }
        };
        if to != o.path {
            if to.fs_exists() || self.opened.iter().any(|x| x.path == to) { return Err(other(format!("{} is taken", to.display()))) }
            vfs::unjournaled(|| vfs::rename(&o.path, &to)).map_err(other)?;
            let (from, at) = (o.path.clone(), to.clone());
            let re = |p: &Path| p.strip_prefix(&from).ok().map(|r| if r.as_os_str().is_empty() { at.clone() } else { at.join(r) });
            let ks: Vec<PathBuf> = self.gens.keys().filter(|k| k.starts_with(&from)).cloned().collect();
            for k in ks { if let (Some(v), Some(n)) = (self.gens.remove(&k), re(&k)) { self.gens.insert(n, v); } }
            let ks: Vec<PathBuf> = self.replaced.keys().filter(|k| k.starts_with(&from)).cloned().collect();
            for k in ks { if let (Some(v), Some(n)) = (self.replaced.remove(&k), re(&k)) { self.replaced.insert(n, v); } }
            for set in [&mut self.from_page, &mut self.resend] { *set = set.drain().map(|p| re(&p).unwrap_or(p)).collect(); }
            self.home.update(|c| if let Some(l) = c.link_mut(id) { l.path = at.clone() })?;
            self.moves.push((from, at));
        }
        if let Some(x) = self.opened.iter_mut().find(|x| x.id == id) { x.path = to.clone(); x.name = name.into(); }
        self.save_opened()?;
        Ok((o.path, to))
    }

    /// Tells the service library `id` is called `name` now (its folder renamed here): kept to
    /// ask again when it can't be told now.
    pub fn tell_name(&mut self, id: &str, name: &str) -> Result<()> {
        self.naming.insert(id.into(), name.into());
        local::rename_library(&self.home, &self.api(), id, name)?;
        self.naming.remove(id);
        Ok(())
    }

    /// The account's libraries as listed now: one renamed elsewhere (another browser, a computer)
    /// has its folder here renamed too ([`Worker::rename`]); names given here and not taken yet
    /// are asked again first. The moves made: (library, from, to).
    pub fn follow_names(&mut self, libraries: &[Library]) -> Vec<(String, PathBuf, PathBuf)> {
        // told now, after the list was asked for: the list's name for them is the old one
        let told: Vec<String> = self.naming.keys().cloned().collect();
        for (id, name) in self.naming.clone() { let _ = self.tell_name(&id, &name); }
        let mut out = vec![];
        for lib in libraries {
            if told.contains(&lib.id) || self.naming.contains_key(&lib.id) { continue }
            let Some(o) = self.opened.iter().find(|o| o.id == lib.id) else { continue };
            let Some(name) = self.name_of(lib) else { continue };
            if o.name == name { continue }
            // A name that can't be had here (taken by a folder of this browser's): left as it is.
            if let Ok((a, b)) = self.rename(&lib.id, None, &name) && a != b { out.push((lib.id.clone(), a, b)) }
        }
        out
    }

    /// Where `p` is now: under a library folder renamed here this run, the new place.
    fn moved(&self, p: &Path) -> PathBuf {
        let mut p = p.to_path_buf();
        for (from, to) in &self.moves { if let Ok(r) = p.strip_prefix(from) { p = if r.as_os_str().is_empty() { to.clone() } else { to.join(r) } } }
        p
    }

    /// Closes `id` here: its folder, what this browser knew of it and its conflict records go (the cloud keeps it).
    pub fn close(&mut self, id: &str) -> Result<()> {
        let Some(o) = self.opened.iter().find(|o| o.id == id).cloned() else { return Ok(()) };
        local::turn_off(&self.home, id)?;
        let _ = self.home.update(|c| { c.former.remove(id); });
        let _ = vfs::remove_dir_all(&o.path);
        let _ = vfs::remove_dir_all(self.home.data.join("roots").join(id));
        self.opened.retain(|x| x.id != id);
        self.states.remove(id);
        self.done.remove(id);
        self.gens.retain(|p, _| !p.starts_with(&o.path));
        self.replaced.retain(|p, _| !p.starts_with(&o.path));
        self.save_opened()
    }

    /// Signing out on a shared computer: every copy here goes.
    pub fn forget_all(&mut self) -> Result<()> {
        for id in self.opened.iter().map(|o| o.id.clone()).collect::<Vec<_>>() { self.close(&id)? }
        self.home.forget_token();
        self.stop_asking();
        // This browser's end-to-end keys go with the account (the script clears what IndexedDB kept).
        self.home.forget_device_keys();
        self.names.borrow_mut().clear();
        let _ = self.save_waiting(&[]);
        let _ = self.home.update(|c| { c.user = None; c.folders.clear(); c.former.clear() });
        let _ = vfs::remove_dir_all(self.home.dir().join("objects"));
        self.user = None;
        Ok(())
    }

    /// What this browser would lose with its copies (cloud-security-review.md D1): files in the
    /// libraries open here that haven't reached the cloud, and those in the folders only here,
    /// the guides aside. Read from the folders alone: it's asked when the service has said no.
    pub fn unsynced(&self) -> Vec<PathBuf> { self.unsynced_in(Path::new(LOCAL)) }

    /// [`Worker::unsynced`] with the browser's own folders in `local`.
    pub fn unsynced_in(&self, local: &Path) -> Vec<PathBuf> {
        let mut out = vec![];
        for o in &self.opened {
            match fdl_core::remote::engine::unsynced(&Dir(o.path.clone()), &self.home.state_dir(&o.id)) {
                Ok(rel) => out.extend(rel.into_iter().map(|r| o.path.join(r))),
                // Can't tell: all of it, rather than lose some.
                Err(_) => out.extend(files_under(&o.path)),
            }
        }
        let guides = [false, true].map(fdl_core::guides::folder_name);
        for top in vfs::read_dir(local).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.fs_is_dir()) {
            if top.file_name().is_some_and(|n| guides.iter().any(|g| n == *g)) { continue }
            out.extend(files_under(&top));
        }
        // The person's files only: a library's own records (`.quiet/`: the devices' metadata, pins
        // and order) mean nothing in a list or a zip, and come back from the cloud with a sign-in.
        out.retain(|p| !p.components().any(|c| c.as_os_str() == fdl_core::store::INTERNAL));
        out.sort();
        out
    }

    /// Those files in a zip to download, named from their folder (`Notes/a.md`, `Drafts/b.md`: not
    /// where this browser keeps them), each with the time it was last changed.
    pub fn zip_of(&self, paths: &[PathBuf]) -> Vec<u8> {
        let files: Vec<ZipFile> = paths.iter().filter_map(|p| {
            let rel = p.strip_prefix(&self.root).or_else(|_| p.strip_prefix(LOCAL)).unwrap_or(p);
            let name = rel.to_string_lossy().replace('\\', "/").trim_start_matches('/').to_string();
            let time = vfs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            Some(ZipFile { name, bytes: vfs::read(p).ok()?, time })
        }).collect();
        zip_stored(&files)
    }

    /// The folders the page starts with besides those its files are in: the libraries' own, and
    /// every folder with nothing in it (a folder emptied here stays a folder, after a reload too).
    pub fn page_dirs(&self) -> Vec<PathBuf> {
        fn empty_under(d: &Path, out: &mut Vec<PathBuf>) {
            let mut any = false;
            for e in vfs::read_dir(d).into_iter().flatten().flatten() {
                any = true;
                let p = e.path();
                if p.fs_is_dir() { empty_under(&p, out) }
            }
            if !any { out.push(d.to_path_buf()) }
        }
        let mut out: Vec<PathBuf> = self.opened.iter().map(|o| o.path.clone()).collect();
        let mut empty = vec![];
        for top in [self.root.as_path(), Path::new(LOCAL)] { if top.fs_is_dir() { empty_under(top, &mut empty) } }
        let shown = |d: &Path| self.opened.iter().any(|o| d.starts_with(&o.path)) || (d.starts_with(LOCAL) && d != Path::new(LOCAL));
        for d in empty { if shown(&d) && !out.contains(&d) { out.push(d) } }
        out
    }

    /// Whether the page has no use for `p`: it gets the folders and their conflict records,
    /// not the worker's own state (sync state, device, settings a library would write).
    pub fn private(&self, p: &Path) -> bool { !(p.starts_with(&self.root) || p.starts_with(LOCAL) || p.starts_with(self.home.data.join("roots"))) }

    /// The libraries the page lists as folders: those whose marker (`.quiet/format.json`) has
    /// come, which a first download brings first, or that a sync has been through (an empty
    /// library). Not before: the app would open the empty folder as a library of its own and
    /// write a marker with a new id, the start of a conflict with the library's.
    pub fn listed(&self) -> Vec<String> {
        self.opened.iter().filter(|o| self.done.contains(&o.id) || o.path.join(fdl_core::remote::engine::FORMAT_FILE).fs_is_file()).map(|o| o.id.clone()).collect()
    }

    /// A path where libraries open that is in none of them: what the page still wrote into a library
    /// just closed or removed from the cloud (its marker, its metadata) before its folder left the
    /// sidebar. Kept, it would be a copy nobody sees, and the library opened again would find its
    /// name taken (`Notes (2)`).
    fn orphan(&self, p: &Path) -> bool { p.starts_with(&self.root) && p != self.root && !self.opened.iter().any(|o| p.starts_with(&o.path)) }

    /// Folders where libraries open that belong to none of them (left by builds that took the
    /// page's late writes in, see [`Worker::orphan`]) go, at start.
    pub fn tidy(&mut self) {
        for d in vfs::read_dir(&self.root).into_iter().flatten().flatten().map(|e| e.path()) {
            if self.orphan(&d) { let _ = if d.fs_is_dir() { vfs::remove_dir_all(&d) } else { vfs::remove_file(&d) }; }
        }
    }

    fn folder_of(&self, p: &Path) -> Option<&Opened> { self.opened.iter().find(|o| p.starts_with(&o.path) && p != o.path) }

    pub fn ver(&self, p: &Path) -> u64 { self.gens.get(p).copied().unwrap_or(0) }

    /// The page has every change up to generation `ver`.
    pub fn ack(&mut self, ver: u64) {
        for v in self.replaced.values_mut() { v.retain(|(g, _)| *g > ver) }
        self.replaced.retain(|_, v| !v.is_empty());
    }

    /// Whether `p` (as the page last saw it) is still waiting for the page to take a change.
    fn pending(&self, p: &Path) -> bool { self.replaced.contains_key(p) }

    /// The page's edits, in the order made. Files whose result differs from the page's (merged
    /// with a change it hadn't got yet) go back to it with the next [`Worker::for_page`].
    pub fn apply(&mut self, edits: Vec<Edit>) -> Result<()> {
        for mut e in edits {
            e.path = self.moved(&e.path);
            if self.private(&e.path) || e.path.parent().is_none() || self.orphan(&e.path) { continue }
            self.from_page.insert(e.path.clone());
            let in_folder = self.folder_of(&e.path).is_some();
            if e.dir || (e.bytes.is_none() && e.path.fs_is_dir()) {
                // A folder made, or removed (with what is in it): changes the page hasn't got stay.
                if e.bytes.is_some() { vfs::create_dir_all(&e.path).map_err(other)?; continue }
                if !e.path.fs_is_dir() { let _ = vfs::remove_file(&e.path); continue }
                let kept: Vec<PathBuf> = self.replaced.keys().filter(|p| p.starts_with(&e.path) && p.fs_is_file()).cloned().collect();
                if kept.is_empty() { let _ = vfs::remove_dir_all(&e.path); continue }
                for f in files_under(&e.path) { if !kept.contains(&f) { let _ = vfs::remove_file(&f); } }
                self.resend.extend(kept);
                continue
            }
            let current = self.ver(&e.path);
            if !in_folder || e.ver >= current || !self.pending(&e.path) {
                match &e.bytes {
                    Some(b) => { if let Some(d) = e.path.parent() { vfs::create_dir_all(d).map_err(other)? } vfs::write(&e.path, b).map_err(other)? }
                    None => { let _ = vfs::remove_file(&e.path); }
                }
                continue
            }
            self.merge_crossed(&e)?;
        }
        Ok(())
    }

    /// An edit made on generation `e.ver` of a file the worker has changed since.
    fn merge_crossed(&mut self, e: &Edit) -> Result<()> {
        let base = self.replaced.get(&e.path).and_then(|v| v.iter().find(|(g, _)| *g > e.ver)).and_then(|(_, b)| b.clone());
        let theirs = vfs::read(&e.path).ok();
        self.resend.insert(e.path.clone());
        let (ours, theirs) = match (&e.bytes, theirs) {
            // Changed here and removed there, or the other way round: the change stays.
            (None, _) => return Ok(()),
            (Some(o), None) => return vfs::write(&e.path, o).map_err(other),
            (Some(o), Some(t)) => (o, t),
        };
        let o = self.folder_of(&e.path).cloned().expect("in a folder");
        let rel = e.path.strip_prefix(&o.path).expect("under it").to_string_lossy().replace('\\', "/");
        match merge_file::merge_file(base.as_deref(), ours, &theirs, Kind::of_name(&rel)) {
            FileMerge::Clean(m) => vfs::write(&e.path, m).map_err(other),
            FileMerge::Conflicts { merged, regions, theirs } => {
                vfs::write(&e.path, &merged).map_err(other)?;
                let device = self.api().log(&o.id, 1).ok().and_then(|l| l.commits.into_iter().next()).map(|c| c.device_name).unwrap_or_default();
                conflict::save(&self.home.data, &o.id, &conflict::from_found(&rel, &merged, &theirs, &regions, &device, now())).map(|_| ())
            }
        }
    }

    /// A first download's next files to fetch ahead, side by side, before its next step ([`Ahead`]):
    /// none once the library has synced. The engine's next batches, whole, up to `room` bytes (less
    /// what is already waiting; one batch at least), in its order (the library's records, the pages,
    /// the pictures last), in requests of at most 32 files and about 4 MB; larger files the engine
    /// fetches itself, in pieces, and files already in the folder (a step that came) not again.
    pub fn ahead(&self, id: &str, room: u64) -> Result<Ahead> {
        let link = self.home.load().link(id).cloned().ok_or_else(|| Error::NotFound(format!("{id} isn't open here")))?;
        let none = Ahead { url: String::new(), headers: vec![], groups: vec![] };
        let state = fdl_core::remote::engine::State::load(&self.home.state_dir(&link.key))?;
        // Synced already, or the folder's state another library's (the engine starts over: none yet).
        if state.commit.is_some() || !state.repo.is_empty() && state.repo != link.library { return Ok(none) }
        let room = room.saturating_sub(self.home.ahead.bytes());
        let run = self.run()?;
        let remote = run.remote(&link.library)?;
        let Some(head) = remote.head("main")? else { return Ok(none) };
        use fdl_core::remote::engine::{BATCH_BYTES, BATCH_COUNT, BATCH_SMALL};
        let mut tree: Vec<_> = remote.tree(&head)?.into_iter().filter(|e| fdl_core::remote::engine::synced(&e.path)).collect();
        tree.sort_by(|a, b| a.path.cmp(&b.path));
        tree.sort_by_key(|e| fdl_core::remote::engine::take_order(&e.path));
        // The engine's batches as it will make them (`engine::round`), whole ones only, up to the room
        // (one at least): a step ends once what came ahead is taken, so it ends at a batch's end.
        let picture = fdl_core::remote::engine::attachment;
        let mut batches: Vec<(Vec<(String, u64)>, u64)> = vec![];
        let (mut cur, mut size, mut last, mut seen): (Vec<(String, u64)>, u64, Option<bool>, HashSet<String>) = (vec![], 0, None, HashSet::new());
        for e in tree {
            if e.size > BATCH_SMALL || link.path.join(&e.path).fs_exists() || self.home.ahead.has(&e.sha) || !seen.insert(e.sha.clone()) { continue }
            let turn = last.is_some_and(|l| l != picture(&e.path));
            if !cur.is_empty() && (turn || cur.len() == BATCH_COUNT || size + e.size > BATCH_BYTES) { batches.push((std::mem::take(&mut cur), size)); size = 0 }
            last = Some(picture(&e.path));
            cur.push((e.sha, e.size));
            size += e.size;
        }
        if !cur.is_empty() { batches.push((cur, size)) }
        let mut groups: Vec<Vec<String>> = vec![];
        let mut all = 0;
        for (batch, bytes) in batches {
            if all > 0 && all + bytes > room { break }
            all += bytes;
            // Each batch in requests of at most 32 files (the service reads 32 a request) and about 4 MB.
            let (mut g, mut n): (Vec<String>, u64) = (vec![], 0);
            for (sha, size) in batch {
                if !g.is_empty() && (g.len() == 32 || n + size > 4 << 20) { groups.push(std::mem::take(&mut g)); n = 0 }
                g.push(sha);
                n += size;
            }
            if !g.is_empty() { groups.push(g) }
        }
        let headers = vec![(api::H_PROTOCOL.to_string(), api::PROTOCOL.to_string()), (api::H_APP.to_string(), run.app.clone()), ("Content-Type".into(), "application/json".into())];
        Ok(Ahead { url: format!("{}/v1/objects/batch", self.home.base), headers, groups })
    }

    /// One sync of library `id` (`edit`: right after edits here, one request when nothing moved).
    /// A first download stops after about `budget` ms (`more`), so the script can keep what came
    /// in OPFS (a reload goes on from there) and let other libraries and the page's edits have a
    /// turn; `progress` hears how it goes meanwhile (the script posts it to the page).
    pub fn sync(&mut self, id: &str, edit: bool, budget: Option<u64>, progress: &dyn Fn(&SyncState)) -> Synced {
        let prev = self.states.get(id).cloned().unwrap_or_default();
        let last = RefCell::new(None);
        let started = now();
        // Fetched ahead (`ahead`): the step ends once that is all taken, and the next fetches more
        // side by side, rather than going on one request at a time.
        let ahead = self.home.ahead.clone();
        let primed = ahead.bytes() > 0;
        let stop = || budget.is_some_and(|b| now() >= started + b) || primed && ahead.bytes() == 0;
        let on = |phase: Phase, done: u64, total: u64, bytes: Option<(u64, u64)>| {
            if total == 0 || phase != Phase::FirstDownload { return }
            let s = SyncState::Syncing { phase, done, total, bytes };
            progress(&s);
            *last.borrow_mut() = Some(s);
        };
        let r = self.sync_inner(id, edit, &stop, &on);
        // Stopped at its time: still downloading, as far as it got.
        if let Ok(((Done::Paused { .. }, _), n)) = &r {
            let state = last.into_inner().unwrap_or(SyncState::Syncing { phase: Phase::FirstDownload, done: 0, total: 0, bytes: None });
            self.failures.insert(id.into(), 0);
            self.states.insert(id.into(), state.clone());
            // Ended with what was fetched ahead taken but nothing written: not a step that came (a
            // failure reads as a pause here); tried again later, not straight away over and over.
            if primed && *n == 0 { return Synced { state, retry_in: Some(5_000), signed_out: false, changed: 0, more: false } }
            return Synced { state, retry_in: None, signed_out: false, changed: *n, more: true }
        }
        if r.is_ok() { self.done.insert(id.into()); }
        // What was fetched ahead and not wanted after all (the files were here) isn't kept.
        if primed { self.home.ahead.clear() }
        let failures = self.failures.entry(id.into()).or_default();
        let retry_in = match &r { Ok(_) => { *failures = 0; None } Err(e) => { *failures += 1; local::retry_at(e, *failures).map(|t| t.saturating_sub(now())) } };
        let signed_out = matches!(r, Err(Error::Auth(_)));
        let changed = r.as_ref().map_or(0, |(_, n)| *n);
        let state = local::folder_state(&prev, &r.map(|(d, _)| d));
        let state = match (&state, prev) { (SyncState::Attention(fdl_core::remote::cloud::status::Reason::Other { .. }), p) if *failures < 3 && !matches!(p, SyncState::Off) => p, (s, _) => s.clone() };
        self.home.set_last_state(id, &state);
        self.states.insert(id.into(), state.clone());
        Synced { state, retry_in, signed_out, changed, more: false }
    }

    fn sync_inner(&mut self, id: &str, edit: bool, stop: &dyn Fn() -> bool, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<((Done, Outcome), usize)> {
        let mut link = self.home.load().link(id).cloned().ok_or_else(|| Error::NotFound(format!("{id} isn't open here")))?;
        // The folder is Quiet's own, made empty for the library: files in it before the first sync
        // finished are a download cut short (a reload) or edits made meanwhile, put together with
        // the library (libraries opened before this was so are linked with `merge: false`).
        link.merge = true;
        let dir = Dir(link.path.clone());
        let folder = Noting { dir: &dir, before: RefCell::default() };
        let r = { let run = self.run()?; local::sync_in(&run, &link, &folder, edit, stop, progress) };
        // Whatever went in, even if the sync failed after writing: each write a new generation.
        let before = folder.before.into_inner();
        let n = before.len();
        for (rel, was) in before {
            let ver = self.next_ver;
            self.next_ver += 1;
            let p = link.path.join(&rel);
            self.gens.insert(p.clone(), ver);
            self.replaced.entry(p).or_default().push((ver, was));
        }
        r.map(|o| (o, n))
    }

    /// Which of the journal's paths go to the page: not the worker's own, and not what the
    /// page itself just wrote (unless the worker changed it on the way). Forgets both lists.
    pub fn for_page(&mut self, journal: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = journal.into_iter().filter(|p| !self.private(p) && (!self.from_page.contains(p) || self.resend.contains(p))).collect();
        for p in self.resend.drain() { if !out.contains(&p) { out.push(p) } }
        self.from_page.clear();
        out
    }

    fn remote(&self, lib: &str) -> Result<QuietCloud> { self.run()?.remote(lib) }

    pub fn history(&self, lib: &str, path: &str) -> Result<Vec<FileVersion>> {
        // An encrypted folder's versions are worked out here: the service has no paths to ask about.
        #[cfg(not(target_family = "wasm"))]
        if self.home.is_encrypted(lib) {
            let src = fdl_core::remote::cloud::history::CloudHistory::new(&self.run()?, self.api(), lib, None)?;
            return fdl_core::history_ops::Past::versions(&src, path).map_err(|e| Error::Other(e.to_string()))
        }
        #[cfg(target_family = "wasm")]
        if self.home.is_encrypted(lib) { let _ = path; return Err(Error::Other("an encrypted folder's versions aren't shown on the web yet".into())) }
        self.api().history(lib, path)
    }
    pub fn version(&self, lib: &str, sha: &str) -> Result<Vec<u8>> { self.remote(lib)?.blob(sha) }
    pub fn version_at(&self, lib: &str, commit: &str, path: &str) -> Result<Vec<u8>> { local::version(&self.run()?, lib, commit, path) }

    /// Deletes `id` from the cloud (restorable for 30 days from the account page), and here.
    pub fn remove(&mut self, id: &str) -> Result<()> { self.api().remove(id)?; self.close(id) }
}

/// The folder, noting what each file was before sync first wrote or removed it.
struct Noting<'a> { dir: &'a Dir, before: RefCell<BTreeMap<String, Option<Vec<u8>>>> }

impl Noting<'_> {
    fn note(&self, path: &str) { if !self.before.borrow().contains_key(path) { let was = self.dir.read(path).ok(); self.before.borrow_mut().insert(path.into(), was); } }
}

impl Folder for Noting<'_> {
    fn list(&self) -> Result<Vec<Local>> { self.dir.list() }
    fn read(&self, path: &str) -> Result<Vec<u8>> { self.dir.read(path) }
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> { self.note(path); self.dir.write(path, bytes) }
    fn remove(&self, path: &str) -> Result<()> { self.note(path); self.dir.remove(path) }
    fn exists(&self, path: &str) -> bool { self.dir.exists(path) }
}

/// Every file under `dir`.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let Ok(rd) = vfs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.fs_is_dir() { out.extend(files_under(&p)) } else { out.push(p) }
    }
    out
}

/// A file for [`zip_stored`]: its name in the zip, contents, and when it was last changed (Unix seconds; 0: unknown).
pub struct ZipFile { pub name: String, pub bytes: Vec<u8>, pub time: u64 }

/// A time as a zip entry has it (MS-DOS: local, to two seconds, from 1980): (time, date); 0 for none.
fn dos_time(secs: u64) -> (u16, u16) {
    if secs == 0 { return (0, 0) }
    let (y, mo, d, h, mi) = fdl_core::time::civil(secs);
    if y < 1980 { return (0, (1 << 5) | 1) }
    (((h << 11) | (mi << 5) | ((secs % 60) as u32 / 2)) as u16, ((((y - 1980).min(127) as u32) << 9) | (mo << 5) | d) as u16)
}

/// A zip of `files`, stored as they are: they're few, and opened anywhere.
pub fn zip_stored(files: &[ZipFile]) -> Vec<u8> {
    fn crc32(b: &[u8]) -> u32 {
        let mut c = !0u32;
        for &x in b { c ^= x as u32; for _ in 0..8 { c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 } } }
        !c
    }
    let (mut out, mut central) = (Vec::new(), Vec::new());
    let le16 = |v: &mut Vec<u8>, n: u16| v.extend_from_slice(&n.to_le_bytes());
    let le32 = |v: &mut Vec<u8>, n: u32| v.extend_from_slice(&n.to_le_bytes());
    for ZipFile { name, bytes, time } in files {
        let (crc, size, at) = (crc32(bytes), bytes.len() as u32, out.len() as u32);
        let (t, d) = dos_time(*time);
        // Version 2.0, bit 11: the name is UTF-8; stored; its time.
        for (v, central_) in [(&mut out, false), (&mut central, true)] {
            le32(v, if central_ { 0x0201_4b50 } else { 0x0403_4b50 });
            if central_ { le16(v, 20) }
            for n in [20, 0x0800, 0, t, d] { le16(v, n) }
            for n in [crc, size, size] { le32(v, n) }
            le16(v, name.len() as u16); le16(v, 0);
            if central_ { for n in [0, 0, 0] { le16(v, n) } le32(v, 0); le32(v, at) }
            v.extend_from_slice(name.as_bytes());
        }
        out.extend_from_slice(bytes);
    }
    let (start, len) = (out.len() as u32, central.len() as u32);
    out.extend(central);
    le32(&mut out, 0x0605_4b50);
    for n in [0, 0, files.len() as u16, files.len() as u16] { le16(&mut out, n) }
    le32(&mut out, len); le32(&mut out, start); le16(&mut out, 0);
    out
}

/// A library's name as a folder name: no separators or names a system refuses.
fn sanitize(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c }).collect();
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() || s == "." || s == ".." { "Quiet".into() } else { s }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
