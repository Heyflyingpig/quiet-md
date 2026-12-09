//! 本机对象库 (docs/design/history-and-sync.md §5.1): a top-level folder's own history,
//! in the objects cloud sync uses (`remote::cloud::object`: the same kinds, encodings
//! and ids), kept in the folder itself at `.quiet/objects/` so it goes wherever the
//! folder goes (a copy, iCloud, Dropbox).
//!
//! Two kinds of file, so a sync drive never sees one file changed on two devices:
//! - objects, written once and never changed: `<aa>/<the other 38>`, git's loose
//!   format (zlib over `"<kind> <length>\0"` and the bytes), checked against the
//!   id when read. Two devices writing one object write the same bytes.
//! - each device's own state, `heads/<device id>.json`: its head, the paths changed
//!   since (the commit in progress), its named versions. Only that device writes it.
//!
//! The history shown is every device's line put together by time (`log`), a commit
//! two devices both reach (synced) once. A file past [`BLOB_LIMIT`] is recorded by id
//! only: its current contents are on disk, older ones in the cloud when it syncs.
//! Nothing here decides when to record: the library calls [`Objects::note`] for what it
//! wrote and [`Objects::commit_pending`] when a stretch of work ends.

use crate::remote::Sha;
use crate::remote::cloud::object::{Commit, Item, ItemKind, Kind, Node, OBJECT_VERSION, decode_tree, object_sha};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// The folder under `.quiet/`.
pub const DIR: &str = "objects";
/// Files past this keep their id only (as the snapshots' limit was).
pub const BLOB_LIMIT: u64 = 20 << 20;
/// Saves of one device this close after its last commit join it (the commit in progress).
pub const WINDOW_MS: u64 = 5 * 60_000;
/// Quiet's own saves make a commit at most this often while you write (`due`); the rest waits, noted,
/// for the next one or for the folder to close. An agent's writes are a commit each time.
pub const COMMIT_EVERY_MS: u64 = 60_000;

/// A device's own file: `heads/<device id>.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<Sha>,
    /// The head may still take this device's next saves (`WINDOW_MS`); a named or pushed one may not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Paths written since the head, to go into the next commit.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pending: BTreeSet<String>,
    /// 命名版本: commit → name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<Sha, String>,
    /// When the head was last written (ms): `due` paces commits by it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub at: u64,
}

fn is_zero(n: &u64) -> bool { *n == 0 }

/// Who a commit's writers are: its `Quiet-By:` lines' (writer, batch); none for yours alone.
fn writers_of(message: &str) -> BTreeSet<(String, String)> { crate::writers::parse(message).into_iter().map(|(w, b, _)| (w, b)).collect() }

/// One top-level folder's object store, as one device writes it.
pub struct Objects { dir: PathBuf, root: PathBuf, device: String, device_name: String }

/// A baseline's message: the files as they were when the history began.
pub const BASELINE: &str = "Quiet-Baseline";

/// Paths never recorded: the store itself and the older history.
pub fn recorded(rel: &str) -> bool {
    !(rel.starts_with(".quiet/objects/") || rel.starts_with(".quiet/history/") || rel.starts_with(".quiet/history-trash/") || rel.is_empty())
}

impl Objects {
    /// The store of the folder at `root` (its `.quiet/` is `quiet_dir`), as `device` writes it.
    pub fn at(root: &Path, quiet_dir: &Path, device: &str, device_name: &str) -> Objects {
        Objects { dir: quiet_dir.join(DIR), root: root.to_path_buf(), device: device.into(), device_name: device_name.into() }
    }

    fn path(&self, sha: &str) -> PathBuf { self.dir.join(&sha[..2]).join(&sha[2..]) }

    /// Here and readable (an iCloud placeholder isn't: `.<name>.icloud` beside where it would be).
    pub fn has(&self, sha: &str) -> bool { sha.len() == 40 && crate::vfs::metadata(self.path(sha)).is_ok() }

