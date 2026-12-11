//! What `quiet log / show / diff / blame / revert / restore --at` and the 版本历史
//! drawer do with a folder's history (docs/design/history-and-sync.md §4), in one
//! place: over any [`Past`] (the cloud's history now, the folder's own objects
//! with §5). The callers parse, print, sync; nothing here prints.

use crate::file_diff::{FileDiff, file_diff};
use crate::git_export::{Commit, Source};
use crate::remote::cloud::api::FileVersion;
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// A folder's history: its commits and contents, and one file's versions.
pub trait Past: Source {
    /// Paths whose contents differ from `a` (None: nothing) to `b`.
    fn changed(&self, a: Option<&str>, b: &str) -> Result<Vec<String>>;
    /// The blob id of `path` at `commit`, if it was there.
    fn blob_at(&self, commit: &str, path: &str) -> Result<Option<String>>;
    /// A file's versions, newest first (a removal as `sha: None`).
    fn versions(&self, path: &str) -> Result<Vec<FileVersion>>;
    fn blob(&self, sha: &str) -> Result<Option<Vec<u8>>> { Ok(self.blobs(&[sha.to_string()])?.remove(sha)) }
}

/// Why something can't be done, with the code and hint the CLI shows (`--json`'s `error.code`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem { pub code: &'static str, pub message: String, pub hint: Option<String> }
impl std::fmt::Display for Problem { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.message) } }
impl std::error::Error for Problem {}

pub fn problem(code: &'static str, message: impl Into<String>, hint: Option<&str>) -> anyhow::Error { Problem { code, message: message.into(), hint: hint.map(str::to_string) }.into() }

/// The extensions a page or board may be named without.
const EXTS: [&str; 4] = ["xml", "md", "excalidraw", "sqlite"];

/// `p` is `rel` or inside it; `rel` without its extension names a page removed since too.
pub fn under(p: &str, rel: &str) -> bool { rel.is_empty() || p == rel || p.strip_prefix(rel).is_some_and(|r| r.starts_with('/') || EXTS.iter().any(|e| r.strip_prefix('.') == Some(e))) }

/// `rel` with its extension, when the file on disk has one and `rel` doesn't; a file gone since keeps the name given.
pub fn with_ext(root: &Path, rel: &str) -> String {
    if rel.is_empty() || root.join(rel).exists() { return rel.to_string() }
    EXTS.iter().map(|e| format!("{rel}.{e}")).find(|r| root.join(r).exists()).unwrap_or_else(|| rel.to_string())
}

/// A time: `2h`, `30m`, `3d`, `1w` ago, `yesterday`/`昨天`, `15:00` today, or a date (`2026-12-08 15:00`). Milliseconds.
pub fn when(s: &str) -> Option<u64> {
    let now = crate::time::now_ms();
    let s = s.trim();
    let unit = |u: &str| match u { "s" => Some(1_000), "m" | "min" => Some(60_000), "h" => Some(3_600_000), "d" => Some(86_400_000), "w" => Some(7 * 86_400_000), _ => None };
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if digits > 0 && let (Ok(n), Some(u)) = (s[..digits].parse::<u64>(), unit(s[digits..].trim().trim_end_matches(" ago"))) { return Some(now.saturating_sub(n * u)) }
    if matches!(s, "yesterday" | "昨天") { return Some(now - 86_400_000) }
    if let Some((h, m)) = s.split_once(':') && let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>()) && h < 24 && m < 60 {
        let (y, mo, d, _, _) = crate::time::civil(now / 1000);
        return Some(crate::time::local_to_unix(y, mo, d, h, m) as u64 * 1000)
    }
    crate::time::parse_date(s).map(|t| t * 1000)
}

pub fn first_line(m: &str) -> &str { m.lines().find(|l| !l.trim().is_empty()).unwrap_or("") }

/// Who made `c`: the writers its `Quiet-By:` lines name, with the device; the device alone otherwise.
pub fn who(c: &Commit) -> String { named(c, |_| true) }

/// Who made change `c` to `path`.
pub fn who_of(c: &Commit, path: &str) -> String { named(c, |ps| ps.iter().any(|p| p == path || under(path, p))) }

