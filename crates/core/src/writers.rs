//! Who wrote each file of a library since it last went to the cloud
//! (docs/design/history-and-sync.md §4): the commit's `Quiet-By:` trailer names
//! them, and a page open in Quiet whose save merges an agent's change names who
//! made it. `vfs`'s writes, renames and removals report here (`saw`); a
//! library's are held in memory while its write lock is held and kept, a batch
//! at a time, when it goes (`flush`): a move of a thousand files is one write.
//!
//! An agent's write (the CLI, MCP, a script) is noted under its name and its
//! batch (one per process: the round an undo takes back); one of Quiet's own
//! saves marks the file's note as yours too (an agent's change merged into a
//! page open there keeps its name); sync's own writes say nothing (`unrecorded`). The notes are in this computer's local
//! data (`writers/<library id>.json`), never in the library; a commit that
//! carried them takes them away (`committed`), and past `MAX` the oldest go.

#![cfg_attr(target_family = "wasm", allow(dead_code))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use serde::{Deserialize, Serialize};

/// Notes kept per library at most (a folder that never syncs keeps the newest).
pub const MAX: usize = 20_000;
pub const TRAILER: &str = "Quiet-By: ";
/// Quiet's own saves, as `provenance::Actor::writer_name` names them.
pub const YOU: &str = "你";
/// The person a commit from this computer is by (`set_person`: 你的资料's name), one line under the
/// `Quiet-By:` lines; the version history names them where it named the device alone or 你.
pub const PERSON: &str = "Quiet-Person: ";

static PERSON_NAME: Mutex<Option<String>> = Mutex::new(None);

/// Who this computer's own saves are by, from now on (None: no one named).
pub fn set_person(name: Option<String>) { *PERSON_NAME.lock().unwrap() = name.map(|n| clean(n.trim())).filter(|n| !n.is_empty()); }

/// The person `message` says it is by.
pub fn person(message: &str) -> Option<&str> { message.lines().find_map(|l| l.strip_prefix(PERSON)).map(str::trim).filter(|n| !n.is_empty()) }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op { Write(PathBuf), Remove(PathBuf), Rename(PathBuf, PathBuf) }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub batch: String,
    /// When (ms).
    pub t: u64,
    /// Removed (or moved away) by them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// Saved in Quiet since (the agent's change merged into a page open there, say): yours too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yours: bool,
}

pub type Notes = BTreeMap<String, Note>;

/// `synced`: sync's own writes, noted by no one but recorded in the folder's history (`objects`).
struct Root { dir: PathBuf, library: String, pending: Vec<Op>, synced: Vec<Op> }

static ON: AtomicBool = AtomicBool::new(false);
static ROOTS: Mutex<Vec<Root>> = Mutex::new(Vec::new());

thread_local! { static QUIET: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }

/// `dir`'s writes are noted from now on, as library `library`'s.
pub fn watch(dir: &Path, library: &str) {
    if library.is_empty() { return }
    let mut roots = ROOTS.lock().unwrap();
    if let Some(r) = roots.iter_mut().find(|r| r.dir == dir) { r.library = library.to_string(); return }
    roots.push(Root { dir: dir.to_path_buf(), library: library.to_string(), pending: vec![], synced: vec![] });
    ON.store(true, Ordering::Relaxed);
}

pub fn watching(dir: &Path) -> bool { ON.load(Ordering::Relaxed) && ROOTS.lock().unwrap().iter().any(|r| r.dir == dir) }

/// Run `f` without noting its writes (sync taking in another device's changes).
pub fn unrecorded<R>(f: impl FnOnce() -> R) -> R {
    QUIET.with(|q| q.set(q.get() + 1));
    struct Back;
    impl Drop for Back { fn drop(&mut self) { QUIET.with(|q| q.set(q.get().saturating_sub(1))) } }
    let _back = Back;
    f()
}

/// From `vfs`: a write that succeeded.
pub(crate) fn saw(op: Op) {
    if !ON.load(Ordering::Relaxed) { return }
    let quiet = QUIET.with(|q| q.get()) > 0;
    let mut roots = ROOTS.lock().unwrap();
    let path = match &op { Op::Write(p) | Op::Remove(p) => p, Op::Rename(a, b) => if roots.iter().any(|r| a.starts_with(&r.dir)) { a } else { b } };
    if let Some(r) = roots.iter_mut().find(|r| path.starts_with(&r.dir)) { if quiet { r.synced.push(op) } else { r.pending.push(op) } }
}

