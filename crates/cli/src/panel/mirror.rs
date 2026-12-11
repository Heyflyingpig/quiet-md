//! The panel's file system (integrations/codex/PANEL.md): the real files under the
//! mounts as virtual paths, what the last scan saw of each (version token, size,
//! time) and which client changed what since, so a long poll or a lock answers with
//! what that client hasn't seen. Writes check the token against a fresh `stat` first.
//! The disk is watched (FSEvents, inotify, ReadDirectoryChangesW): a change is looked at
//! where it happened, and the whole of it only now and then, outside the state lock (a
//! whole look at a library of 17,000 files takes ~60 ms, which every write waited for).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Small text files come with their bytes, the rest on first use (`/fs/read`).
const INLINE_MAX: u64 = 512 * 1024;
const REMOTE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "ico", "svg", "pdf", "mp3", "mp4", "m4a", "mov", "wav", "ogg", "webm", "avi", "mkv", "flac",
    "zip", "gz", "tgz", "tar", "7z", "rar", "xz", "bz2", "dmg", "sqlite", "sqlite3", "db", "qmdb", "ttf", "otf", "woff", "woff2"];
const LEASE: Duration = Duration::from_secs(30);
/// A whole look at the disk, besides the watched changes: what a watcher may have missed (none: every tick).
const WHOLE: Duration = Duration::from_secs(30);

pub struct Mount { pub virt: String, pub real: PathBuf, pub rw: bool, kind: MountKind, canon: PathBuf }
#[derive(Clone, Copy, PartialEq)]
enum MountKind { Top, Local, Settings }

/// What a scan saw at a path; `token` empty for folders.
#[derive(Clone, PartialEq)]
struct Seen { dir: bool, token: String, size: u64, mtime: u64 }

#[derive(Default)]
struct State {
    seen: BTreeMap<String, Seen>,
    seq: u64,
    /// The last change at each path: its seq and the client that made it (None: on disk).
    changed: HashMap<String, (u64, Option<String>)>,
}

/// What the watcher saw change since the last look: virtual paths, or everything (it lost track).
#[derive(Default)]
struct Dirty { paths: BTreeSet<String>, all: bool }

pub struct Mirror {
    pub mounts: Vec<Mount>,
    /// Names under the local data's `libraries/` and `locks/` that are these folders' (the rest are other libraries').
    keys: Vec<String>,
    /// Each top-level folder's virtual path and its names there, to find whose lock a lock file is.
    owners: Vec<(String, Vec<String>)>,
    state: Mutex<State>,
    dirty: Arc<Mutex<Dirty>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    whole_at: Mutex<Instant>,
    moved: Condvar,
    locks: Mutex<HashMap<(String, String), (fs::File, Instant)>>,
}

pub enum Fail { Forbidden, NotFound, Conflict(String), Bad(String), Io(String) }

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail { if e.kind() == std::io::ErrorKind::NotFound { Fail::NotFound } else { Fail::Io(e.to_string()) } }
}

/// A real path as the panel names it: as is on unix, `/C:/…` on Windows.
pub fn virt_of(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { format!("/{}", s.replace('\\', "/")) } else { s.into_owned() }
}

/// `<mtime ns>-<size>` of a file, `-` when there is none.
fn token_of(m: &fs::Metadata) -> String {
    let ns = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    format!("{ns}-{}", m.len())
}

fn seen_of(m: &fs::Metadata) -> Seen {
    let mtime = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    if m.is_dir() { Seen { dir: true, token: String::new(), size: 0, mtime } } else { Seen { dir: false, token: token_of(m), size: m.len(), mtime } }
}

/// The token the panel compares with: the file's now (`-` absent, empty for a folder).
fn token_now(real: &Path) -> String {
    match fs::symlink_metadata(real) { Ok(m) if m.is_dir() => String::new(), Ok(m) => token_of(&m), Err(_) => "-".into() }
}

/// Whether a file comes with its bytes (record kind 1).
fn inline(virt: &str, size: u64) -> bool {
    let ext = virt.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    size <= INLINE_MAX && !REMOTE_EXT.contains(&ext.as_str()) && !virt.contains("/.quiet/history/") && !virt.contains("/.quiet/trash/")
}