fn named(c: &Commit, mine: impl Fn(&[String]) -> bool) -> String {
    let mut w: Vec<String> = crate::writers::parse(&c.message).into_iter().filter(|l| mine(&l.2)).map(|l| l.0).collect();
    w.dedup();
    // the person the device's saves were by (你的资料): for 你, or for the device alone
    if let Some(p) = crate::writers::person(&c.message) {
        if w.is_empty() { w.push(p.to_string()) } else { for x in w.iter_mut().filter(|x| *x == crate::writers::YOU) { *x = p.to_string() } }
        w.dedup();
    }
    if w.is_empty() { c.device_name.clone() } else { format!("{} · {}", w.join("、"), c.device_name) }
}

/// The batches `c` names (an agent's rounds), with the paths each wrote.
pub fn batches(c: &Commit) -> Vec<(String, String, Vec<String>)> { crate::writers::parse(&c.message).into_iter().filter(|l| !l.1.is_empty()).collect() }

/// A history opened on a folder (`root`, where its files are now).
pub struct Hist { pub src: Box<dyn Past + Send + Sync>, pub root: PathBuf, pub commits: Vec<Commit> }

impl Hist {
    pub fn open(src: Box<dyn Past + Send + Sync>, root: PathBuf) -> Result<Hist> {
        let commits = src.commits()?;
        if commits.is_empty() { return Err(problem("no_history", "no history yet", None)) }
        Ok(Hist { src, root, commits })
    }

    /// A commit: an id or its start, `@0` the newest, `@1` the one before …, or a time (the last one by then).
    pub fn find(&self, r: &str) -> Result<usize> {
        if let Some(n) = r.strip_prefix('@').and_then(|n| n.parse::<usize>().ok()) {
            return self.commits.len().checked_sub(n + 1).ok_or_else(|| problem("not_found", format!("the history has {} changes", self.commits.len()), None))
        }
        if r.len() >= 4 && r.chars().all(|c| c.is_ascii_hexdigit()) {
            let hits: Vec<usize> = (0..self.commits.len()).filter(|&i| self.commits[i].id.starts_with(r)).collect();
            match hits.len() { 1 => return Ok(hits[0]), 0 => {} _ => return Err(problem("ambiguous", format!("{r} starts more than one change"), Some("give more of it"))) }
        }
        let t = when(r).ok_or_else(|| problem("not_found", format!("no change {r:?}"), Some("an id from `quiet log`, @1 for the one before the last, or a time")))?;
        self.at(t)
    }

    /// The last commit made by `t`.
    pub fn at(&self, t: u64) -> Result<usize> {
        self.commits.iter().rposition(|c| c.time_ms <= t).ok_or_else(|| problem("not_found", "the history starts later", None))
    }

    pub fn parent(&self, i: usize) -> Option<&str> { i.checked_sub(1).map(|p| self.commits[p].id.as_str()) }

    pub fn changed(&self, i: usize) -> Result<Vec<String>> { self.src.changed(self.parent(i), &self.commits[i].id) }

    /// `path`'s contents at `commit` (None: not there, or no commit).
    pub fn bytes(&self, commit: Option<&str>, path: &str) -> Result<Option<Vec<u8>>> {
        let Some(c) = commit else { return Ok(None) };
        match self.src.blob_at(c, path)? { Some(sha) => self.src.blob(&sha), None => Ok(None) }
    }

    /// The commits, newest first, that changed what `keep` takes, with those files: at most `limit`,
    /// none before `since`, only those whose [`who`] holds `by` (lowercase).
    pub fn log(&self, keep: &dyn Fn(&str) -> bool, limit: usize, since: Option<u64>, by: Option<&str>, any: bool) -> Result<Vec<(usize, Vec<String>)>> {
        let mut list = vec![];
        for i in (0..self.commits.len()).rev() {
            let c = &self.commits[i];
            if since.is_some_and(|s| c.time_ms < s) || list.len() >= limit { break }
            if let Some(b) = by && !who(c).to_lowercase().contains(b) { continue }
            let files: Vec<String> = self.changed(i)?.into_iter().filter(|p| keep(p)).collect();
            if files.is_empty() && !any { continue }
            list.push((i, files));
        }
        Ok(list)
    }

    /// What commit `i` did to what `keep` takes, file by file.
    pub fn show(&self, i: usize, keep: &dyn Fn(&str) -> bool) -> Result<(Vec<String>, Vec<FileDiff>)> {
        let files: Vec<String> = self.changed(i)?.into_iter().filter(|p| keep(p)).collect();
        let mut diffs = vec![];
        for f in &files { diffs.push(file_diff(f, self.bytes(self.parent(i), f)?.as_deref(), self.bytes(Some(&self.commits[i].id), f)?.as_deref())); }
        Ok((files, diffs))
    }

