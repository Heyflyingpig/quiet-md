//! A library's cloud history as a [`git_export::Source`](crate::git_export::Source)
//! (history-and-sync.md §6): the commits the service still keeps (its log,
//! oldest first), their trees, and contents from the folder on disk when it
//! has them, else from the service. A content the service no longer has
//! (thinned history) is left out of the answer, so the export skips that commit.

use super::local::{Api, Run};
use super::object::ItemKind;
use crate::git_export::{Commit, Source};
use crate::remote::{Error, SyncRemote};
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

pub struct CloudHistory {
    api: Api,
    remote: super::QuietCloud,
    library: String,
    /// The synced folder: its files are the current contents, read instead of downloaded.
    folder: Option<PathBuf>,
    /// Blob id → path on disk, filled the first time contents are asked for.
    on_disk: Mutex<Option<HashMap<String, PathBuf>>>,
}

impl CloudHistory {
    pub fn new(run: &Run, api: Api, library: &str, folder: Option<PathBuf>) -> crate::remote::Result<Self> {
        Ok(CloudHistory { api, remote: run.remote(library)?, library: library.to_string(), folder, on_disk: Mutex::new(None) })
    }

    fn disk_index(&self) -> HashMap<String, PathBuf> {
        let mut out = HashMap::new();
        let Some(root) = &self.folder else { return out };
        fn walk(d: &std::path::Path, out: &mut HashMap<String, PathBuf>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let Ok(t) = e.file_type() else { continue };
                let n = e.file_name();
                if t.is_dir() { if n != ".git" { walk(&e.path(), out) } } else if t.is_file() && let Ok(b) = std::fs::read(e.path()) { out.insert(crate::sync_base::blob_sha(&b), e.path()); }
            }
        }
        walk(root, &mut out);
        out
    }
}

fn err(e: Error) -> anyhow::Error { anyhow::anyhow!("{e}") }

impl Source for CloudHistory {
    fn commits(&self) -> Result<Vec<Commit>> {
        let mut all = vec![];
        let mut before = None;
        loop {
            let page = self.api.log_before(&self.library, before, 500).map_err(err)?.commits;
            let n = page.len();
            before = page.last().map(|c| c.seq);
            all.extend(page);
            if n < 500 { break }
        }
        all.reverse();
        Ok(all.into_iter().map(|e| {
            let (device, _) = self.remote.author(&e.commit).unwrap_or_default();
            Commit { author: by(&e.message), id: e.commit, time_ms: e.time, device, device_name: e.device_name, message: e.message }
        }).collect())
    }

    fn files(&self, commit: &str) -> Result<BTreeMap<String, String>> {
        let mut out = BTreeMap::new();
        fn walk(r: &super::QuietCloud, sha: &str, prefix: &str, out: &mut BTreeMap<String, String>) -> std::result::Result<(), Error> {
            let items = r.tree_items(sha)?;
            if items.is_empty() && !prefix.is_empty() { out.insert(format!("{prefix}/"), String::new()); }
            for it in items {
                let p = if prefix.is_empty() { it.name.clone() } else { format!("{prefix}/{}", it.name) };
                match it.kind { ItemKind::File => { out.insert(p, it.sha); } ItemKind::Dir => walk(r, &it.sha, &p, out)? }
            }
            Ok(())
        }
        let root = self.remote.root(commit).map_err(err)?;
        walk(&self.remote, &root, "", &mut out).map_err(err)?;
        Ok(out)
    }

    fn blobs(&self, shas: &[String]) -> Result<HashMap<String, Vec<u8>>> {
        let mut out = HashMap::new();
        let mut rest = vec![];
        {
            let mut idx = self.on_disk.lock().unwrap();
            let idx = idx.get_or_insert_with(|| self.disk_index());
            for s in shas {
                match idx.get(s).and_then(|p| std::fs::read(p).ok()).filter(|b| crate::sync_base::blob_sha(b) == *s) { Some(b) => { out.insert(s.clone(), b); } None => rest.push(s.clone()) }
            }
        }
        if rest.is_empty() { return Ok(out) }
        match self.remote.blobs(&rest) {
            Ok(got) => out.extend(got),
            // One gone (or the batch failed): one by one, a missing one left out.
            Err(_) => for s in rest {
                match self.remote.blob(&s) { Ok(b) => { out.insert(s, b); } Err(Error::NotFound(_)) => {} Err(e) => return Err(err(e)) }
            },
        }
        Ok(out)
    }
}