impl Mirror {
    /// `tops`: (key, folder); `local`: Quiet's local data; `settings`: its 应用级设置.
    pub fn new(tops: &[(String, PathBuf)], local: PathBuf, settings: PathBuf) -> Mirror {
        let mount = |virt: String, real: PathBuf, rw: bool, kind: MountKind| Mount { canon: fs::canonicalize(&real).unwrap_or_else(|_| real.clone()), virt, real, rw, kind };
        let mut mounts: Vec<Mount> = tops.iter().map(|(_, p)| mount(virt_of(p), p.clone(), true, MountKind::Top)).collect();
        mounts.push(mount("/tmp/quiet-md".into(), local, true, MountKind::Local));
        mounts.push(mount("/quiet-settings".into(), settings, false, MountKind::Settings));
        let (mut keys, mut owners) = (vec![], vec![]);
        for (k, p) in tops {
            let mut mine = vec![k.clone(), fdl_core::store::library_key(p)];
            let id = fs::read(p.join(fdl_core::store::INTERNAL).join("format.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["id"].as_str().map(str::to_string));
            mine.extend(id.filter(|s| !s.is_empty()));
            keys.extend(mine.iter().cloned());
            owners.push((virt_of(p), mine));
        }
        let m = Mirror { mounts, keys, owners, state: Mutex::new(State::default()), dirty: Arc::default(), watcher: Mutex::new(None), whole_at: Mutex::new(Instant::now()), moved: Condvar::new(), locks: Mutex::new(HashMap::new()) };
        // Watching before the first look: nothing changed meanwhile is missed.
        *m.watcher.lock().unwrap_or_else(|e| e.into_inner()) = m.watch();
        { let mut st = m.st(); m.apply(&mut st, None, None); }
        m
    }

    /// A watcher over every mount noting what changed in `dirty` (as virtual paths); None if one can't
    /// be had (then the disk is looked at whole every tick, as before there was one).
    fn watch(&self) -> Option<notify::RecommendedWatcher> {
        use notify::Watcher;
        let roots: Vec<(PathBuf, PathBuf, String)> = self.mounts.iter().map(|m| (m.canon.clone(), m.real.clone(), m.virt.clone())).collect();
        let dirty = self.dirty.clone();
        let mut w = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
            let mut d = dirty.lock().unwrap_or_else(|e| e.into_inner());
            let e = match r { Ok(e) => e, Err(_) => { d.all = true; return } };
            // inotify also reports reads: not a change
            if matches!(e.kind, notify::EventKind::Access(k) if k != notify::event::AccessKind::Close(notify::event::AccessMode::Write)) { return }
            if e.need_rescan() { d.all = true; return }
            for p in &e.paths {
                // the longest root holding it (a top-level folder can sit inside another)
                let hit = roots.iter().filter_map(|(c, r, v)| p.strip_prefix(c).or_else(|_| p.strip_prefix(r)).ok().map(|rest| (c.as_os_str().len(), v, rest))).max_by_key(|h| h.0);
                let Some((_, v, rest)) = hit else { continue };
                let rest = rest.to_string_lossy().replace('\\', "/");
                d.paths.insert(if rest.is_empty() { v.clone() } else { format!("{v}/{rest}") });
            }
        }).ok()?;
        for m in &self.mounts { if m.real.is_dir() && w.watch(&m.real, notify::RecursiveMode::Recursive).is_err() { return None } }
        Some(w)
    }