    /// Writes an object unless it is here; its id.
    pub fn put(&self, kind: Kind, bytes: &[u8]) -> Result<Sha> {
        let sha = object_sha(kind, bytes);
        if self.has(&sha) { return Ok(sha) }
        let mut raw = format!("{} {}\0", kind.name(), bytes.len()).into_bytes();
        raw.extend_from_slice(bytes);
        let p = self.path(&sha);
        crate::vfs::create_dir_all(p.parent().unwrap())?;
        crate::store::write_atomic(&p, &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6))?;
        Ok(sha)
    }

    /// An object's kind and bytes; None when it isn't here (or doesn't match its id: a damaged copy).
    pub fn get(&self, sha: &str) -> Option<(Kind, Vec<u8>)> {
        if sha.len() != 40 { return None }
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&crate::vfs::read(self.path(sha)).ok()?).ok()?;
        let nul = raw.iter().position(|&b| b == 0)?;
        let (kind, len) = std::str::from_utf8(&raw[..nul]).ok()?.split_once(' ')?;
        let (kind, bytes) = (Kind::parse(kind)?, raw[nul + 1..].to_vec());
        (len.parse::<usize>().ok()? == bytes.len() && object_sha(kind, &bytes) == sha).then_some((kind, bytes))
    }

    pub fn tree(&self, sha: &str) -> Result<Vec<Item>> {
        match self.get(sha) { Some((Kind::Tree, b)) => Ok(decode_tree(&b).map_err(|e| anyhow::anyhow!("{e}"))?), _ => anyhow::bail!("历史里缺少目录 {}", &sha[..sha.len().min(12)]) }
    }

    pub fn commit(&self, sha: &str) -> Option<Commit> {
        match self.get(sha) { Some((Kind::Commit, b)) => Commit::decode(&b).ok(), _ => None }
    }

    fn head_path(&self, device: &str) -> PathBuf { self.dir.join("heads").join(format!("{device}.json")) }

    /// `device`'s file (this device's when None); empty when there is none yet.
    pub fn head_file(&self, device: Option<&str>) -> HeadFile {
        crate::vfs::read(self.head_path(device.unwrap_or(&self.device))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// `f` with this device's file to itself: the app and an agent's `quiet` on one computer write the same one.
    fn locked<R>(&self, f: impl FnOnce() -> Result<R>) -> Result<R> {
        #[cfg(not(target_family = "wasm"))]
        let _lock = {
            let p = crate::store::local_data_dir().join("locks").join(format!("objects-{}.lock", &crate::sync_base::blob_sha(self.dir.to_string_lossy().as_bytes())[..16]));
            crate::vfs::create_dir_all(p.parent().unwrap())?;
            let f = crate::vfs::OpenOptions::new().create(true).truncate(false).write(true).open(&p)?;
            f.lock()?;
            f
        };
        f()
    }

    fn save_head(&self, h: &HeadFile) -> Result<()> {
        let p = self.head_path(&self.device);
        crate::vfs::create_dir_all(p.parent().unwrap())?;
        crate::store::write_atomic(&p, &serde_json::to_vec_pretty(h)?)
    }

    pub fn head(&self) -> Option<Sha> { self.head_file(None).head }

    /// `paths` (relative to the folder, `/` between parts) were written or removed: they go into the
    /// next commit. The device's file is written only when the set grows.
    pub fn note<S: AsRef<str>>(&self, paths: impl IntoIterator<Item = S>) -> Result<()> {
        let paths: Vec<String> = paths.into_iter().map(|p| p.as_ref().to_string()).filter(|p| recorded(p)).collect();
        if paths.is_empty() { return Ok(()) }
        self.locked(|| {
            let mut h = self.head_file(None);
            let n = h.pending.len();
            h.pending.extend(paths);
            if h.pending.len() == n { return Ok(()) }
            self.save_head(&h)
        })
    }

    /// Whether Quiet's own saves are due a commit now (`COMMIT_EVERY_MS` since the last).
    pub fn due(&self, now_ms: u64) -> bool { now_ms.saturating_sub(self.head_file(None).at) >= COMMIT_EVERY_MS }

    /// No device has a head yet: the history needs its starting point (`baseline`) before a commit.
    pub fn empty(&self) -> bool { self.heads().iter().all(|(_, h)| h.head.is_none()) }

    /// The starting point of a folder's history: every file as it is now, by id (`files`: path, blob id,
    /// size), their contents not copied (they're on disk; a file's older contents are kept when it
    /// changes, `keep`). Only when no device has begun one; None otherwise.
    pub fn baseline(&self, files: &[(String, Sha, u64)], now_ms: u64) -> Result<Option<Sha>> {
        self.locked(|| {
            if !self.empty() { return Ok(None) }
            let fetch = |s: &str| self.tree(s).map_err(|e| crate::remote::Error::Other(e.to_string()));
            let mut node = Node::default();
            for (rel, sha, size) in files.iter().filter(|f| recorded(&f.0)) { node.set(rel, Some(Item::file("", sha.clone(), *size, None)), &fetch).map_err(|e| anyhow::anyhow!("{e}"))?; }
            let mut trees = vec![];
            let tree = node.write(&mut trees);
            for (_, b) in &trees { self.put(Kind::Tree, b)?; }
            let mut h = self.head_file(None);
            let sha = self.put(Kind::Commit, &self.make(tree, None, now_ms, BASELINE).encode())?;
            (h.head, h.open, h.at) = (Some(sha.clone()), false, now_ms);
            self.save_head(&h)?;
            Ok(Some(sha))
        })
    }

    /// A file's contents about to be replaced, kept if its id is one the history names (`previous`
    /// is what a save read before writing): a baseline's file has its contents only from then.
    pub fn keep(&self, previous: &[u8]) -> Result<()> {
        if previous.len() as u64 > BLOB_LIMIT { return Ok(()) }
        self.put(Kind::Blob, previous).map(|_| ())
    }

    fn make(&self, tree: Sha, parent: Option<Sha>, time: u64, message: &str) -> Commit {
        Commit { v: OBJECT_VERSION, tree, parent, device: self.device.clone(), device_name: self.device_name.clone(), time, message: message.into(), enc: "none".into(), format: crate::store::FORMAT, app: format!("{}/{}", env!("CARGO_PKG_VERSION"), std::env::consts::OS) }
    }

    /// The newest head of any device (by its commit's time): where this device's first commit starts.
    fn newest_head(&self) -> Option<Sha> {
        self.heads().into_iter().filter_map(|(_, h)| h.head).filter_map(|s| self.commit(&s).map(|c| (c.time, s))).max().map(|(_, s)| s)
    }

    /// The paths noted since the last commit, as they are on disk now (one gone as a removal), as a
    /// commit; None when nothing changed. `message` names who wrote them (`writers::trailer`).
    pub fn commit_pending(&self, message: &dyn Fn(&[String]) -> String, now_ms: u64) -> Result<Option<Sha>> {
        self.locked(|| {
            let h = self.head_file(None);
            // Before the history has a starting point the paths wait: a commit of them alone would say the rest didn't exist.
            if h.pending.is_empty() || self.empty() { return Ok(None) }
            let mut changes = vec![];
            for rel in &h.pending {
                let p = self.root.join(rel);
                match crate::vfs::metadata(&p) {
                    Ok(m) if m.is_file() => changes.push((rel.clone(), Some(crate::vfs::read(&p).with_context(|| format!("读 {rel} 失败"))?))),
                    // A folder now (a page that became one): its files are noted on their own.
                    Ok(_) => {}
                    Err(_) => changes.push((rel.clone(), None)),
                }
            }
            self.record_locked(&changes, message, now_ms)
        })
    }

    /// One commit of `changes` (path → contents, None removed) on this device's head (the newest of
    /// any device's when it has none); the head's own when it is still open, as recent as `WINDOW_MS`
    /// and by the same writers (one stretch of work: its first commit's parent and time). `message`
    /// says who wrote the paths it is given (`writers::trailer`). None when the files are as they say.
    pub fn record(&self, changes: &[(String, Option<Vec<u8>>)], message: &dyn Fn(&[String]) -> String, now_ms: u64) -> Result<Option<Sha>> {
        self.locked(|| self.record_locked(changes, message, now_ms))
    }

    fn record_locked(&self, changes: &[(String, Option<Vec<u8>>)], message: &dyn Fn(&[String]) -> String, now_ms: u64) -> Result<Option<Sha>> {
        let mut h = self.head_file(None);
        let base = h.head.clone().or_else(|| self.newest_head());
        let head = base.as_ref().and_then(|s| self.commit(s).map(|c| (s.clone(), c)));
        let fetch = |s: &str| self.tree(s).map_err(|e| crate::remote::Error::Other(e.to_string()));
        let mut node = Node::open(head.as_ref().map(|(_, c)| c.tree.as_str()), &fetch).map_err(|e| anyhow::anyhow!("{e}"))?;
        for (rel, bytes) in changes {
            if !recorded(rel) { continue }
            let item = match bytes {
                Some(b) => {
                    let sha = if b.len() as u64 <= BLOB_LIMIT { self.put(Kind::Blob, b)? } else { crate::sync_base::blob_sha(b) };
                    Some(Item::file("", sha, b.len() as u64, None))
                }
                None => None,
            };
            node.set(rel, item, &fetch).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        let mut trees = vec![];
        let tree = node.write(&mut trees);
        for (_, b) in &trees { self.put(Kind::Tree, b)?; }
        h.pending.clear();
        if head.as_ref().is_some_and(|(_, c)| c.tree == tree) { self.save_head(&h)?; return Ok(None) }
        let changed = |from: Option<&str>| -> Result<Vec<String>> {
            let mut out = vec![];
            crate::remote::cloud::object::diff(from, Some(&tree), "", &fetch, &mut out).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(out.into_iter().map(|(p, _, _)| p).collect())
        };
        // The commit in progress takes it when the same writers wrote what it and this change hold.
        let mine = h.head.is_some() && h.open;
        let amend = match &head {
            Some((_, c)) if mine && c.device == self.device && c.message != BASELINE && now_ms.saturating_sub(c.time) < WINDOW_MS => {
                let from = c.parent.as_ref().and_then(|p| self.commit(p)).map(|p| p.tree);
                let m = message(&changed(from.as_deref())?);
                (writers_of(&m) == writers_of(&c.message)).then(|| (c.parent.clone(), c.time, m))
            }
            _ => None,
        };
        let (parent, time, m) = match amend {
            Some(a) => a,
            None => (head.as_ref().map(|(s, _)| s.clone()), now_ms, message(&changed(head.as_ref().map(|(_, c)| c.tree.as_str()))?)),
        };
        let sha = self.put(Kind::Commit, &self.make(tree, parent, time, &m).encode())?;
        (h.head, h.open, h.at) = (Some(sha.clone()), true, now_ms);
        self.save_head(&h)?;
        Ok(Some(sha))
    }

    /// The head takes no more saves: the next one starts a commit of its own (an agent's round ended, it was named or pushed).
    pub fn seal(&self) -> Result<()> {
        self.locked(|| {
            let mut h = self.head_file(None);
            if !h.open { return Ok(()) }
            h.open = false;
            self.save_head(&h)
        })
    }

    /// 命名版本: `commit` gets `name` (None takes it away), in this device's file.
    pub fn name(&self, commit: &str, name: Option<&str>) -> Result<()> {
        self.locked(|| {
            let mut h = self.head_file(None);
            match name { Some(n) => { h.names.insert(commit.into(), n.into()); } None => { h.names.remove(commit); } }
            if h.head.as_deref() == Some(commit) { h.open = false }
            self.save_head(&h)
        })
    }

    /// Every device's file: (device id, its file).
    pub fn heads(&self) -> Vec<(String, HeadFile)> {
        let Ok(rd) = crate::vfs::read_dir(self.dir.join("heads")) else { return vec![] };
        let mut out: Vec<(String, HeadFile)> = rd.flatten().filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let id = n.strip_suffix(".json")?.to_string();
            let h = serde_json::from_slice(&crate::vfs::read(e.path()).ok()?).ok()?;
            Some((id, h))
        }).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// Every device's names, put together.
    pub fn names(&self) -> BTreeMap<Sha, String> { self.heads().into_iter().flat_map(|(_, h)| h.names).collect() }

    /// The history: every commit some device's head reaches, oldest first (by time, then id); one
    /// whose objects aren't here (a device's line still syncing in) ends that line there.
    pub fn log(&self) -> Vec<(Sha, Commit)> {
        let mut seen = HashSet::new();
        let mut out = vec![];
        for (_, h) in self.heads() {
            let mut at = h.head;
            while let Some(s) = at {
                if !seen.insert(s.clone()) { break }
                let Some(c) = self.commit(&s) else { break };
                at = c.parent.clone();
                out.push((s, c));
            }
        }
        out.sort_by(|a, b| a.1.time.cmp(&b.1.time).then(a.0.cmp(&b.0)));
        out
    }

    #[cfg(not(target_family = "wasm"))]
    fn fetch(&self) -> impl Fn(&str) -> crate::remote::Result<Vec<Item>> + '_ { |s: &str| self.tree(s).map_err(|e| crate::remote::Error::Other(e.to_string())) }

    /// `path`'s item in tree `tree`.
    pub fn item_at(&self, tree: &str, path: &str) -> Option<Item> {
        let mut t = tree.to_string();
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let it = self.tree(&t).ok()?.into_iter().find(|it| it.name == *part)?;
            if i + 1 == parts.len() { return (it.kind == ItemKind::File).then_some(it) }
            if it.kind != ItemKind::Dir { return None }
            t = it.sha;
        }
        None
    }

    /// Contents by blob id: the store's, else a file on disk with that id (one past `BLOB_LIMIT`).
    pub fn blob(&self, sha: &str, path: Option<&str>) -> Option<Vec<u8>> {
        if let Some((Kind::Blob, b)) = self.get(sha) { return Some(b) }
        let b = crate::vfs::read(self.root.join(path?)).ok()?;
        (crate::sync_base::blob_sha(&b) == sha).then_some(b)
    }
}