    /// From commit `from` to `to` (None: the files as they are now).
    pub fn diff(&self, from: usize, to: Option<usize>, keep: &dyn Fn(&str) -> bool) -> Result<Vec<FileDiff>> {
        let pick = |m: BTreeMap<String, String>| -> BTreeMap<String, String> { m.into_iter().filter(|(p, _)| keep(p)).collect() };
        let before = pick(self.src.files(&self.commits[from].id)?);
        let after = match to { Some(t) => pick(self.src.files(&self.commits[t].id)?), None => on_disk(&self.root, keep) };
        let mut out = vec![];
        for p in crate::file_diff::changed_paths(&before, &after) {
            let b = self.bytes(Some(&self.commits[from].id), &p)?;
            let n = match to { Some(t) => self.bytes(Some(&self.commits[t].id), &p)?, None => crate::vfs::read(self.root.join(&p)).ok() };
            out.push(file_diff(&p, b.as_deref(), n.as_deref()));
        }
        Ok(out)
    }

    /// What putting what `keep` takes back as it was at commit `i` would write: `back` (path, contents),
    /// and with `exact` the files made since to remove. Contents no longer kept are an error.
    pub fn restore(&self, i: usize, keep: &dyn Fn(&str) -> bool, exact: bool) -> Result<Restore> {
        let c = &self.commits[i];
        let then: BTreeMap<String, String> = self.src.files(&c.id)?.into_iter().filter(|(p, _)| !p.ends_with('/') && keep(p)).collect();
        let now = on_disk(&self.root, keep);
        let back: Vec<String> = then.iter().filter(|(p, s)| now.get(*p) != Some(s)).map(|(p, _)| p.clone()).collect();
        let gone: Vec<String> = if exact { now.keys().filter(|p| !then.contains_key(*p)).cloned().collect() } else { vec![] };
        let blobs = self.src.blobs(&back.iter().map(|p| then[p].clone()).collect::<Vec<_>>())?;
        let mut writes = vec![];
        for p in &back {
            let b = blobs.get(&then[p]).ok_or_else(|| problem("gone", format!("{p}: its contents then are no longer kept"), Some("an earlier or later time may have them")))?;
            writes.push((p.clone(), Some(b.clone())));
        }
        writes.extend(gone.iter().map(|p| (p.clone(), None)));
        Ok(Restore { empty: then.is_empty(), back, gone, writes })
    }

    /// Who last changed each block of page `rel`: its last `limit` versions since it was last made, and what
    /// is on disk and not in the history yet. (block text, index into the labels); labels: (commit, time, who).
    pub fn blame(&self, rel: &str, limit: usize) -> Result<(Vec<(String, usize)>, Vec<(Option<String>, u64, String)>)> {
        let mut vs = self.src.versions(rel)?;
        if let Some(i) = vs.iter().position(|v| v.sha.is_none()) { vs.truncate(i) }
        vs.truncate(limit);
        vs.reverse();
        let by_id: HashMap<&str, &Commit> = self.commits.iter().map(|c| (c.id.as_str(), c)).collect();
        let (mut docs, mut labels) = (vec![], vec![]);
        for v in &vs {
            let Some(sha) = &v.sha else { continue };
            let Some(bytes) = self.src.blob(sha)? else { continue };
            let Some(d) = crate::file_diff::page(rel, &bytes) else { return Err(problem("usage", format!("{rel} isn't a page: blame reads pages (DocxXML, Markdown)"), None)) };
            docs.push(d);
            labels.push((Some(v.commit.clone()), v.time, by_id.get(v.commit.as_str()).map(|c| who_of(c, rel)).unwrap_or_else(|| v.device_name.clone())));
        }
        if let Ok(now) = crate::vfs::read(self.root.join(rel)) && vs.last().and_then(|v| v.sha.as_deref()) != Some(crate::sync_base::blob_sha(&now).as_str()) && let Some(d) = crate::file_diff::page(rel, &now) {
            docs.push(d);
            labels.push((None, crate::time::now_ms(), String::new()));
        }
        if docs.is_empty() { return Err(problem("no_history", format!("{rel} has no versions yet"), None)) }
        Ok((crate::changes::blame(&docs), labels))
    }

