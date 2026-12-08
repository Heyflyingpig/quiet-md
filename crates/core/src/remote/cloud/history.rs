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
    pub fn new(run: &Run, api: Api, library: &str, folder: Option<PathBuf>) -> Self {
        CloudHistory { api, remote: run.remote(library), library: library.to_string(), folder, on_disk: Mutex::new(None) }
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

/// Who wrote a commit, from its first `Quiet-By: <author>\t<path>\t…` line; empty when it has none.
pub fn by(message: &str) -> String {
    message.lines().find_map(|l| l.strip_prefix("Quiet-By: ")).map(|r| r.split('\t').next().unwrap_or("").trim().to_string()).unwrap_or_default()
}