    fn st(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn cursor(&self) -> u64 { self.st().seq }

    /// The mount holding virtual path `p` and the real path; `..` and paths outside every mount are refused.
    pub fn resolve(&self, p: &str) -> Result<(&Mount, PathBuf), Fail> {
        if !p.starts_with('/') || p.split(['/', '\\']).any(|s| s == "..") || p.contains('\0') { return Err(Fail::Forbidden); }
        let p = p.trim_end_matches('/');
        let m = self.mounts.iter().filter(|m| p == m.virt || p.strip_prefix(m.virt.as_str()).is_some_and(|r| r.starts_with('/'))).max_by_key(|m| m.virt.len()).ok_or(Fail::Forbidden)?;
        let rest = p[m.virt.len()..].trim_start_matches('/');
        Ok((m, if rest.is_empty() { m.real.clone() } else { m.real.join(rest) }))
    }

    fn writable(&self, p: &str) -> Result<PathBuf, Fail> {
        let (m, real) = self.resolve(p)?;
        if !m.rw { return Err(Fail::Forbidden); }
        Ok(real)
    }

    /// Whether a scan lists `rel` (`/`-separated, under mount `m`): in a top-level folder, not inside
    /// folders the library never goes into; in local data, only these folders' own files.
    fn listed(&self, m: &Mount, rel: &str, name: &str, dir: bool, beside: &[String]) -> bool {
        match m.kind {
            MountKind::Top => !dir || name == fdl_core::store::INTERNAL || !fdl_core::shown::skips_dir(name, rel.rsplit('/').nth(1).unwrap_or(""), beside),
            MountKind::Local => match rel.split_once('/') {
                None => !dir || name == "libraries" || name == "locks",
                Some((top, rest)) => (top == "libraries" || top == "locks") && !rest.contains('/') && self.keys.iter().any(|k| rest.starts_with(&format!("{k}."))),
            },
            MountKind::Settings => true,
        }
    }

    /// Everything a scan lists under `real` (virtual `virt`, `rel` from the mount), into `out`.
    fn walk(&self, m: &Mount, real: &Path, virt: &str, rel: &str, out: &mut BTreeMap<String, Seen>) {
        let Ok(rd) = fs::read_dir(real) else { return };
        let all: Vec<(String, fs::DirEntry, fs::FileType)> = rd.flatten().filter_map(|e| { let t = e.file_type().ok()?; Some((e.file_name().into_string().ok()?, e, t)) }).collect();
        let names: Vec<String> = all.iter().map(|(n, ..)| n.clone()).collect();
        for (name, e, t) in all {
            // Links are not followed: a folder could reach outside the mount, or itself.
            if t.is_symlink() { continue; }
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if !self.listed(m, &r, &name, t.is_dir(), &names) { continue; }
            let Ok(md) = e.metadata() else { continue };
            let v = format!("{virt}/{name}");
            out.insert(v.clone(), seen_of(&md));
            if md.is_dir() { self.walk(m, &real.join(&name), &v, &r, out); }
        }
    }

    /// What the mounts hold under virtual path `under` (all of them: None).
    fn scan(&self, under: Option<&str>) -> BTreeMap<String, Seen> {
        let mut out = BTreeMap::new();
        for m in &self.mounts {
            let (real, virt, rel) = match under {
                None => (m.real.clone(), m.virt.clone(), String::new()),
                Some(p) => match self.resolve(p) {
                    Ok((mm, real)) if std::ptr::eq(mm, m) => {
                        let rel = p.trim_end_matches('/')[m.virt.len()..].trim_start_matches('/').to_string();
                        let Ok(md) = fs::symlink_metadata(&real) else { continue };
                        if !rel.is_empty() {
                            let name = rel.rsplit('/').next().unwrap_or("");
                            let beside: Vec<String> = real.parent().and_then(|d| fs::read_dir(d).ok()).map(|rd| rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
                            if md.file_type().is_symlink() || !self.listed(m, &rel, name, md.is_dir(), &beside) { continue; }
                        }
                        out.insert(p.trim_end_matches('/').to_string(), seen_of(&md));
                        if !md.is_dir() { continue; }
                        (real, p.trim_end_matches('/').to_string(), rel)
                    }
                    _ => continue,
                },
            };
            if under.is_none() { if let Ok(md) = fs::metadata(&real) { out.insert(virt.clone(), seen_of(&md)); } else { continue; } }
            self.walk(m, &real, &virt, &rel, &mut out);
        }
        out
    }

    /// Bring what was seen under `under` (all: None) up to the disk; changes are `client`'s (None: from elsewhere).
    fn apply(&self, st: &mut State, under: Option<&str>, client: Option<&str>) {
        let now = self.scan(under);
        self.diff(st, under, now, client);
    }

    /// Bring what was seen under `under` to `now`, what a scan saw there.
    fn diff(&self, st: &mut State, under: Option<&str>, now: BTreeMap<String, Seen>, client: Option<&str>) {
        let inside = |k: &str| under.is_none_or(|u| { let u = u.trim_end_matches('/'); k == u || k.strip_prefix(u).is_some_and(|r| r.starts_with('/')) });
        // what starts with `under` sits together in the map: only that part of it is gone through
        let from = under.map_or(String::new(), |u| u.trim_end_matches('/').to_string());
        let gone: Vec<String> = st.seen.range(from.clone()..).map(|(k, _)| k).take_while(|k| k.starts_with(&from)).filter(|k| inside(k) && !now.contains_key(*k)).cloned().collect();
        let mut moved = !gone.is_empty();
        for k in gone { st.seen.remove(&k); st.seq += 1; let s = st.seq; st.changed.insert(k, (s, client.map(str::to_string))); }
        for (k, v) in now {
            if st.seen.get(&k) == Some(&v) { continue; }
            st.seq += 1;
            let s = st.seq;
            st.changed.insert(k.clone(), (s, client.map(str::to_string)));
            st.seen.insert(k, v);
            moved = true;
        }
        if moved { self.moved.notify_all(); }
    }

    /// What the watcher saw change, looked at where it happened (every tick, and under each lock).
    fn settle(&self, st: &mut State) {
        let paths = std::mem::take(&mut self.dirty.lock().unwrap_or_else(|e| e.into_inner()).paths);
        // a folder before what is in it: a new one is taken in whole, and then its files are known
        for p in paths { self.refresh(st, &p); }
    }

    /// A look at path `p` the watcher named: a file as it is now (or gone); a new folder whole; a folder
    /// already seen, its own time and what came into it or left (what is still there has events of its own).
    /// Nothing outside what a scan lists: its folder must be listed.
    fn refresh(&self, st: &mut State, p: &str) {
        let p = p.trim_end_matches('/');
        let root = self.mounts.iter().any(|m| m.virt == p);
        if !root && !p.rsplit_once('/').is_some_and(|(up, _)| st.seen.get(up).is_some_and(|s| s.dir)) { return }
        let Ok((_, real)) = self.resolve(p) else { return };
        // its folder's time moved with it, which the watcher doesn't tell
        if !root && let Some((up, _)) = p.rsplit_once('/') { self.restat(st, up); }
        let dir_now = fs::symlink_metadata(&real).is_ok_and(|m| m.is_dir());
        if !(dir_now && st.seen.get(p).is_some_and(|s| s.dir)) { return self.apply(st, Some(p), None) }
        let names: BTreeSet<String> = fs::read_dir(&real).map(|rd| rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
        let pre = format!("{p}/");
        let known: BTreeSet<String> = st.seen.range(pre.clone()..).take_while(|(k, _)| k.starts_with(&pre)).filter(|(k, _)| !k[pre.len()..].contains('/')).map(|(k, _)| k[pre.len()..].to_string()).collect();
        for n in known.symmetric_difference(&names) { self.apply(st, Some(&format!("{pre}{n}")), None); }
        self.restat(st, p);
    }

    /// A folder already seen, its own record as it is now (changed on disk).
    fn restat(&self, st: &mut State, p: &str) {
        if !st.seen.get(p).is_some_and(|s| s.dir) { return }
        let Ok((_, real)) = self.resolve(p) else { return };
        if let Ok(md) = fs::metadata(&real) && md.is_dir() && st.seen.get(p) != Some(&seen_of(&md)) {
            st.seq += 1;
            let n = st.seq;
            st.changed.insert(p.to_string(), (n, None));
            st.seen.insert(p.to_string(), seen_of(&md));
            self.moved.notify_all();
        }
    }

    /// Every tick: what the watcher saw; the whole disk now and then (every tick without a watcher, or
    /// when it lost track), scanned outside the state lock and taken in if nothing changed meanwhile
    /// (else tried again, under the lock the third time); expired leases are let go.
    pub fn rescan(&self) {
        let watched = self.watcher.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        let lost = std::mem::take(&mut self.dirty.lock().unwrap_or_else(|e| e.into_inner()).all);
        if !watched || lost || self.whole_at.lock().unwrap_or_else(|e| e.into_inner()).elapsed() >= WHOLE {
            for tries in 1.. {
                let seq = self.st().seq;
                // what the watcher noted until now is in what is seen next; what it notes from here, looked at again
                self.dirty.lock().unwrap_or_else(|e| e.into_inner()).paths.clear();
                let now = self.scan(None);
                let mut st = self.st();
                if st.seq != seq && tries < 3 { continue }
                let now = if st.seq != seq { self.scan(None) } else { now };
                self.diff(&mut st, None, now, None);
                break;
            }
            *self.whole_at.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        } else {
            let mut st = self.st();
            self.settle(&mut st);
        }
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        locks.retain(|_, (f, at)| { let keep = at.elapsed() < LEASE; if !keep { let _ = f.unlock(); } keep });
    }

    /// Records for `paths` as they are now (removed when not seen). The files that come with their bytes
    /// are read on several threads: a library's snapshot reads thousands (17,000 files, 48 MB: 1.5 s on one).
    fn records(&self, paths: Vec<(String, Option<Seen>)>) -> Vec<u8> {
        let wanted: Vec<usize> = paths.iter().enumerate().filter(|(_, (p, s))| s.as_ref().is_some_and(|s| !s.dir && inline(p, s.size))).map(|(i, _)| i).collect();
        let read = |i: &usize| self.resolve(&paths[*i].0).ok().and_then(|(_, real)| fs::read(real).ok());
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8).min(wanted.len() / 64 + 1);
        let mut bytes: HashMap<usize, Option<Vec<u8>>> = HashMap::with_capacity(wanted.len());
        if threads <= 1 { bytes.extend(wanted.iter().map(|i| (*i, read(i)))); } else {
            let chunk = wanted.len().div_ceil(threads);
            std::thread::scope(|sc| {
                let parts: Vec<_> = wanted.chunks(chunk).map(|c| sc.spawn(move || c.iter().map(|i| (*i, read(i))).collect::<Vec<_>>())).collect();
                for h in parts { if let Ok(v) = h.join() { bytes.extend(v); } }
            });
        }
        let mut out = vec![];
        for (i, (p, s)) in paths.into_iter().enumerate() {
            let put = |out: &mut Vec<u8>, kind: u8, token: &str, size: u64, mtime: u64| {
                out.push(kind);
                out.extend((p.len() as u32).to_le_bytes()); out.extend(p.as_bytes());
                out.extend((token.len() as u32).to_le_bytes()); out.extend(token.as_bytes());
                out.extend(size.to_le_bytes()); out.extend(mtime.to_le_bytes());
            };
            match s {
                None => put(&mut out, 3, "", 0, 0),
                Some(s) if s.dir => put(&mut out, 0, "", 0, s.mtime),
                Some(s) if inline(&p, s.size) => match bytes.remove(&i).flatten() {
                    // The bytes as read now: the token goes with them (a change since comes with the next look).
                    Some(b) => { put(&mut out, 1, &s.token, b.len() as u64, s.mtime); out.extend(b); }
                    None => put(&mut out, 3, "", 0, 0),
                },
                Some(s) => put(&mut out, 2, &s.token, s.size, s.mtime),
            }
        }
        out
    }

    /// Every file and folder, and the cursor it is as of.
    pub fn snapshot(&self) -> (Vec<u8>, u64) {
        let (list, seq) = { let st = self.st(); (st.seen.iter().map(|(k, v)| (k.clone(), Some(v.clone()))).collect(), st.seq) };
        (self.records(list), seq)
    }

    fn since(st: &State, client: &str, n: u64) -> Vec<(String, Option<Seen>)> {
        let mut v: Vec<(String, Option<Seen>)> = st.changed.iter().filter(|(_, (s, by))| *s > n && by.as_deref() != Some(client)).map(|(k, _)| (k.clone(), st.seen.get(k).cloned())).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// What changed after `n` that `client` didn't do, waiting up to `wait` for something; and the new cursor.
    pub fn changes(&self, client: &str, n: u64, wait: Duration) -> (Vec<u8>, u64) {
        let until = Instant::now() + wait;
        let mut st = self.st();
        loop {
            let list = Self::since(&st, client, n);
            let left = until.saturating_duration_since(Instant::now());
            if !list.is_empty() || left.is_zero() { let seq = st.seq; drop(st); return (self.records(list), seq); }
            st = self.moved.wait_timeout(st, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Fails unless the file at `real` is what the panel saw (`base`; `*`: anything).
    fn check(real: &Path, base: Option<&str>) -> Result<(), Fail> {
        let base = base.ok_or_else(|| Fail::Bad("base: the version token last seen".into()))?;
        let now = token_now(real);
        if base != "*" && base != now { return Err(Fail::Conflict(now)); }
        Ok(())
    }

    /// One write by `client` at `p`: done on disk under the state lock, then what it changed noted as the client's.
    fn write(&self, client: &str, at: &[&str], f: impl FnOnce() -> Result<(), Fail>) -> Result<(), Fail> {
        let mut st = self.st();
        f()?;
        for p in at {
            self.apply(&mut st, Some(p), Some(client));
            // Its folder's time moved with it: the client's doing too, not news for the next look.
            let up = p.trim_end_matches('/').rsplit_once('/').map(|(u, _)| u.to_string()).filter(|u| st.seen.contains_key(u));
            if let Some(up) = up && let Ok((_, real)) = self.resolve(&up) && let Ok(md) = fs::metadata(real) && st.seen.get(&up) != Some(&seen_of(&md)) {
                st.seq += 1;
                let n = st.seq;
                st.changed.insert(up.clone(), (n, Some(client.to_string())));
                st.seen.insert(up, seen_of(&md));
            }
        }
        Ok(())
    }

    pub fn put(&self, client: &str, p: &str, base: Option<&str>, bytes: &[u8]) -> Result<String, Fail> {
        let real = self.writable(p)?;
        self.write(client, &[p], || {
            Self::check(&real, base)?;
            let dir = real.parent().ok_or(Fail::Forbidden)?;
            if !dir.is_dir() { return Err(Fail::NotFound); }
            // A crash midway leaves a stray temporary file, never half of this one.
            let tmp = dir.join(format!(".{}.quiet-put-{}", real.file_name().unwrap_or_default().to_string_lossy(), uuid::Uuid::new_v4().simple()));
            let r = fs::File::create(&tmp).and_then(|mut f| { f.write_all(bytes)?; f.sync_all() }).and_then(|_| fs::rename(&tmp, &real));
            if r.is_err() { let _ = fs::remove_file(&tmp); }
            Ok(r?)
        })?;
        Ok(token_now(&real))
    }

    pub fn mkdir(&self, client: &str, p: &str) -> Result<(), Fail> {
        let real = self.writable(p)?;
        self.write(client, &[p], || match fs::create_dir(&real) { Err(_) if real.is_dir() => Ok(()), r => Ok(r?) })
    }

    pub fn remove(&self, client: &str, p: &str, base: Option<&str>) -> Result<(), Fail> {
        let real = self.writable(p)?;
        self.write(client, &[p], || { Self::check(&real, base)?; Ok(fs::remove_file(&real)?) })
    }

    pub fn rmdir(&self, client: &str, p: &str, all: bool) -> Result<(), Fail> {
        let real = self.writable(p)?;
        if self.mounts.iter().any(|m| m.real == real) { return Err(Fail::Forbidden); }
        self.write(client, &[p], || Ok(if all { fs::remove_dir_all(&real) } else { fs::remove_dir(&real) }?))
    }

    /// `base`: `to`'s token (`-` absent, `*` unchecked).
    pub fn rename(&self, client: &str, from: &str, to: &str, base: Option<&str>) -> Result<String, Fail> {
        let (a, b) = (self.writable(from)?, self.writable(to)?);
        if self.mounts.iter().any(|m| m.real == a || m.real == b) { return Err(Fail::Forbidden); }
        self.write(client, &[from, to], || {
            if fs::symlink_metadata(&a).is_err() { return Err(Fail::NotFound); }
            Self::check(&b, base)?;
            Ok(fs::rename(&a, &b)?)
        })?;
        Ok(token_now(&b))
    }

    /// The real path of file `p`, to read (a 数据表's, `/table/*`).
    pub fn real(&self, p: &str) -> Result<PathBuf, Fail> { Ok(self.resolve(p)?.1) }

    /// A change by `client` that `f` makes to the file at `p` through its real path (a 数据表's, with
    /// SQLite), under the state lock as every write; then what it answered and the file's record as
    /// it is now, for the client to take in (none when a scan doesn't list it).
    pub fn change<R>(&self, client: &str, p: &str, f: impl FnOnce(&Path) -> Result<R, Fail>) -> Result<(R, Vec<u8>), Fail> {
        let real = self.writable(p)?;
        let mut out = None;
        self.write(client, &[p], || { out = Some(f(&real)?); Ok(()) })?;
        let p = p.trim_end_matches('/').to_string();
        let seen = self.st().seen.get(&p).cloned();
        let rec = if seen.is_some() { self.records(vec![(p, seen)]) } else { vec![] };
        Ok((out.ok_or_else(|| Fail::Io("no answer".into()))?, rec))
    }

    pub fn read(&self, p: &str) -> Result<Vec<u8>, Fail> {
        let (_, real) = self.resolve(p)?;
        Ok(fs::read(real)?)
    }

    /// The real lock on file `p` for `client` (the desktop's and the CLI's), waiting up to `wait`;
    /// then a look at the disk and what changed after `since`. None: someone else held it throughout.
    pub fn lock(&self, client: &str, p: &str, since: u64, wait: Duration) -> Result<Option<(Vec<u8>, u64)>, Fail> {
        let real = self.writable(p)?;
        let key = (client.to_string(), p.to_string());
        let held = { let mut l = self.locks.lock().unwrap_or_else(|e| e.into_inner()); l.get_mut(&key).map(|(_, at)| *at = Instant::now()).is_some() };
        if !held {
            if let Some(d) = real.parent() { fs::create_dir_all(d)?; }
            let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&real)?;
            let until = Instant::now() + wait;
            loop {
                match f.try_lock() {
                    Ok(()) => break,
                    Err(fs::TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(15)),
                    Err(fs::TryLockError::WouldBlock) => return Ok(None),
                    Err(fs::TryLockError::Error(e)) => return Err(e.into()),
                }
            }
            self.locks.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (f, Instant::now()));
        }
        // The watcher tells a change a few ms after it is made (FSEvents): what was written just before the
        // lock was had is given that long to be told.
        if self.watcher.lock().unwrap_or_else(|e| e.into_inner()).is_some() { std::thread::sleep(Duration::from_millis(25)); }
        let mut st = self.st();
        // What changed on disk until now: what the watcher saw, and the library's own records (its
        // index, metadata) looked at whole, for a change the watcher hasn't told yet (its owner wrote
        // them under this lock just before letting go). Without a watcher, or one that lost track, all.
        let watched = self.watcher.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        if watched && !self.dirty.lock().unwrap_or_else(|e| e.into_inner()).all {
            self.settle(&mut st);
            let name = p.rsplit('/').next().unwrap_or("");
            for (top, names) in &self.owners {
                if names.iter().any(|k| name.starts_with(&format!("{k}."))) { self.apply(&mut st, Some(&format!("{top}/{}", fdl_core::store::INTERNAL)), None); }
            }
        } else {
            self.apply(&mut st, None, None);
            *self.dirty.lock().unwrap_or_else(|e| e.into_inner()) = Dirty::default();
        }
        let list = Self::since(&st, client, since);
        let seq = st.seq;
        drop(st);
        Ok(Some((self.records(list), seq)))
    }

    pub fn unlock(&self, client: &str, p: &str) {
        if let Some((f, _)) = self.locks.lock().unwrap_or_else(|e| e.into_inner()).remove(&(client.to_string(), p.to_string())) { let _ = f.unlock(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paths in records (PANEL.md), with their kinds.
    fn paths(b: &[u8]) -> Vec<(u8, String)> {
        let (mut at, mut out) = (0, vec![]);
        let u32_at = |at: &mut usize| { let n = u32::from_le_bytes(b[*at..*at + 4].try_into().unwrap()) as usize; *at += 4; n };
        while at < b.len() {
            let kind = b[at]; at += 1;
            let n = u32_at(&mut at); let p = String::from_utf8(b[at..at + n].to_vec()).unwrap(); at += n;
            let n = u32_at(&mut at); at += n;
            let size = u64::from_le_bytes(b[at..at + 8].try_into().unwrap()); at += 16;
            if kind == 1 { at += size as usize; }
            out.push((kind, p));
        }
        out
    }

    /// What changed on disk after `since`, as a client that changed nothing sees it, waiting for the watcher
    /// (up to 10 s: `changes` answers at once when anything is new, and FSEvents may bring the rest later).
    fn seen_after(m: &Mirror, since: u64, want: impl Fn(&[(u8, String)]) -> bool) -> (Vec<(u8, String)>, u64) {
        let mut all = vec![];
        for _ in 0..200 {
            m.rescan();
            let (b, n) = m.changes("x", since, Duration::from_millis(50));
            all = paths(&b);
            if want(&all) { return (all, n) }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("not seen: {all:?}")
    }

    /// Changes made elsewhere reach a client through the watcher: a new file, a changed one, a new folder
    /// with files in it, a removed one; nothing in a folder a library never goes into.
    #[test]
    fn watched_changes_reach_clients() {
        let d = std::env::temp_dir().join(format!("quiet-mirror-test-{}", uuid::Uuid::new_v4().simple()));
        let top = d.join("top");
        fs::create_dir_all(top.join("old")).unwrap();
        fs::write(top.join("a.md"), "a").unwrap();
        fs::write(top.join("old/b.md"), "b").unwrap();
        let m = Mirror::new(&[("k".into(), top.clone())], d.join("local"), d.join("settings"));
        let v = |rel: &str| format!("{}/{rel}", virt_of(&top));
        let (snap, start) = m.snapshot();
        assert!(paths(&snap).contains(&(1, v("old/b.md"))));
        fs::write(top.join("a.md"), "changed").unwrap();
        fs::write(top.join("c.md"), "c").unwrap();
        fs::create_dir_all(top.join("new/deep")).unwrap();
        fs::write(top.join("new/deep/d.md"), "d").unwrap();
        fs::create_dir_all(top.join("node_modules/x")).unwrap();
        fs::write(top.join("node_modules/x/e.md"), "e").unwrap();
        fs::remove_dir_all(top.join("old")).unwrap();
        let want = [(1, v("a.md")), (1, v("c.md")), (0, v("new")), (0, v("new/deep")), (1, v("new/deep/d.md")), (3, v("old")), (3, v("old/b.md"))];
        let (got, _) = seen_after(&m, start, |got| want.iter().all(|w| got.contains(w)));
        assert!(!got.iter().any(|(_, p)| p.contains("node_modules/x")), "{got:?}");
        // a client's own write is not news to it, and nothing else changed
        let (_, n) = m.changes("x", 0, Duration::ZERO);
        assert!(m.put("x", &v("c.md"), Some("*"), b"mine").is_ok());
        std::thread::sleep(Duration::from_millis(200));
        m.rescan();
        let (b, _) = m.changes("x", n, Duration::from_millis(100));
        assert!(paths(&b).iter().all(|(_, p)| p != &v("c.md")), "{:?}", paths(&b));
        let _ = fs::remove_dir_all(&d);
    }
}