/// `p` relative to `dir`, `/`-separated; None for what isn't a library file (Quiet's own `.quiet/`, a temporary file).
fn rel(dir: &Path, p: &Path) -> Option<String> {
    let r = p.strip_prefix(dir).ok()?;
    let s = r.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    (!s.is_empty() && s != crate::store::INTERNAL && !s.starts_with(&format!("{}/", crate::store::INTERNAL)) && !temporary(&s)).then_some(s)
}

/// `write_atomic`'s `<file>.<uuid>.tmp`.
fn temporary(s: &str) -> bool { s.strip_suffix(".tmp").and_then(|t| t.rsplit_once('.')).is_some_and(|(_, id)| id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')) }

fn now_ms() -> u64 { web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// This process's batch: `QUIET_BATCH` when an agent or script names its round, else one for the process.
pub fn batch() -> String {
    static B: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    B.get_or_init(|| std::env::var("QUIET_BATCH").ok().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string())).clone()
}

fn under(key: &str, dir: &str) -> bool { key == dir || key.strip_prefix(dir).is_some_and(|r| r.starts_with('/')) }

/// The keys at `dir` or under it, found by range (keys are sorted), not by a walk of them all.
fn keys_under(notes: &Notes, dir: &str) -> Vec<String> {
    notes.range::<str, _>((std::ops::Bound::Included(dir), std::ops::Bound::Unbounded)).take_while(|(k, _)| k.starts_with(dir)).filter(|(k, _)| under(k, dir)).map(|(k, _)| k.clone()).collect()
}

/// Whether Quiet's own saves `ops` change `notes` (they only mark or take away notes).
pub fn affects(notes: &Notes, ops: &[(Op2, u64)]) -> bool {
    ops.iter().any(|(op, _)| match op {
        Op2::Write(p) => notes.get(p).is_some_and(|n| !n.yours || n.gone),
        Op2::Remove(p) | Op2::Rename(p, _) => !keys_under(notes, p).is_empty(),
    })
}

/// `ops` applied to `notes`: `who` (with `batch`) for an agent, None for Quiet's own saves.
pub fn apply(notes: &mut Notes, ops: &[(Op2, u64)], who: Option<(&str, &str)>) {
    let note = |t: u64, gone: bool| who.map(|(by, batch)| Note { by: by.to_string(), batch: batch.to_string(), t, gone, yours: false });
    for (op, t) in ops {
        match op {
            Op2::Write(p) => match note(*t, false) { Some(n) => { notes.insert(p.clone(), n); } None => if let Some(n) = notes.get_mut(p) { n.yours = true; n.gone = false } },
            Op2::Remove(p) => {
                for k in keys_under(notes, p) { notes.remove(&k); }
                if let Some(n) = note(*t, true) { notes.insert(p.clone(), n); }
            }
            Op2::Rename(a, b) => {
                // What was noted under the old place moves along.
                for k in keys_under(notes, a) { if let Some(n) = notes.remove(&k) { notes.insert(format!("{b}{}", &k[a.len()..]), n); } }
                if let Some(n) = note(*t, false) { notes.insert(b.clone(), n); }
                if let Some(n) = note(*t, true) { notes.insert(a.clone(), n); }
            }
        }
    }
    trim(notes);
}

/// Past `MAX`, the oldest go: picked in one pass (not a search for each), taken away together.
fn trim(notes: &mut Notes) {
    let over = notes.len().saturating_sub(MAX);
    if over == 0 { return }
    let mut by_time: Vec<(u64, &String)> = notes.iter().map(|(k, n)| (n.t, k)).collect();
    by_time.select_nth_unstable(over - 1);
    let old: Vec<String> = by_time[..over].iter().map(|(_, k)| (*k).clone()).collect();
    for k in old { notes.remove(&k); }
}

/// An `Op` relative to its library (a rename into or out of it is a write or a removal).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op2 { Write(String), Remove(String), Rename(String, String) }

fn relative(dir: &Path, op: &Op) -> Option<Op2> {
    Some(match op {
        Op::Write(p) => Op2::Write(rel(dir, p)?),
        Op::Remove(p) => Op2::Remove(rel(dir, p)?),
        Op::Rename(a, b) => match (rel(dir, a), rel(dir, b)) {
            (Some(a), Some(b)) => Op2::Rename(a, b),
            (None, Some(b)) => Op2::Write(b),
            (Some(a), None) => Op2::Remove(a),
            (None, None) => return None,
        },
    })
}

#[cfg(not(target_family = "wasm"))]
fn file(library: &str) -> PathBuf { crate::store::local_data_dir().join("writers").join(format!("{library}.json")) }

/// The notes last read or written, by library, with the file's time and size then:
/// read again only when another process (an agent's `quiet`) has written it since.
#[cfg(not(target_family = "wasm"))]
type Cached = std::collections::HashMap<String, (Option<(std::time::SystemTime, u64)>, std::sync::Arc<Notes>)>;
#[cfg(not(target_family = "wasm"))]
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

#[cfg(not(target_family = "wasm"))]
fn stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> { let m = std::fs::metadata(path).ok()?; Some((m.modified().ok()?, m.len())) }

/// `library`'s notes, from memory unless the file changed.
#[cfg(not(target_family = "wasm"))]
pub fn notes(library: &str) -> std::sync::Arc<Notes> {
    let path = file(library);
    let st = stamp(&path);
    if let Some((s, n)) = CACHE.lock().unwrap().as_ref().and_then(|c| c.get(library)) && *s == st { return n.clone() }
    let n: std::sync::Arc<Notes> = std::sync::Arc::new(st.and_then(|_| crate::vfs::read(&path).ok()).and_then(|b| serde_json::from_slice::<Notes>(&b).ok()).unwrap_or_default());
    CACHE.lock().unwrap().get_or_insert_default().insert(library.to_string(), (st, n.clone()));
    n
}

#[cfg(not(target_family = "wasm"))]
pub fn load(library: &str) -> Notes { (*notes(library)).clone() }

#[cfg(not(target_family = "wasm"))]
fn save(library: &str, notes: Notes) {
    let path = file(library);
    if notes.is_empty() { let _ = std::fs::remove_file(&path); } else {
        if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
        let Ok(b) = serde_json::to_vec(&notes) else { return };
        if unrecorded(|| crate::store::write_atomic(&path, &b)).is_err() { return }
    }
    CACHE.lock().unwrap().get_or_insert_default().insert(library.to_string(), (stamp(&path), std::sync::Arc::new(notes)));
}

/// Keep what `dir`'s writes since the last flush say, as the current actor's.
#[cfg(not(target_family = "wasm"))]
pub fn flush(dir: &Path) {
    if !ON.load(Ordering::Relaxed) { return }
    let (library, ops, synced) = {
        let mut roots = ROOTS.lock().unwrap();
        let Some(r) = roots.iter_mut().find(|r| r.dir == dir) else { return };
        if r.pending.is_empty() && r.synced.is_empty() { return }
        (r.library.clone(), std::mem::take(&mut r.pending), std::mem::take(&mut r.synced))
    };
    let actor = crate::provenance::actor();
    let t = now_ms();
    let ops: Vec<(Op2, u64)> = ops.iter().filter_map(|o| relative(dir, o)).map(|o| (o, t)).collect();
    let who = actor.kind.is_agent().then(|| actor.writer_name());
    match actor.kind {
        crate::provenance::ActorKind::Sync | crate::provenance::ActorKind::External => {}
        _ if ops.is_empty() => {}
        _ => {
            // Quiet's own saves only mark or take away notes: most touch none, and nothing is copied or written then.
            let held = notes(&library);
            if who.is_some() || affects(&held, &ops) {
                let mut n = (*held).clone();
                let b = batch();
                apply(&mut n, &ops, who.as_deref().map(|w| (w, b.as_str())));
                save(&library, n)
            }
        }
    }
    // The folder's own history (`objects`): what was written, as files now, by whom the notes say.
    let paths = |ops: &[Op2]| -> Vec<String> { ops.iter().flat_map(|o| match o { Op2::Write(p) | Op2::Remove(p) => vec![p.clone()], Op2::Rename(a, b) => vec![a.clone(), b.clone()] }).collect() };
    let ops: Vec<Op2> = ops.into_iter().map(|(o, _)| o).collect();
    let moves: Vec<(String, String)> = ops.iter().filter_map(|o| match o { Op2::Rename(a, b) => Some((a.clone(), b.clone())), _ => None }).collect();
    let theirs = paths(&synced.iter().filter_map(|o| relative(dir, o)).collect::<Vec<_>>());
    crate::objects::flushed(dir, &paths(&ops), &moves, &theirs, actor.kind, &|ps| trailer(&notes(&library), ps));
}
#[cfg(target_family = "wasm")]
pub fn flush(_dir: &Path) {}

/// Note `by` as having just written `rel` (a write this process didn't make itself).
#[cfg(not(target_family = "wasm"))]
pub fn note(library: &str, rel: &str, by: &str) {
    let mut notes = load(library);
    apply(&mut notes, &[(Op2::Write(rel.to_string()), now_ms())], Some((by, "")));
    save(library, notes);
}

/// Who last wrote `rel` as an agent, if it is noted (and not saved in Quiet since).
#[cfg(not(target_family = "wasm"))]
pub fn last_writer(library: &str, rel: &str) -> Option<String> { notes(library).get(rel).filter(|n| !n.gone && !n.yours).map(|n| n.by.clone()) }

/// The note that covers `path`: its own, or a folder's it was moved in with.
pub fn note_for<'a>(notes: &'a Notes, path: &str) -> Option<&'a Note> {
    let mut p = path;
    loop {
        if let Some(n) = notes.get(p) { return Some(n) }
        p = &p[..p.rfind('/')?];
    }
}