impl CloudHistory {
    /// The files whose contents differ from commit `a` (None: nothing) to `b`, sorted; a
    /// folder the same in both isn't looked into.
    pub fn changed(&self, a: Option<&str>, b: &str) -> Result<Vec<String>> {
        fn go(r: &super::QuietCloud, a: Option<&str>, b: Option<&str>, prefix: &str, out: &mut Vec<String>) -> std::result::Result<(), Error> {
            if a == b { return Ok(()) }
            let items = |t: Option<&str>| -> std::result::Result<BTreeMap<String, (ItemKind, String)>, Error> {
                Ok(match t { Some(t) => r.tree_items(t)?.into_iter().map(|i| (i.name, (i.kind, i.sha))).collect(), None => BTreeMap::new() })
            };
            let (x, y) = (items(a)?, items(b)?);
            let names: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for n in names {
                let p = if prefix.is_empty() { n.clone() } else { format!("{prefix}/{n}") };
                let (u, v) = (x.get(n), y.get(n));
                if u == v { continue }
                fn dir(e: Option<&(ItemKind, String)>) -> Option<&str> { e.filter(|e| matches!(e.0, ItemKind::Dir)).map(|e| e.1.as_str()) }
                let file = |e: Option<&(ItemKind, String)>| e.is_some_and(|e| matches!(e.0, ItemKind::File));
                if file(u) || file(v) { out.push(p.clone()) }
                if dir(u).is_some() || dir(v).is_some() { go(r, dir(u), dir(v), &p, out)? }
            }
            Ok(())
        }
        let root = |c: &str| self.remote.root(c).map_err(err);
        let (ra, rb) = (a.map(root).transpose()?, root(b)?);
        let mut out = vec![];
        go(&self.remote, ra.as_deref(), Some(&rb), "", &mut out).map_err(err)?;
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// `path`'s blob id in `commit`, if it has the file.
    pub fn blob_at(&self, commit: &str, path: &str) -> Result<Option<String>> {
        let mut t = self.remote.root(commit).map_err(err)?;
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            let items = self.remote.tree_items(&t).map_err(err)?;
            let Some(it) = items.into_iter().find(|it| it.name == *part) else { return Ok(None) };
            match (it.kind, i + 1 == parts.len()) {
                (ItemKind::File, true) => return Ok(Some(it.sha)),
                (ItemKind::Dir, false) => t = it.sha,
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// One blob's contents, from the folder on disk when it has them.
    pub fn blob(&self, sha: &str) -> Result<Option<Vec<u8>>> { Ok(self.blobs(&[sha.to_string()])?.remove(sha)) }
}

impl crate::history_ops::Past for CloudHistory {
    fn changed(&self, a: Option<&str>, b: &str) -> Result<Vec<String>> { CloudHistory::changed(self, a, b) }
    fn blob_at(&self, commit: &str, path: &str) -> Result<Option<String>> { CloudHistory::blob_at(self, commit, path) }
    fn versions(&self, path: &str) -> Result<Vec<super::api::FileVersion>> {
        if self.remote.sealed() { return self.sealed_versions(path) }
        self.api.history(&self.library, path).map_err(err)
    }
}

impl CloudHistory {
    /// An encrypted library's versions of `path`, newest first, worked out here from its commits:
    /// the service has no index of paths for it, and asking would hand it the path (cloud-sec-review finding 14).
    fn sealed_versions(&self, path: &str) -> Result<Vec<super::api::FileVersion>> {
        let log = self.api.log(&self.library, 1000).map_err(err)?.commits;
        let mut out = vec![];
        let mut prev: Option<String> = None;
        for e in log.iter().rev() {
            let sha = self.blob_at(&e.commit, path)?;
            if sha == prev { continue }
            let c = self.remote.commit_obj(&e.commit).map_err(err)?;
            out.push(super::api::FileVersion { commit: e.commit.clone(), sha: sha.clone(), size: 0, time: c.time, device_name: c.device_name });
            prev = sha;
        }
        out.reverse();
        Ok(out)
    }
}

/// Who wrote a commit, from its first `Quiet-By: <author>\t<path>\t…` line; empty when it has none.
pub fn by(message: &str) -> String {
    message.lines().find_map(|l| l.strip_prefix("Quiet-By: ")).map(|r| r.split('\t').next().unwrap_or("").trim().to_string()).unwrap_or_default()
}