#[cfg(not(target_family = "wasm"))]
mod past {
    use super::*;
    use crate::git_export::{Commit as Point, Source};
    use crate::history_ops::Past;
    use crate::remote::cloud::api::FileVersion;
    use std::collections::HashMap;

    impl Source for Objects {
        fn commits(&self) -> Result<Vec<Point>> {
            Ok(self.log().into_iter().map(|(id, c)| Point {
                author: crate::writers::parse(&c.message).first().map(|l| l.0.clone()).unwrap_or_default(),
                id, time_ms: c.time, device: c.device, device_name: c.device_name, message: c.message,
            }).collect())
        }
        fn files(&self, commit: &str) -> Result<BTreeMap<String, String>> {
            let c = self.commit(commit).with_context(|| format!("历史里缺少提交 {}", &commit[..commit.len().min(12)]))?;
            let mut items = vec![];
            crate::remote::cloud::object::walk(&c.tree, "", &self.fetch(), &mut items).map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(items.into_iter().map(|(p, it)| (p, it.sha)).collect())
        }
        fn blobs(&self, shas: &[String]) -> Result<HashMap<String, Vec<u8>>> {
            Ok(shas.iter().filter_map(|s| Some((s.clone(), self.blob(s, None)?))).collect())
        }
    }

    impl Past for Objects {
        fn changed(&self, a: Option<&str>, b: &str) -> Result<Vec<String>> {
            let tree = |s: &str| self.commit(s).map(|c| c.tree).with_context(|| format!("历史里缺少提交 {}", &s[..s.len().min(12)]));
            let (ta, tb) = (a.map(tree).transpose()?, tree(b)?);
            let mut out = vec![];
            crate::remote::cloud::object::diff(ta.as_deref(), Some(&tb), "", &self.fetch(), &mut out).map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut paths: Vec<String> = out.into_iter().map(|(p, _, _)| p).collect();
            paths.sort();
            paths.dedup();
            Ok(paths)
        }
        fn blob_at(&self, commit: &str, path: &str) -> Result<Option<String>> {
            let c = self.commit(commit).with_context(|| format!("历史里缺少提交 {}", &commit[..commit.len().min(12)]))?;
            Ok(self.item_at(&c.tree, path).map(|it| it.sha))
        }
        fn versions(&self, path: &str) -> Result<Vec<FileVersion>> {
            // Each commit whose file differs from its parent's: one version (a removal as `sha: None`).
            let mut out = vec![];
            for (id, c) in self.log().into_iter().rev() {
                let now = self.item_at(&c.tree, path);
                let before = c.parent.as_ref().and_then(|p| self.commit(p)).and_then(|p| self.item_at(&p.tree, path));
                if now.as_ref().map(|i| &i.sha) == before.as_ref().map(|i| &i.sha) { continue }
                out.push(FileVersion { commit: id, size: now.as_ref().and_then(|i| i.size).unwrap_or(0), sha: now.map(|i| i.sha), time: c.time, device_name: c.device_name });
            }
            Ok(out)
        }
        fn blob(&self, sha: &str) -> Result<Option<Vec<u8>>> { Ok(Objects::blob(self, sha, None)) }
    }
}

#[cfg(test)]
mod tests;