/// The trailer for a commit of `paths`: a `Quiet-By: <who>\t<batch>\t<path>…`
/// line for each writer and batch, the one with most files first; a noted
/// file saved in Quiet since is named under 你 too; paths nobody noted (yours,
/// another program's) aren't named. Tabs part them, as names and paths may hold spaces.
pub fn trailer(notes: &Notes, paths: &[String]) -> String {
    let mut by: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();
    for p in paths {
        let Some(n) = note_for(notes, p) else { continue };
        by.entry((n.by.clone(), n.batch.clone())).or_default().push(p);
        if n.yours { by.entry((YOU.to_string(), String::new())).or_default().push(p) }
    }
    let mut lines: Vec<_> = by.into_iter().collect();
    lines.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    lines.iter().map(|((who, batch), ps)| format!("{TRAILER}{}\t{}\t{}\n", clean(who), clean(batch), ps.join("\t"))).collect()
}

fn clean(s: &str) -> String { s.replace(['\t', '\n', '\r'], " ") }

/// A trailer line read back: (who, batch, paths).
pub fn parse(message: &str) -> Vec<(String, String, Vec<String>)> {
    message.lines().filter_map(|l| l.strip_prefix(TRAILER)).map(|l| {
        let mut parts = l.split('\t');
        let who = parts.next().unwrap_or("").to_string();
        let batch = parts.next().unwrap_or("").to_string();
        (who, batch, parts.map(str::to_string).collect())
    }).collect()
}