    /// The commits of `undo` (oldest, newest) and the files it touched.
    pub fn span(&self, undo: &Undo) -> Result<(usize, usize, Vec<String>)> {
        match undo {
            Undo::Batch(b) => {
                let hits: Vec<usize> = (0..self.commits.len()).filter(|&i| crate::writers::parse(&self.commits[i].message).iter().any(|l| &l.1 == b)).collect();
                let (Some(&f), Some(&l)) = (hits.first(), hits.last()) else { return Err(problem("not_found", format!("no change of batch {b:?}"), Some("`quiet log --json` shows each change's batches"))) };
                let mut files: Vec<String> = hits.iter().flat_map(|&i| crate::writers::parse(&self.commits[i].message).into_iter().filter(|l| &l.1 == b).flat_map(|l| l.2)).collect();
                files.sort();
                files.dedup();
                Ok((f, l, files))
            }
            Undo::Change(i) => Ok((*i, *i, self.changed(*i)?)),
        }
    }

    /// What undoing `undo` for what `keep` takes would write. A file changed since is merged block by
    /// block (a DocxXML page: the change's own blocks undone, later edits kept); where that can't be
    /// done it is `left`, unless `take` says to undo it anyway.
    pub fn revert(&self, undo: &Undo, keep: &dyn Fn(&str) -> bool, take: &dyn Fn(&str) -> bool) -> Result<Revert> {
        let (first, last, files) = self.span(undo)?;
        let (before_c, after_c) = (self.parent(first).map(str::to_string), self.commits[last].id.clone());
        let mut r = Revert { first, last, ..Revert::default() };
        for p in files.into_iter().filter(|p| keep(p)) {
            let (before, after) = (self.bytes(before_c.as_deref(), &p)?, self.bytes(Some(&after_c), &p)?);
            let now = crate::vfs::read(self.root.join(&p)).ok();
            if now == before { continue }
            if now == after || take(&p) { r.writes.push((p.clone(), before)); r.put.push(p); continue }
            let merged = match (p.ends_with(".xml"), &before, &after, &now) {
                (true, Some(b), Some(x), Some(n)) => match (crate::file_diff::page(&p, x), crate::file_diff::page(&p, n), crate::file_diff::page(&p, b)) {
                    (Some(base), Some(ours), Some(theirs)) => match crate::merge::merge3(&base, &ours, &theirs) { crate::merge::Merge::Clean(d) => Some(crate::docxml::serialize(&d).into_bytes()), _ => None },
                    _ => None,
                },
                _ => None,
            };
            match merged { Some(m) => { r.writes.push((p.clone(), Some(m))); r.put.push(p) } None => r.left.push(p) }
        }
        Ok(r)
    }
}

pub enum Undo { Change(usize), Batch(String) }

#[derive(Debug, Default)]
pub struct Restore { pub empty: bool, pub back: Vec<String>, pub gone: Vec<String>, pub writes: Vec<(String, Option<Vec<u8>>)> }

#[derive(Debug, Default)]
pub struct Revert { pub first: usize, pub last: usize, pub put: Vec<String>, pub left: Vec<String>, pub writes: Vec<(String, Option<Vec<u8>>)> }

/// The folder's files now (path → blob id), as a history names them.
pub fn on_disk(root: &Path, keep: &dyn Fn(&str) -> bool) -> BTreeMap<String, String> {
    let dir = crate::remote::engine::Dir(root.to_path_buf());
    let list = crate::remote::engine::Folder::list(&dir).unwrap_or_default();
    list.into_iter().filter(|l| crate::remote::engine::synced(&l.path) && keep(&l.path))
        .filter_map(|l| crate::vfs::read(root.join(&l.path)).ok().map(|b| (l.path, crate::sync_base::blob_sha(&b)))).collect()
}