/// The library `dir` holds (its `.quiet/format.json` id), for the sync engine.
pub fn library_of(dir: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Marker { #[serde(default)] id: String }
    let b = crate::vfs::read(dir.join(crate::store::INTERNAL).join("format.json")).ok()?;
    serde_json::from_slice::<Marker>(&b).ok().map(|m| m.id).filter(|id| !id.is_empty())
}

/// `dir`'s trailer for a commit of `paths` (empty when nothing is noted).
#[cfg(not(target_family = "wasm"))]
pub fn trailer_for(dir: &Path, paths: &[String]) -> String {
    flush(dir);
    let mut t = library_of(dir).map(|l| trailer(&notes(&l), paths)).unwrap_or_default();
    if !paths.is_empty() && let Some(p) = PERSON_NAME.lock().unwrap().clone() { t += &format!("{PERSON}{p}\n") }
    t
}
#[cfg(target_family = "wasm")]
pub fn trailer_for(_dir: &Path, _paths: &[String]) -> String { String::new() }

/// A commit of `paths` landed: the notes it carried (made before `since`) go.
#[cfg(not(target_family = "wasm"))]
pub fn committed(dir: &Path, paths: &[String], since: u64) {
    let Some(l) = library_of(dir) else { return };
    let mut notes = load(&l);
    let before = notes.len();
    forget(&mut notes, paths, since);
    if notes.len() != before { save(&l, notes) }
}
#[cfg(target_family = "wasm")]
pub fn committed(_dir: &Path, _paths: &[String], _since: u64) {}

pub fn forget(notes: &mut Notes, paths: &[String], since: u64) {
    for p in paths {
        let mut k = p.as_str();
        loop {
            if notes.get(k).is_some_and(|n| n.t <= since) { notes.remove(k); }
            let Some(i) = k.rfind('/') else { break };
            k = &k[..i];
        }
    }
}

#[cfg(test)]
mod tests;