/// Write `writes` into the folder at `root` (None: remove), noted as the current actor's (`writers`).
pub fn write(root: &Path, writes: &[(String, Option<Vec<u8>>)]) -> Result<()> {
    if writes.is_empty() { return Ok(()) }
    if let Some(l) = crate::writers::library_of(root) { crate::writers::watch(root, &l) }
    let dir = crate::remote::engine::Dir(root.to_path_buf());
    for (p, b) in writes {
        match b { Some(b) => crate::remote::engine::Folder::write(&dir, p, b), None => crate::remote::engine::Folder::remove(&dir, p) }.map_err(|e| anyhow::anyhow!("{p}: {e}"))?;
    }
    crate::writers::flush(root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A history in memory: each commit the whole folder (path → contents).
    #[derive(Default)]
    struct Mem(Vec<(Commit, BTreeMap<String, Vec<u8>>)>);
    fn sha(b: &[u8]) -> String { crate::sync_base::blob_sha(b) }
    impl Mem {
        fn add(&mut self, id: &str, by: &str, files: &[(&str, &str)]) {
            let message = if by.is_empty() { "m".to_string() } else { format!("m\n\n{}{by}\tround1\t{}\n", crate::writers::TRAILER, files.iter().map(|f| f.0).collect::<Vec<_>>().join("\t")) };
            let c = Commit { id: id.repeat(40 / id.len()), time_ms: 1_000 * (self.0.len() as u64 + 1), author: String::new(), device: "d".into(), device_name: "Mac".into(), message };
            self.0.push((c, files.iter().map(|(p, b)| (p.to_string(), b.as_bytes().to_vec())).collect()));
        }
        fn at(&self, c: &str) -> &BTreeMap<String, Vec<u8>> { &self.0.iter().find(|x| x.0.id == c).unwrap().1 }
    }
    impl Source for Mem {
        fn commits(&self) -> Result<Vec<Commit>> { Ok(self.0.iter().map(|c| c.0.clone()).collect()) }
        fn files(&self, c: &str) -> Result<BTreeMap<String, String>> { Ok(self.at(c).iter().map(|(p, b)| (p.clone(), sha(b))).collect()) }
        fn blobs(&self, shas: &[String]) -> Result<HashMap<String, Vec<u8>>> { Ok(self.0.iter().flat_map(|c| c.1.values()).filter(|b| shas.contains(&sha(b))).map(|b| (sha(b), b.clone())).collect()) }
    }
    impl Past for Mem {
        fn changed(&self, a: Option<&str>, b: &str) -> Result<Vec<String>> { Ok(crate::file_diff::changed_paths(&a.map(|a| self.files(a).unwrap()).unwrap_or_default(), &self.files(b)?)) }
        fn blob_at(&self, c: &str, p: &str) -> Result<Option<String>> { Ok(self.at(c).get(p).map(|b| sha(b))) }
        fn versions(&self, _: &str) -> Result<Vec<FileVersion>> { Ok(vec![]) }
    }

    fn page(blocks: &[&str]) -> String { crate::docxml::serialize(&crate::model::Document { blocks: blocks.iter().map(|t| crate::model::Block::text(t)).collect(), ..Default::default() }) }

    /// 你的资料's name on a commit (`Quiet-Person:`): it names the device's saves, and stands for 你 beside an agent.
    #[test]
    fn a_person_names_their_saves() {
        let c = |m: &str| Commit { id: "a".into(), time_ms: 1, author: String::new(), device: "d".into(), device_name: "Mac".into(), message: m.into() };
        assert_eq!(who(&c("m")), "Mac");
        assert_eq!(who(&c("m\n\nQuiet-Person: 韩梅梅\n")), "韩梅梅 · Mac");
        assert_eq!(who(&c("m\n\nQuiet-By: Codex\tr1\ta.md\nQuiet-By: 你\t\ta.md\nQuiet-Person: 韩梅梅\n")), "Codex、韩梅梅 · Mac");
        assert_eq!(crate::writers::person("Quiet-Person:  \n"), None);
    }

    fn folder(files: &[(&str, &str)]) -> crate::vfs::TestDir {
        let d = crate::vfs::TestDir::new("quiet-hist");
        for (p, b) in files { let f = d.join(p); std::fs::create_dir_all(f.parent().unwrap()).unwrap(); std::fs::write(f, b).unwrap(); }
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn changes_are_found_by_id_place_and_time_and_logged_by_who() {
        let mut m = Mem::default();
        m.add("a1", "", &[("x.md", "1")]);
        m.add("b2", "Codex", &[("x.md", "2"), ("y.md", "y")]);
        m.add("b3", "", &[("x.md", "2"), ("y.md", "y2")]);
        let root = folder(&[]);
        let h = Hist::open(Box::new(m), root.to_path_buf()).unwrap();
        assert_eq!((h.find("@0").unwrap(), h.find("@2").unwrap(), h.find("a1a1").unwrap()), (2, 0, 0));
        assert_eq!(h.find("b").err().and_then(|e| e.downcast_ref::<Problem>().map(|p| p.code)), Some("not_found"));
        assert_eq!(h.find("b2b2").unwrap(), 1);
        assert!(h.find("@3").is_err());
        let all = |_: &str| true;
        let log = h.log(&all, 10, None, Some("codex"), true).unwrap();
        assert_eq!(log, vec![(1, vec!["x.md".to_string(), "y.md".to_string()])]);
        let only_y = |p: &str| under(p, "y");
        assert_eq!(h.log(&only_y, 10, None, None, false).unwrap().iter().map(|l| l.0).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(who(&h.commits[1]), "Codex · Mac");
        let (files, diffs) = h.show(1, &all).unwrap();
        assert_eq!((files.len(), diffs[0].lines.clone()), (2, vec![]));
    }

    /// An agent's round undone: its page merged block by block (a later edit kept), a file it made
    /// removed; one changed since that can't merge is left unless taken.
    #[test]
    fn a_round_is_undone_keeping_later_edits() {
        let (p1, p2, p3) = (page(&["one", "two", "three"]), page(&["one", "TWO by codex", "three"]), page(&["one", "TWO by codex", "three, mine later"]));
        let mut m = Mem::default();
        m.add("a1", "", &[("p.xml", &p1), ("n.txt", "a")]);
        m.add("b2", "Codex", &[("p.xml", &p2), ("n.txt", "codex"), ("new.md", "made")]);
        let root = folder(&[("p.xml", &p3), ("n.txt", "mine since"), ("new.md", "made")]);
        let h = Hist::open(Box::new(m), root.to_path_buf()).unwrap();
        let r = h.revert(&Undo::Batch("round1".into()), &|_| true, &|_| false).unwrap();
        assert_eq!((r.first, r.last), (1, 1));
        assert_eq!(r.put, ["new.md", "p.xml"]);
        assert_eq!(r.left, ["n.txt"]);
        let merged = r.writes.iter().find(|w| w.0 == "p.xml").unwrap().1.clone().unwrap();
        assert_eq!(String::from_utf8(merged).unwrap(), page(&["one", "two", "three, mine later"]));
        assert!(r.writes.iter().any(|w| w.0 == "new.md" && w.1.is_none()));
        let taken = h.revert(&Undo::Change(1), &|_| true, &|p| p == "n.txt").unwrap();
        assert!(taken.writes.iter().any(|w| w.0 == "n.txt" && w.1.as_deref() == Some(&b"a"[..])) && taken.left.is_empty());
        assert!(h.revert(&Undo::Batch("nope".into()), &|_| true, &|_| false).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_goes_back_to_a_change_with_or_without_what_came_since() {
        let mut m = Mem::default();
        m.add("a1", "", &[("d/x.md", "x1"), ("d/gone.md", "g")]);
        m.add("b2", "", &[("d/x.md", "x2")]);
        let root = folder(&[("d/x.md", "x2"), ("d/since.md", "s")]);
        let h = Hist::open(Box::new(m), root.to_path_buf()).unwrap();
        let keep = |p: &str| under(p, "d");
        let r = h.restore(0, &keep, false).unwrap();
        assert_eq!((r.back.clone(), r.gone.clone()), (vec!["d/gone.md".to_string(), "d/x.md".into()], vec![]));
        let exact = h.restore(0, &keep, true).unwrap();
        assert_eq!(exact.gone, ["d/since.md"]);
        write(&root, &exact.writes).unwrap();
        assert_eq!(on_disk(&root, &keep).keys().cloned().collect::<Vec<_>>(), ["d/gone.md", "d/x.md"]);
        assert_eq!(std::fs::read_to_string(root.join("d/x.md")).unwrap(), "x1");
        let d = h.diff(1, None, &keep).unwrap();
        assert_eq!(d.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["d/gone.md", "d/x.md"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn paths_and_times_read_as_the_cli_takes_them() {
        assert!(under("a/b.xml", "a/b") && under("a/b/c.md", "a/b") && !under("a/bc.md", "a/b") && under("x", ""));
        let now = crate::time::now_ms();
        assert!(when("2h").is_some_and(|t| now - t >= 7_199_000 && now - t <= 7_201_000));
        assert!(when("昨天").is_some() && when("15:00").is_some() && when("2026-12-08 15:00").is_some() && when("soon").is_none());
    }
}
