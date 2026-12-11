//! One sync of a folder with a remote branch (docs/design/sync.md §2.1, §2.3):
//! pull what the remote changed, merge where both sides changed a file, push
//! one commit whose parent is the remote's head. Nothing piles up here: an
//! offline device keeps its edits on disk and the next sync pushes them all.
//!
//! The base of a three-way merge is the file as it was at the last synced
//! commit, which the remote still has: its blob, by the id kept in [`State`]
//! (and cached next to it). So the base never depends on a snapshot this
//! device had to take, and a device that lost its cache just fetches it.
//!
//! Only the files Quiet manages are synced ([`synced`], D10); the rest of
//! the remote's tree is carried along untouched by each commit.

use super::{Error, Result, Sha, SyncRemote, blob_sha, safe_path};
use crate::merge_file::{FileMerge, Kind, merge_file};
use crate::vfs::{self, KindExt, PathExt};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// GitHub refuses files past this (2.5): not uploaded, listed as unsyncable.
pub const TOO_LARGE: u64 = 100 * 1024 * 1024;
/// GitHub warns past this: listed so the interface can say so.
pub const LARGE: u64 = 50 * 1024 * 1024;
/// A first download's batches: files up to `BATCH_SMALL` come together, up to
/// `BATCH_BYTES` and `BATCH_COUNT` a request (and that much in memory); larger ones alone, in pieces.
pub const BATCH_SMALL: u64 = 8 << 20;
// The cloud fetches a batch in several requests side by side (`client::PARALLEL`), up to 32
// files and about 4 MB each: on a slow link (a phone at 50 KB/s) each still comes inside a
// request's time, and a batch cut short costs 16 MB, not the 64 MB that 0.2.1's phones fetched
// again and again and never got (stuck at 9%). A computer takes eight at once (32 MB in memory
// at most); a phone four; a browser six, where a batch is also one step of the page's sync and
// its pictures show once it is written: 12 MB (24 MB held a pictures library's first picture back ~25 s).
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub const BATCH_BYTES: u64 = 32 << 20;
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub const BATCH_COUNT: usize = 8 * 32;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub const BATCH_BYTES: u64 = 16 << 20;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub const BATCH_COUNT: usize = 200;
#[cfg(target_family = "wasm")]
pub const BATCH_BYTES: u64 = 12 << 20;
#[cfg(target_family = "wasm")]
pub const BATCH_COUNT: usize = 6 * 32;

// ------------------------------------------------------------ what is synced

/// The file an iCloud placeholder stands for: `.<name>.icloud` is `<name>`, its contents left in
/// iCloud ("Optimize Mac Storage", macOS 13 and earlier; later ones keep the name and fetch on read).
/// Never uploaded itself, and never taken as its file gone ([`scan`]).
pub fn placeholder(path: &str) -> Option<String> {
    let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
    let real = name.strip_prefix('.')?.strip_suffix(".icloud").filter(|r| !r.is_empty())?;
    Some(if dir.is_empty() { real.to_string() } else { format!("{dir}/{real}") })
}

fn stub_of(path: &str) -> String {
    let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
    if dir.is_empty() { format!(".{name}.icloud") } else { format!("{dir}/.{name}.icloud") }
}

/// Whether `path` (relative to the library, with `/`) is a file Quiet
/// manages and so goes to the remote (D10): what a folder lists or a page shows,
/// by the app's one list of file types (`crate::shown`: documents, and the pictures
/// and PDFs pages show wherever they are, an Obsidian vault's `attachments/` as much
/// as `.assets/`), `.assets/` but its thumbnails, and the shared parts of `.quiet/`
/// (format, per-device metadata, trash, themes). Never the history (D3), locks,
/// temporary files, system litter, folders that never hold notes (`node_modules` …,
/// `shown::skips_name`) or anything in a folder of another app (`.git/`, `.obsidian/` …)
/// but an Obsidian vault's `.obsidian/app.json`: where the vault keeps attachments, and
/// what makes `![[…]]` look for them across the whole vault on the other device too.
pub fn synced(path: &str) -> bool {
    if placeholder(path).is_some() { return false }
    if let Some(dir) = marked_folder(path) { return !dir.split('/').any(|p| p.starts_with('.') || crate::shown::skips_name(p)) }
    let parts: Vec<&str> = path.split('/').collect();
    let name = parts[parts.len() - 1];
    if matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") || [".lock", ".tmp", ".sqlite-journal"].iter().any(|s| name.ends_with(s)) { return false }
    match parts[..] {
        [".gitignore"] => true,
        [".quiet", "format.json"] => true,
        // FORMAT 5's whole file per device; FORMAT 6's shards in a folder per
        // device. Not a conversion's `<id>.tmp/` or the `<id>.json.single` it keeps.
        [".quiet", "meta", file] => file.ends_with(".json"),
        [".quiet", "meta", dev, file] => !dev.ends_with(".tmp") && file.ends_with(".json"),
        // Markdown pages' 评论, a folder per device (comments.md 3).
        [".quiet", "comments", dev, file] => !dev.ends_with(".tmp") && file.ends_with(".json"),
        // FORMAT 5's shared trash index and the copy FORMAT 6 keeps of it are this computer's.
        [".quiet", "trash", "index.json" | "index.json.v5"] => false,
        [".quiet", "trash" | "themes", _, ..] => true,
        [".quiet", ..] => false,
        [".assets", "thumbs", ..] => false,
        [".assets", _, ..] => true,
        [.., ".obsidian", "app.json"] => !parts[..parts.len() - 2].iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
        _ => !parts.iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)) && (is_document(name) || crate::shown::is_attachment(name)),
    }
}

/// An empty folder goes to the remote as this file in it (`<folder>/.quiet-folder`, empty), so the
/// folder is there on every device: git and the cloud keep files, not folders. On disk there is
/// no such file ([`Dir`] lists one for each empty folder, writing it makes the folder, removing it
/// takes the folder away if it is still empty); builds before it skip the name (a dot), leaving
/// the remote's as it is.
pub const FOLDER_MARK: &str = ".quiet-folder";

/// Where `path` comes in a first download (`round`'s order, which the browser's fetching ahead
/// follows): the library's own records first, then pages and tables, pictures and attachments
/// ([`attachment`], in batches of their own) last, empty folders' marks after everything.
pub fn take_order(path: &str) -> (bool, bool, bool) { (marked_folder(path).is_some(), !path.starts_with(".quiet/"), attachment(path)) }

/// The folder `path` marks ([`FOLDER_MARK`]), if it is one's mark.
pub fn marked_folder(path: &str) -> Option<&str> { path.strip_suffix(FOLDER_MARK)?.strip_suffix('/').filter(|d| !d.is_empty()) }

/// What a folder may hold and still be empty: what the system leaves (Finder's, Explorer's).
fn litter(name: &str) -> bool { matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") }

/// Quiet's own bookkeeping, there as soon as a device opens a library: its marker and the
/// devices' metadata (not the trash, nor themes: someone put those there).
fn own_only(path: &str) -> bool { path == FORMAT_FILE || path.starts_with(".quiet/meta/") }

/// The library's marker: its layout version and its id, one library-wide value each; the one file
/// of `.quiet/` every device has.
pub const FORMAT_FILE: &str = ".quiet/format.json";

/// Whether two sides' `path` come together on their own, never as a conflict: the marker
/// ([`merge_format`]). Records of one from builds before that are dropped (`conflict`).
pub fn merges_itself(path: &str) -> bool { path == FORMAT_FILE }

/// The marker both sides changed: always the library's id (a folder Quiet opened while it was
/// still coming down wrote one of its own, with a new id, and that is no reason to rewrite the
/// library's), with the newer layout of the two (a folder joining on its first sync may be laid
/// out newer than the library; its files are). Anything unreadable: the library's.
fn merge_format(ours: &[u8], theirs: &[u8]) -> Vec<u8> {
    use serde_json::Value;
    let (Ok(Value::Object(o)), Ok(Value::Object(mut t))) = (serde_json::from_slice::<Value>(ours), serde_json::from_slice::<Value>(theirs)) else { return theirs.to_vec() };
    let format = |m: &serde_json::Map<String, Value>| m.get("format").and_then(Value::as_u64).unwrap_or(0);
    if format(&o) <= format(&t) { return theirs.to_vec() }
    t.insert("format".into(), format(&o).into());
    if t.get("id").and_then(Value::as_str).is_none_or(str::is_empty) && let Some(id) = o.get("id") { t.insert("id".into(), id.clone()); }
    serde_json::to_vec_pretty(&Value::Object(t)).unwrap_or_else(|_| theirs.to_vec())
}

/// A folder nothing under which is synced, so a scan need not go in.
fn skipped_dir(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    match parts[..] {
        [".quiet", "meta", dev, ..] if dev.ends_with(".tmp") => true,
        [".quiet"] | [".assets"] | [".quiet", "meta" | "trash" | "themes" | "comments", ..] => false,
        [".assets", "thumbs", ..] => true,
        [".assets", ..] => false,
        // An Obsidian vault's settings, for its `app.json` alone.
        [.., ".obsidian"] => parts[..parts.len() - 1].iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
        _ => parts.iter().any(|p| p.starts_with('.') || crate::shown::skips_name(p)),
    }
}

/// A picture or attachment, in `.assets/` or wherever a page keeps it (an Obsidian vault's `attachments/`):
/// a first download brings them after the pages.
pub fn attachment(path: &str) -> bool { path.starts_with(".assets/") || crate::shown::is_attachment(path.rsplit('/').next().unwrap_or(path)) }

/// A document a folder lists (`shown::LIBRARY_FILES`, `.markdown` and `.mdown` too).
fn is_document(name: &str) -> bool { crate::shown::kind_of_name(name).is_some() }

/// The titles of the documents among `paths`, for a commit message
/// (`周报、提案 (MacBook)`): file names without extension, each once.
pub fn titles(paths: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in paths {
        let name = p.rsplit('/').next().unwrap_or(p);
        if p.split('/').any(|s| s.starts_with('.')) || !is_document(name) { continue }
        let title = name.rsplit_once('.').map_or(name, |(t, _)| t).to_string();
        if !out.contains(&title) { out.push(title) }
    }
    out
}

const GITIGNORE_START: &str = "# >>> Quiet.md（自动生成，请勿修改这一段）";
const GITIGNORE_END: &str = "# <<< Quiet.md";
/// What a clone of the repository should leave alone (2.4); mostly older
/// layouts' local files, since FORMAT 5 keeps them outside the library.
const GITIGNORE: &[&str] = &[
    ".quiet/.lock", ".quiet/index.json", ".quiet/index.json.bak", ".quiet/*.corrupt-*", ".quiet/settings.json",
    ".quiet/history/", ".quiet/history-trash/", ".quiet/before-folders-*/", ".quiet/trash/index.json", ".quiet/trash/index.json.v5", ".assets/thumbs/",
    ".quiet/meta/*.json.single", ".quiet/meta/*.tmp/", ".quiet/moving/", ".quiet/removed-assets/", ".quiet/migration.json", ".quiet/migration.json.rejected",
    "*.sqlite-journal", "*.tmp", ".DS_Store", "Thumbs.db",
];

/// `.quiet/.gitignore`, written once when a library is made: `GITIGNORE`'s
/// rules for `.quiet/` and for any folder, so a vault already in git (an
/// Obsidian one) keeps Quiet's local files out without a rule of its own.
pub fn quiet_gitignore() -> String {
    let rules = GITIGNORE.iter().filter_map(|r| r.strip_prefix(".quiet/").or((!r.contains('/')).then_some(*r)));
    format!("# Quiet.md：本机文件，不进 git\n{}\n", rules.collect::<Vec<_>>().join("\n"))
}

/// `.gitignore` with Quiet's marked part put in or brought up to date;
/// everything outside the markers stays as the person wrote it.
pub fn gitignore(existing: &str) -> String {
    let block = format!("{GITIGNORE_START}\n{}\n{GITIGNORE_END}\n", GITIGNORE.join("\n"));
    let lines: Vec<&str> = existing.split_inclusive('\n').collect();
    let start = lines.iter().position(|l| l.trim_end().starts_with("# >>> Quiet.md"));
    let Some(start) = start else {
        if existing.is_empty() { return block }
        let sep = if existing.ends_with("\n\n") { "" } else if existing.ends_with('\n') { "\n" } else { "\n\n" };
        return format!("{existing}{sep}{block}");
    };
    // No end marker: the part runs to the end.
    let end = lines[start..].iter().position(|l| l.trim_end().starts_with(GITIGNORE_END)).map_or(lines.len(), |i| start + i + 1);
    format!("{}{block}{}", lines[..start].concat(), lines[end..].concat())
}

// ------------------------------------------------------------ the local folder

/// A file in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub path: String,
    pub size: u64,
    /// Last modified, in nanoseconds since 1970; 0 when unknown.
    pub modified: u128,
}

/// The folder being synced, as sync sees it. Paths are relative, with `/`.
pub trait Folder {
    /// Every file that may be synced (it may list more; [`synced`] picks).
    fn list(&self) -> Result<Vec<Local>>;
    fn read(&self, path: &str) -> Result<Vec<u8>>;
    /// Whole or not at all, making the folders it needs.
    fn write(&self, path: &str, bytes: &[u8]) -> Result<()>;
    fn remove(&self, path: &str) -> Result<()>;
    fn exists(&self, path: &str) -> bool;
    /// Where it is on disk, if it is a folder there (`writers` names who wrote its files).
    fn root(&self) -> Option<&Path> { None }
    /// [`write`](Self::write) of contents that come in pieces: `fill` hands each to the
    /// writer it gets. A folder on disk writes them as they come (a large download).
    /// [`write`](Self::write) as one of a batch: whole or not at all, but not yet pushed to the
    /// disk; [`settle`](Self::settle) does that for the batch at once (a first download's).
    fn write_batched(&self, path: &str, bytes: &[u8]) -> Result<()> { self.write(path, bytes) }
    /// The files of a batch written with [`write_batched`](Self::write_batched) pushed to the disk together.
    fn settle(&self, _paths: &[String]) -> Result<()> { Ok(()) }
    fn write_parts(&self, path: &str, fill: &mut dyn FnMut(&mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()>) -> Result<()> {
        let mut all = vec![];
        fill(&mut |b| { all.extend_from_slice(b); Ok(()) })?;
        self.write(path, &all)
    }
}

/// A folder on disk. (The library's own writes go through `Store`; joining
/// that up is the next step.)
pub struct Dir(pub PathBuf);

fn local(path: &Path, e: std::io::Error) -> Error { Error::Local(format!("{}: {e}", path.display())) }

impl Dir {
    /// An empty folder's mark coming in ([`FOLDER_MARK`]): the folder, and no file. False for
    /// anything else (a mark with something in it is a file someone put there, kept as it is).
    fn make_folder(&self, path: &str, bytes: &[u8]) -> Result<bool> {
        let Some(d) = marked_folder(path).filter(|_| bytes.is_empty()) else { return Ok(false) };
        let d = self.0.join(d);
        vfs::create_dir_all(&d).map_err(|e| local(&d, e))?;
        Ok(true)
    }

    /// A file coming from the remote in the place of an iCloud placeholder: the placeholder goes
    /// first, or iCloud keeps both (`name 2`). Its file was unchanged here ([`scan`]), so what
    /// iCloud held is what the remote replaces.
    fn unstub(&self, path: &str) {
        let stub = self.0.join(stub_of(path));
        if stub.fs_is_file() { let _ = vfs::remove_file(&stub); }
    }
}

impl Folder for Dir {
    fn root(&self) -> Option<&Path> { Some(&self.0) }
    fn list(&self) -> Result<Vec<Local>> {
        fn walk(root: &Path, rel: &str, out: &mut Vec<Local>) -> Result<()> {
            let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(rel) };
            let mut empty = !rel.is_empty();
            for e in vfs::read_dir(&dir).map_err(|e| local(&dir, e))? {
                let e = e.map_err(|e| local(&dir, e))?;
                if !e.file_name().to_str().is_some_and(litter) { empty = false }
                let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
                let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
                let kind = e.file_type().map_err(|e| local(&dir, e))?;
                if kind.is_symlink() { continue }
                if kind.fs_is_dir() {
                    if !skipped_dir(&path) { walk(root, &path, out)? }
                } else if let Ok(m) = e.metadata() {
                    let modified = m.modified().ok().and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                    out.push(Local { path, size: m.len(), modified });
                }
            }
            // An empty folder: its mark, read every time (it is nothing to read).
            if empty { out.push(Local { path: format!("{rel}/{FOLDER_MARK}"), size: 0, modified: 0 }) }
            Ok(())
        }
        let mut out = vec![];
        walk(&self.0, "", &mut out)?;
        Ok(out)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>> {
        let p = self.0.join(path);
        if let Some(d) = marked_folder(path) && !p.fs_exists() && self.0.join(d).fs_is_dir() { return Ok(vec![]) }
        vfs::read(&p).map_err(|e| local(&p, e))
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<()> {
        if self.make_folder(path, bytes)? { return Ok(()) }
        let p = self.0.join(path);
        if let Some(dir) = p.parent() { vfs::create_dir_all(dir).map_err(|e| local(dir, e))? }
        self.unstub(path);
        crate::store::write_atomic(&p, bytes).map_err(|e| Error::Local(format!("{}: {e}", p.display())))
    }

    /// Ordered before its rename (a power cut leaves no file or the whole one, never a torn one),
    /// without waiting for the drive: that is `settle`'s, once for the batch.
    fn write_batched(&self, path: &str, bytes: &[u8]) -> Result<()> {
        if self.make_folder(path, bytes)? { return Ok(()) }
        let p = self.0.join(path);
        if let Some(dir) = p.parent() { vfs::create_dir_all(dir).map_err(|e| local(dir, e))? }
        self.unstub(path);
        crate::store::write_atomic_with(&p, bytes, false, crate::store::Flush::Ordered).map_err(|e| Error::Local(format!("{}: {e}", p.display())))
    }

    /// The batch's folders' entries ordered, then one full sync, which takes the drive's cache with it.
    /// Windows and the web have no folder sync (a folder doesn't open as a file there): each file
    /// was synced whole before its rename, and that is as far as it goes.
    #[cfg(not(unix))]
    fn settle(&self, _paths: &[String]) -> Result<()> { Ok(()) }
    #[cfg(unix)]
    fn settle(&self, paths: &[String]) -> Result<()> {
        let dirs: BTreeSet<PathBuf> = paths.iter().filter_map(|p| self.0.join(p).parent().map(Path::to_path_buf)).filter(|d| d.fs_is_dir()).collect();
        let sync = |d: &Path, flush| vfs::File::open(d).and_then(|f| crate::store::sync_file(&f, flush)).map_err(|e| local(d, e));
        for d in &dirs { sync(d, crate::store::Flush::Ordered)? }
        sync(&self.0, crate::store::Flush::Full)
    }

    fn write_parts(&self, path: &str, fill: &mut dyn FnMut(&mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()>) -> Result<()> {
        if marked_folder(path).is_some() {
            let mut all = vec![];
            fill(&mut |b| { all.extend_from_slice(b); Ok(()) })?;
            return self.write(path, &all)
        }
        let p = self.0.join(path);
        if let Some(dir) = p.parent() { vfs::create_dir_all(dir).map_err(|e| local(dir, e))? }
        self.unstub(path);
        // The remote's error (a piece that didn't come) stops the write and is the one returned.
        let mut failed = None;
        let r = crate::store::write_atomic_stream(&p, &mut |w| {
            match fill(&mut |b| w.write_all(b).map_err(|e| local(&p, e))) {
                Ok(()) => Ok(()),
                Err(e) => { failed = Some(e); Err(std::io::Error::other("stopped")) }
            }
        });
        if let Some(e) = failed { return Err(e) }
        r.map_err(|e| Error::Local(format!("{}: {e}", p.display())))
    }

    /// Folders left empty go too, unless they are to stay ([`FOLDER_MARK`]: written after the
    /// round's removals). A mark removed takes its folder if nothing but litter is left in it.
    fn remove(&self, path: &str) -> Result<()> {
        let p = self.0.join(path);
        if let Some(d) = marked_folder(path) && !p.fs_exists() {
            let d = self.0.join(d);
            let left: Vec<_> = vfs::read_dir(&d).into_iter().flatten().flatten().collect();
            if !left.iter().all(|e| e.file_name().to_str().is_some_and(litter)) { return Ok(()) }
            for e in left { let _ = vfs::remove_file(e.path()); }
        }
        self.unstub(path);
        match vfs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(local(&p, e)),
            _ => {}
        }
        let mut dir = p.parent();
        while let Some(d) = dir && d != self.0 && vfs::remove_dir(d).is_ok() { dir = d.parent() }
        Ok(())
    }

    fn exists(&self, path: &str) -> bool {
        self.0.join(path).fs_exists() || self.0.join(stub_of(path)).fs_is_file() || marked_folder(path).is_some_and(|d| self.0.join(d).fs_is_dir())
    }
}

// ------------------------------------------------------------ what this device remembers

/// What this device knows of the remote (`github.json` in the folder the
/// caller gives, later `quiet-md/sync/<root key>/`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// `owner/name`, for the caller; sync doesn't read it.
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub branch: String,
    /// The last commit this folder was synced with; None before the first sync.
    #[serde(default)]
    pub commit: Option<Sha>,
    /// The synced files at `commit` (path → blob): the base of the next merge.
    #[serde(default)]
    pub files: BTreeMap<String, Sha>,
    /// Conflict copies (theirs), kept off the remote until the person deals with them.
    #[serde(default)]
    pub held: BTreeSet<String>,
    /// File ids by size and time, so unchanged files aren't read again.
    #[serde(default)]
    pub seen: BTreeMap<String, Seen>,
    /// Files this device changed in its pushes (path → the version before, the
    /// version it pushed), while the remote still has its version: to notice
    /// another device overwriting the change in a conflict ([`KEPT_MINE`]).
    #[serde(default)]
    pub mine: BTreeMap<String, (Option<Sha>, Sha)>,
    /// A first download's batch being written and not yet settled on the disk: after a power cut
    /// these files are not trusted (taken from the remote again), the batches before them are.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub writing: BTreeSet<String>,
    /// Pushes whose answer never came (the connection cut, a server error), oldest first: each
    /// may have landed all the same. The next round asks the remote's head, and one that landed
    /// counts as pushed, so this device's own version never comes back to it as another's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sending: Vec<Sending>,
    /// Since when rounds have failed for want of a network (ms; 0 while they go through): what was
    /// changed here meanwhile was changed offline ([`OFFLINE_MS`]).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offline_since: u64,
}

fn is_zero(n: &u64) -> bool { *n == 0 }

/// A push that went out without an answer ([`State::sending`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sending {
    /// The commit it made, where the remote knows it before the answer ([`SyncRemote::tried`]).
    #[serde(default)]
    pub commit: Option<Sha>,
    /// The commit it went on top of.
    #[serde(default)]
    pub parent: Option<Sha>,
    /// What it put: path → blob, None where it removed the file.
    #[serde(default)]
    pub files: BTreeMap<String, Option<Sha>>,
}

/// A commit-message trailer naming a file whose conflict the committing
/// device settled by keeping its own blocks over the ones it pulled; the
/// device whose blocks lost is told (a reversed record) when it pulls.
pub const KEPT_MINE: &str = "Quiet-Kept-Mine: ";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen { pub size: u64, pub modified: u128, pub sha: Sha }

const STATE: &str = "github.json";
/// Bases of mergeable files, by blob id.
const BASES: &str = "base";

impl State {
    pub fn new(repo: &str, branch: &str) -> Self { State { repo: repo.into(), branch: branch.into(), ..Default::default() } }

    /// The state in `dir`; a fresh one for `branch` when there is none.
    pub fn load(dir: &Path) -> Result<State> {
        let p = dir.join(STATE);
        match vfs::read(&p) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::Local(format!("{}: {e}", p.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(local(&p, e)),
        }
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        vfs::create_dir_all(dir).map_err(|e| local(dir, e))?;
        let p = dir.join(STATE);
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| Error::Local(e.to_string()))?;
        // A round that changed nothing (every focus pulls each folder) leaves the file as it is:
        // no rewrite, no full flush of the disk.
        if vfs::read(&p).is_ok_and(|b| b == bytes) { return Ok(()) }
        crate::store::write_atomic(&p, &bytes).map_err(|e| Error::Local(format!("{}: {e}", p.display())))
    }
}

/// Files here that differ from what the folder was last synced with (changed or new; one
/// removed here leaves nothing to keep), without asking the remote: what would be lost with
/// the folder. `dir` holds the state, as for [`sync`].
pub fn unsynced(folder: &dyn Folder, dir: &Path) -> Result<Vec<String>> {
    let mut state = State::load(dir)?;
    let ours = scan(folder, &mut state)?;
    // Before anything went up, Quiet's bookkeeping alone is held back on purpose (`sync`): nothing lost.
    let first = state.commit.is_none();
    Ok(ours.into_iter().filter(|(p, s)| state.files.get(p) != Some(s) && !(first && own_only(p))).map(|(p, _)| p).collect())
}

/// The person dealt with a conflict copy by keeping it as a document of its
/// own: from the next sync on it is uploaded like any other.
pub fn release(dir: &Path, path: &str) -> Result<()> {
    let mut s = State::load(dir)?;
    if s.held.remove(path) { s.save(dir)? }
    Ok(())
}

// ------------------------------------------------------------ merging

pub enum Merged {
    Clean(Vec<u8>),
    /// `merged` (ours plus whatever merged on its own) goes in place, `theirs`
    /// becomes a conflict copy; `regions` is how many places kept ours over
    /// theirs (1 when the whole file did), for the interface to say.
    Conflict { merged: Vec<u8>, theirs: Vec<u8>, regions: usize, places: Vec<crate::merge::Conflict> },
}

/// A conflict as [`Options::record_conflict`] gets it.
pub struct Found<'a> {
    pub path: &'a str,
    /// What went in place: ours plus whatever merged on its own.
    pub merged: &'a [u8],
    pub theirs: &'a [u8],
    /// Where `merged` kept ours (empty: the whole file).
    pub places: &'a [crate::merge::Conflict],
    /// Reversed: another device overwrote this device's blocks in a conflict
    /// it settled; the file has theirs (`merged`), `theirs` is ours that lost.
    pub reverse: bool,
    /// The remote's head theirs came from (who made it names the other device).
    pub commit: Option<&'a str>,
}

/// How a file both sides changed comes together: [`DocMerger`] merges
/// documents block by block; [`KeepBoth`] merges nothing.
pub trait Merger {
    /// Whether `path` is merged by its contents (then `merge` gets the base).
    fn mergeable(&self, path: &str) -> bool;
    fn merge(&self, path: &str, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Merged;
}

/// No merging: two different versions are a conflict.
pub struct KeepBoth;

impl Merger for KeepBoth {
    fn mergeable(&self, _: &str) -> bool { false }
    fn merge(&self, _: &str, _: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Merged {
        if ours == theirs { Merged::Clean(ours.to_vec()) } else { Merged::Conflict { merged: ours.to_vec(), theirs: theirs.to_vec(), regions: 1, places: vec![] } }
    }
}

/// Documents (`.xml`, `.md`) merged by block (`merge_file`, sync.md 3.2);
/// anything else as [`KeepBoth`].
pub struct DocMerger;

impl Merger for DocMerger {
    fn mergeable(&self, path: &str) -> bool { Kind::of_name(path) != Kind::Other }
    fn merge(&self, path: &str, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> Merged {
        let kind = Kind::of_name(path);
        if kind == Kind::Other { return KeepBoth.merge(path, base, ours, theirs) }
        match merge_file(base, ours, theirs, kind) {
            FileMerge::Clean(b) => Merged::Clean(b),
            FileMerge::Conflicts { merged, regions, theirs } => Merged::Conflict { merged, theirs, regions: regions.len().max(1), places: regions },
        }
    }
}

// ------------------------------------------------------------ one sync

/// The first sync of a folder that has files, with a remote that has files too (2.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// Stop and say so ([`Outcome::needs_choice`]): the person picks between
    /// downloading into a new folder (sync that empty folder) and [`First::Merge`].
    Ask,
    /// Put the two together: a file both have, differently, keeps ours and gets theirs as a conflict copy.
    Merge,
}

pub struct Options<'a> {
    /// [`DocMerger`] unless set.
    pub merger: &'a dyn Merger,
    /// Where theirs goes when a file conflicts, e.g. `周报（冲突 · iPad · 11-22 14:30）.xml`
    /// for `周报.xml`; taken names get ` (2)`, ` (3)` …
    pub conflict_copy: &'a dyn Fn(&str) -> String,
    /// The commit message for the files a commit changes (see [`titles`]).
    pub message: &'a dyn Fn(&[String]) -> String,
    pub first: First,
    /// How many times to pull and merge again when another device pushed first.
    pub retries: usize,
    /// Files past this are not uploaded ([`TOO_LARGE`]).
    pub too_large: u64,
    /// Files past this are uploaded with a word ([`LARGE`]).
    pub large: u64,
    /// Where theirs goes when set (cloud sync, cloud-sync.md §6.5): a record
    /// kept off the folder, instead of a conflict copy next to the file.
    pub record_conflict: Option<&'a dyn Fn(&Found) -> Result<()>>,
    /// Told how many files, and bytes, this round has taken from the remote so far (a first download's progress).
    pub on_file: Option<&'a dyn Fn(u64, u64)>,
    /// Asked between a first download's batches: true ends the round there, what came settled
    /// and the rest left for the next sync ([`Outcome::stopped`]; the person paused, or the web
    /// worker taking a moment to keep what came).
    pub stop: Option<&'a dyn Fn() -> bool>,
    /// Set: the push goes in small requests, this told after each (a first upload's progress).
    pub on_sent: Option<&'a dyn Fn(super::Sent)>,
    /// This device's id: its own metadata (`.quiet/meta/<id>/`), which no other device writes,
    /// always goes up as it is here, never as a conflict with itself.
    pub own: Option<&'a str>,
    /// Set (cloud sync, cloud-sync.md §6.5.1): who made the remote's head (by its commit), and a clash
    /// made online, or by two apps on one computer, goes to the later write with no one asked — the
    /// other version kept in the folder's history ([`crate::objects`]). Only one made apart, offline,
    /// both sides changing much ([`OFFLINE_MS`], [`MANY_BLOCKS`]), is recorded for the person.
    pub other: Option<&'a dyn Fn(Option<&str>) -> Option<Other>>,
    /// Set: on the first sync of a folder put together with a library ([`First::Merge`]), a file both had apart (no
    /// common version), differently, isn't merged or settled by the later write: the library's stays where it is and
    /// this one goes beside it, under the name this gives (`周报 (Windows).md`), so the two are there to compare.
    pub both_kept: Option<&'a dyn Fn(&str) -> String>,
}

/// The remote head's maker, for [`Options::other`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Other {
    /// When it was made (ms since 1970).
    pub time: u64,
    /// By another app on this computer (the same device name: a preview beside the installed app, the CLI).
    pub same_machine: bool,
}

/// Changes waiting here this long (rounds failing for want of a network, or the oldest file changed
/// here since the last sync) were made offline: a clash with them may be the person's to settle.
pub const OFFLINE_MS: u64 = 5 * 60_000;
/// …when each side changed at least this many of the document's blocks; fewer go to the later write.
pub const MANY_BLOCKS: usize = 3;

/// Which side a clash went to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side { Ours, Theirs }

/// A clash's settling (`Options::other`): the later write's, or None, the person's (made apart,
/// offline, each side changing much).
fn later(other: Option<Other>, ours_ms: u64, offline: bool, many: impl FnOnce() -> bool) -> Option<Side> {
    let other = other.unwrap_or_default();
    if !other.same_machine && offline && many() { return None }
    Some(if ours_ms >= other.time { Side::Ours } else { Side::Theirs })
}

/// Whether both sides changed many blocks of a document since the base (anything else: yes).
fn both_many(path: &str, base: Option<&[u8]>, ours: &[u8], theirs: &[u8]) -> bool {
    let kind = Kind::of_name(path);
    let parse = |b: &[u8]| crate::merge_file::parse_doc(b, kind);
    match (base.and_then(parse), parse(ours), parse(theirs)) {
        (Some(b), Some(o), Some(t)) => crate::merge::changed(&b, &o) >= MANY_BLOCKS && crate::merge::changed(&b, &t) >= MANY_BLOCKS,
        _ => true,
    }
}

impl<'a> Options<'a> {
    /// Documents merged by block, asking on a first sync with files on both
    /// sides, three tries, GitHub's limits.
    pub fn new(conflict_copy: &'a dyn Fn(&str) -> String, message: &'a dyn Fn(&[String]) -> String) -> Self {
        Options { merger: &DocMerger, conflict_copy, message, first: First::Ask, retries: 3, too_large: TOO_LARGE, large: LARGE, record_conflict: None, on_file: None, stop: None, on_sent: None, own: None, other: None, both_kept: None }
    }
}

/// What a sync did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Put on the remote (changed or removed there).
    pub uploaded: Vec<String>,
    /// Taken from the remote (written or removed here).
    pub downloaded: Vec<String>,
    /// Changed on both sides and merged.
    pub merged: Vec<String>,
    /// Changed on both sides and not wholly merged: (the file, with ours where
    /// they differ; the conflict copy, theirs, or "" when recorded; how many places differ).
    pub conflicts: Vec<(String, String, usize)>,
    /// Past [`Options::too_large`]: not uploaded (path, size).
    pub too_large: Vec<(String, u64)>,
    /// Past [`Options::large`]: uploaded, but worth a word (path, size).
    pub large: Vec<(String, u64)>,
    /// Under a name some system can't write (`a:b.xml` on Windows …), here or on the remote: not synced.
    pub skipped: Vec<String>,
    /// The commit pushed; None when there was nothing to push.
    pub commit: Option<Sha>,
    /// First sync, both sides have files: nothing was done, see [`First::Ask`].
    pub needs_choice: bool,
    /// A first download ended early by [`Options::stop`]: what came is settled, nothing went up.
    pub stopped: bool,
}

/// Pull, merge, push: one sync of `folder` with `remote`, remembering in `dir`.
pub fn sync(folder: &dyn Folder, remote: &dyn SyncRemote, dir: &Path, o: &Options) -> Result<Outcome> {
    // What sync writes is another device's: no one here wrote it (`writers`).
    crate::writers::unrecorded(|| sync_inner(folder, remote, dir, o))
}

fn sync_inner(folder: &dyn Folder, remote: &dyn SyncRemote, dir: &Path, o: &Options) -> Result<Outcome> {
    let mut state = State::load(dir)?;
    let mut out = Outcome::default();
    for _ in 0..=o.retries {
        match round(folder, remote, dir, &mut state, o, &mut out) {
            Err(Error::Rejected) => continue,
            Err(Error::Offline(m)) => {
                // Offline from the first round that failed for it (`State::offline_since`).
                if let Ok(mut s) = State::load(dir) && s.offline_since == 0 { s.offline_since = crate::time::now_ms(); let _ = s.save(dir); }
                return Err(Error::Offline(m))
            }
            r => {
                r?;
                if state.offline_since != 0 { state.offline_since = 0; state.save(dir)?; }
                for list in [&mut out.uploaded, &mut out.downloaded, &mut out.merged] { list.sort(); list.dedup() }
                return Ok(out);
            }
        }
    }
    Err(Error::Rejected)
}

/// What a round does with one file.
enum Act { Take(Option<Sha>), Push, Merge(Sha) }

fn round(folder: &dyn Folder, remote: &dyn SyncRemote, dir: &Path, state: &mut State, o: &Options, out: &mut Outcome) -> Result<()> {
    let started = crate::time::now_ms();
    let mut times = HashMap::new();
    let mut ours = scan_timed(folder, state, &mut times)?;
    // A batch a power cut may have left unsettled: as if not here yet, so it comes again.
    for p in &state.writing { ours.remove(p); }
    let head = remote.head(&state.branch)?;
    // The branch is gone (or the repository emptied) after syncing with it:
    // start over as on a first sync with an empty remote, uploading all.
    if head.is_none() { state.commit = None; state.files.clear(); state.sending.clear() }
    // A push whose answer was lost and which landed after all (the head is it, or came after it):
    // as if the answer had come.
    if let Some(h) = &head && !state.sending.is_empty() {
        let mut landed = None;
        for (i, s) in state.sending.iter().enumerate().rev() {
            let Some(c) = s.commit.as_deref().filter(|c| s.parent == state.commit && s.parent.as_deref() != Some(*c)) else { continue };
            if c == h || remote.descends(h, c, state.commit.as_deref())? { landed = Some(i); break }
        }
        if let Some(i) = landed {
            let s = state.sending.remove(i);
            for (p, sha) in s.files {
                match sha {
                    Some(sha) => { let before = state.files.insert(p.clone(), sha.clone()); if o.record_conflict.is_some() { state.mine.insert(p, (before, sha)); } }
                    None => { state.files.remove(&p); state.mine.remove(&p); }
                }
            }
            state.commit = s.commit;
            state.sending.clear();
            state.save(dir)?;
        }
    }
    let base = state.files.clone();
    // Contents already in hand (a batch just fetched), by blob id.
    let mut known: HashMap<Sha, Vec<u8>> = HashMap::new();
    // The remote's file sizes by blob id, where its tree was read (a first sync).
    let mut sizes: HashMap<Sha, u64> = HashMap::new();
    let mut theirs: BTreeMap<String, Sha> = BTreeMap::new();
    match (&state.commit, &head) {
        (_, None) => {}
        (None, Some(h)) => {
            let tree = remote.tree(h)?;
            // Only Quiet's own bookkeeping (another device opened the library before any file reached it,
            // e.g. the web while this one's first upload was going): nothing to choose between.
            if !ours.is_empty() && o.first == First::Ask && tree.iter().any(|e| synced(&e.path) && !own_only(&e.path)) { out.needs_choice = true; return Ok(()) }
            // The list first, the contents as they are written (below).
            for e in tree {
                if !synced(&e.path) { continue }
                sizes.insert(e.sha.clone(), e.size);
                theirs.insert(e.path, e.sha);
            }
        }
        (Some(c), Some(h)) if c == h => theirs = base.clone(),
        (Some(c), Some(h)) => {
            theirs = base.clone();
            match remote.changed(c, h) {
                Ok(changes) => for ch in changes {
                    if let Some(p) = &ch.previous { theirs.remove(p); }
                    match ch.sha { Some(s) => { theirs.insert(ch.path, s); } None => { theirs.remove(&ch.path); } }
                },
                // The last synced commit is gone (history rewritten elsewhere): the head's tree.
                Err(Error::NotFound(_)) => theirs = remote.tree(h)?.into_iter().map(|e| (e.path, e.sha)).collect(),
                Err(e) => return Err(e),
            }
        }
    }
    theirs.retain(|p, _| synced(p));
    out.skipped = theirs.keys().filter(|p| !safe_path(p)).cloned().collect();
    theirs.retain(|p, _| safe_path(p));
    // Never our own version as theirs: a file the remote has just as a push whose answer was lost
    // put it (a remote that can't say whether that push landed) is where this device left it.
    let mut base = base;
    for s in &state.sending {
        for (p, sha) in &s.files {
            if theirs.get(p) != sha.as_ref() { continue }
            match sha { Some(x) => { base.insert(p.clone(), x.clone()); } None => { base.remove(p); } }
        }
    }
    let (mut ours, mut base) = (ours, base);
    // A name some system can't write (`a:b.xml` on Windows) stays here and is
    // listed, everywhere alike, so every device syncs the same files; the rest go on.
    let bad: Vec<String> = ours.keys().filter(|p| !safe_path(p)).cloned().collect();
    ours.retain(|p, _| safe_path(p));
    out.skipped.extend(bad);
    // The remote as it is, for the base from here on (`theirs` is rewritten with the moves still to make there).
    let remote_files = theirs.clone();
    let remote_moves = follow_moves(folder, &mut base, &mut ours, &mut theirs, out)?;

    let first = state.commit.is_none();
    let paths: BTreeSet<&String> = base.keys().chain(ours.keys()).chain(theirs.keys()).collect();
    let own = |p: &str| o.own.is_some_and(|id| !id.is_empty() && (p.strip_prefix(".quiet/meta/").and_then(|r| r.strip_prefix(id)).is_some_and(|r| r.starts_with('/') || r == ".json")
        || p.strip_prefix(".quiet/comments/").and_then(|r| r.strip_prefix(id)).is_some_and(|r| r.starts_with('/'))));
    let mut acts = vec![];
    for p in paths {
        let (b, l, r) = (base.get(p), ours.get(p), theirs.get(p));
        let act = if l == r { continue }
            // Joining a library (nothing synced yet), its marker is the library's, not the one
            // Quiet just wrote in the folder it was downloaded into (a conflict nobody can act on).
            else if l == b || (b.is_none() && r.is_some() && p == FORMAT_FILE) { Act::Take(r.cloned()) }
            // Unchanged there; or this device's own metadata, changed here: only it writes that, so ours is the latest.
            else if r == b || (l.is_some() && own(p)) { Act::Push }
            else {
                match (l, r) {
                    // Removed on one side, changed on the other: the change stays.
                    (None, Some(_)) => Act::Take(r.cloned()),
                    (Some(_), None) => Act::Push,
                    (Some(_), Some(r)) => Act::Merge(r.clone()),
                    (None, None) => continue,
                }
            };
        acts.push((p.clone(), act));
    }
    // The library's own records first (the marker, metadata): a first download stopped early has
    // them, so a folder shown while the rest comes is the library's from the start. Then the
    // pages and tables, the pictures and attachments last: a phone with 450 MB of pictures to
    // come has every page to read in the first seconds, not once the pictures are all there.
    // Empty folders' marks after everything: a removal tidying away the folder it left empty
    // doesn't take one that is to stay.
    acts.sort_by_key(|(p, _)| take_order(p));
    // Changes made here offline (`OFFLINE_MS`): rounds failing for want of a network since long
    // enough, or the oldest file changed here since the last sync waiting that long.
    let waited = |since: u64| since != 0 && started.saturating_sub(since) >= OFFLINE_MS;
    let offline = waited(state.offline_since) || ours.iter().filter(|(p, s)| base.get(*p) != Some(*s)).filter_map(|(p, _)| times.get(p)).min().is_some_and(|&t| waited(t));
    let maker = std::cell::OnceCell::new();

    // A first download takes small files in batches, each written as soon as its batch is
    // here, and large ones a piece at a time: the folder is never in memory at once (a phone
    // with 450 MB to come), and what arrived is on disk as the library has it, so a download
    // cut short (no network, the app stopped) goes on from there without fetching it again.
    // Each batch is written, then settled on the disk at once (not file by file: a thousand full
    // syncs cost a phone many seconds); its paths are noted as being written until it has settled.
    let mut batches: HashMap<usize, (Vec<Sha>, Vec<String>)> = HashMap::new();
    {
        let (mut start, mut cur, mut paths, mut size, mut queued) = (0, Vec::<Sha>::new(), Vec::<String>::new(), 0u64, HashSet::new());
        // The pages in batches of their own: on disk before the first pictures come.
        let picture = attachment;
        for (i, (p, act)) in acts.iter().enumerate() {
            let Act::Take(Some(sha)) = act else { continue };
            let Some(&n) = sizes.get(sha) else { continue };
            if n > BATCH_SMALL || !queued.insert(sha.clone()) { continue }
            let turn = paths.last().is_some_and(|q: &String| picture(q) != picture(p));
            if !cur.is_empty() && (turn || cur.len() == BATCH_COUNT || size + n > BATCH_BYTES) { batches.insert(start, (std::mem::take(&mut cur), std::mem::take(&mut paths))); size = 0 }
            if cur.is_empty() { start = i }
            cur.push(sha.clone());
            paths.push(p.clone());
            size += n;
        }
        if !cur.is_empty() { batches.insert(start, (cur, paths)); }
    }
    // The batch written so far: settled, then no longer noted (in that order, so a power cut costs it alone).
    let settle = |state: &mut State| -> Result<()> {
        if state.writing.is_empty() { return Ok(()) }
        folder.settle(&state.writing.iter().cloned().collect::<Vec<_>>())?;
        state.writing.clear();
        state.save(dir)
    };
    let fetch = |sha: &str, known: &mut HashMap<Sha, Vec<u8>>| -> Result<Vec<u8>> {
        match known.remove(sha) { Some(b) => Ok(b), None => remote.blob(sha) }
    };
    // What goes up: path → new contents (None: removed).
    let mut push: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();
    let mut taken_copies = HashSet::new();
    // Files whose conflict this round settled by keeping ours (for the commit's trailers).
    let mut kept: Vec<String> = vec![];
    let overwritten = std::cell::OnceCell::new();
    let (mut written, mut written_bytes) = (0u64, 0u64);
    for (i, (p, act)) in acts.into_iter().enumerate() {
        // Between batches (none in hand), with something taken: stop here if asked, the next sync goes on.
        if written > 0 && known.is_empty() && matches!(act, Act::Take(Some(_))) && o.stop.is_some_and(|f| f()) {
            settle(state)?;
            out.stopped = true;
            return Ok(())
        }
        if let Some((shas, paths)) = batches.remove(&i) {
            settle(state)?;
            known.extend(remote.blobs(&shas)?);
            // The next batch fetched while this one is written (on a computer one is ~1.5 s each way).
            if let Some(next) = batches.keys().filter(|&&k| k > i).min() { remote.prefetch(&batches[next].0) }
            state.writing = paths.into_iter().collect();
            state.save(dir)?;
        }
        match act {
            Act::Take(Some(sha)) => {
                written += 1;
                written_bytes += sizes.get(&sha).copied().unwrap_or(0);
                if let Some(f) = o.on_file { f(written, written_bytes) }
                // Not kept as a base nor compared: straight to the file, as it comes.
                if !known.contains_key(&sha) && !o.merger.mergeable(&p) && !(o.record_conflict.is_some() && state.mine.contains_key(&p)) {
                    folder.write_parts(&p, &mut |put| remote.blob_parts(&sha, put))?;
                    out.downloaded.push(p);
                    continue;
                }
                let batched = known.contains_key(&sha) && state.writing.contains(&p);
                let bytes = fetch(&sha, &mut known)?;
                // What it replaces here is a version of the folder's history first (one saved here a moment ago, not yet a commit).
                if let Some(root) = folder.root() && o.merger.mergeable(&p) && crate::objects::recording(root) && let Ok(here) = folder.read(&p) && here != bytes { crate::objects::before_sync(root, &p, &here) }
                if batched { folder.write_batched(&p, &bytes)?; keep_base_batched(dir, o, &p, &sha, &bytes) } else { folder.write(&p, &bytes)?; keep_base(dir, o, &p, &sha, &bytes) }
                // Our change, overwritten by another device that kept its own in a conflict: say so.
                if let (Some(record), Some((before, pushed))) = (o.record_conflict, state.mine.remove(&p))
                    && base.get(&p) == Some(&pushed) && !merges_itself(&p) && overwritten.get_or_init(|| kept_mine(remote, state.commit.as_deref(), head.as_deref())).contains(&p) {
                    let ours = base_blob(dir, remote, &pushed)?;
                    let before = match &before { Some(b) if o.merger.mergeable(&p) => Some(base_blob(dir, remote, b)?), _ => None };
                    let (merged, places) = match o.merger.merge(&p, before.as_deref(), &bytes, &ours) {
                        Merged::Conflict { merged, places, .. } => (merged, places),
                        Merged::Clean(_) => (vec![], vec![]),
                    };
                    if !merged.is_empty() { record(&Found { path: &p, merged: &merged, theirs: &ours, places: &places, reverse: true, commit: head.as_deref() })? }
                }
                out.downloaded.push(p);
            }
            Act::Take(None) => { folder.remove(&p)?; out.downloaded.push(p) }
            Act::Push => { let bytes = if ours.contains_key(&p) { Some(folder.read(&p)?) } else { None }; push.insert(p, bytes); }
            Act::Merge(sha) => {
                let mine = folder.read(&p)?;
                let other = fetch(&sha, &mut known)?;
                keep_base(dir, o, &p, &sha, &other);
                // Two folders put together: one file each, made apart. Both kept, the library's in its place.
                if let Some(name) = o.both_kept && first && !base.contains_key(&p) && !p.starts_with(".quiet/") && !merges_itself(&p) {
                    let copy = free_name(folder, &name(&p), &taken_copies);
                    folder.write(&copy, &mine)?;
                    folder.write(&p, &other)?;
                    taken_copies.insert(copy.clone());
                    push.insert(copy.clone(), Some(mine));
                    out.merged.push(p);
                    continue;
                }
                if merges_itself(&p) {
                    let m = merge_format(&mine, &other);
                    if m != mine { folder.write(&p, &m)? }
                    if m != other { push.insert(p.clone(), Some(m)); }
                    out.merged.push(p);
                    continue;
                }
                let b = match base.get(&p) { Some(s) if o.merger.mergeable(&p) => Some(base_blob(dir, remote, s)?), _ => None };
                match o.merger.merge(&p, b.as_deref(), &mine, &other) {
                    Merged::Clean(m) => {
                        if m != mine { folder.write(&p, &m)? }
                        if m != other { push.insert(p.clone(), Some(m)); }
                        out.merged.push(p);
                    }
                    Merged::Conflict { merged: m, theirs: t, regions, places } if let Some(f) = o.other
                        && let Some(side) = later(*maker.get_or_init(|| f(head.as_deref())), times.get(&p).copied().unwrap_or(started), offline, || both_many(&p, b.as_deref(), &mine, &other)) => {
                        let _ = (regions, places);
                        // The later write's where both changed the same blocks; the other kept in the history.
                        let m = match side {
                            Side::Ours => { if let Some(root) = folder.root() { crate::objects::lost_to_sync(root, &p, &t, &mine) } m }
                            Side::Theirs => {
                                if let Some(root) = folder.root() { crate::objects::before_sync(root, &p, &mine) }
                                match o.merger.merge(&p, b.as_deref(), &other, &mine) { Merged::Clean(x) => x, Merged::Conflict { merged, .. } => merged }
                            }
                        };
                        if m != mine { folder.write(&p, &m)? }
                        if m != other { push.insert(p.clone(), Some(m)); }
                        out.merged.push(p);
                    }
                    Merged::Conflict { merged: m, theirs: t, regions, places } => {
                        if m != mine { folder.write(&p, &m)? }
                        // A record (cloud), or a copy next to the file (GitHub).
                        let copy = match o.record_conflict {
                            Some(record) => { record(&Found { path: &p, merged: &m, theirs: &t, places: &places, reverse: false, commit: head.as_deref() })?; kept.push(p.clone()); String::new() }
                            None => {
                                let copy = free_name(folder, &(o.conflict_copy)(&p), &taken_copies);
                                folder.write(&copy, &t)?;
                                taken_copies.insert(copy.clone());
                                state.held.insert(copy.clone());
                                copy
                            }
                        };
                        if m != other { push.insert(p.clone(), Some(m)); }
                        out.conflicts.push((p, copy, regions));
                    }
                }
            }
        }
    }

    settle(state)?;

    // Moved here, changed there: the remote gets the move too, with the result.
    for (from, to) in remote_moves {
        push.insert(from, None);
        if folder.exists(&to) { push.insert(to.clone(), Some(folder.read(&to)?)); }
    }

    // Pulled and merged: the remote's head is the base from here on, also if
    // the push below is refused (then the next round merges from it).
    state.commit = head.clone();
    state.files = remote_files;
    let mut changes = vec![];
    for (p, bytes) in push {
        let size = bytes.as_ref().map_or(0, |b| b.len() as u64);
        if size > o.too_large { out.too_large.push((p, size)); continue }
        if size > o.large { out.large.push((p.clone(), size)) }
        changes.push((p, bytes));
    }
    out.too_large.dedup();
    out.large.dedup();
    // A library's first commit never of Quiet's bookkeeping alone: a device that only opened an empty
    // library would otherwise put it there first, and the device whose upload is under way
    // would find files on both sides.
    if changes.is_empty() || head.is_none() && changes.iter().all(|(p, _)| own_only(p)) { state.sending.clear(); return finish(dir, state) }
    // Noted before it goes, with the bases kept: if no answer comes, the next round finds out
    // whether it landed (attempts on an older head were settled when this round read the head).
    state.sending.retain(|s| s.parent == head);
    state.sending.push(Sending { commit: None, parent: head.clone(), files: changes.iter().map(|(p, b)| (p.clone(), b.as_deref().map(blob_sha))).collect() });
    if state.sending.len() > 8 { state.sending.remove(0); }
    // One file (an edit): its base synced. Many (a first upload's 500): ordered, not each pushed through
    // the drive's cache (two full syncs a file cost 4–20 s a thousand); state.save's full sync follows,
    // and a base a power cut still lost is fetched again (`base_blob`).
    let many = changes.len() > 1;
    for (p, b) in &changes { if let Some(b) = b { if many { keep_base_batched(dir, o, p, &blob_sha(b), b) } else { keep_base(dir, o, p, &blob_sha(b), b) } } }
    state.save(dir)?;
    let paths: Vec<String> = changes.iter().map(|(p, _)| p.clone()).collect();
    let mut message = (o.message)(&paths);
    let kept: Vec<&String> = kept.iter().filter(|k| paths.contains(k)).collect();
    if o.record_conflict.is_some() && !kept.is_empty() {
        message += "\n";
        for k in kept { message += &format!("\n{KEPT_MINE}{k}") }
    }
    // Who wrote what (an agent's files): `Quiet-By:` lines.
    let by = folder.root().map(|r| crate::writers::trailer_for(r, &paths)).unwrap_or_default();
    if !by.is_empty() { message = format!("{}\n\n{}", message.trim_end(), by.trim_end()); }
    let sent = match o.on_sent { Some(f) => remote.commit_sent(&state.branch, head.as_deref(), &changes, &message, f), None => remote.commit(&state.branch, head.as_deref(), &changes, &message) };
    let commit = match sent {
        Ok(c) => c,
        Err(e) => {
            // Refused: it never landed. Otherwise it may have: which commit it made, for the next round.
            if e == Error::Rejected { state.sending.pop(); } else if let Some(s) = state.sending.last_mut() { s.commit = remote.tried(); }
            let _ = state.save(dir);
            return Err(e)
        }
    };
    state.sending.clear();
    for (p, bytes) in changes {
        match bytes {
            Some(b) => {
                let sha = blob_sha(&b);
                if !many { keep_base(dir, o, &p, &sha, &b) }
                let before = state.files.insert(p.clone(), sha.clone());
                if o.record_conflict.is_some() { state.mine.insert(p, (before, sha)); }
            }
            None => { state.files.remove(&p); state.mine.remove(&p); }
        }
    }
    state.commit = Some(commit.clone());
    out.commit = Some(commit);
    if !by.is_empty() && let Some(r) = folder.root() { crate::writers::committed(r, &paths, started); }
    out.uploaded.extend(paths);
    finish(dir, state)
}

/// The files the commits after `from` up to `to` name in [`KEPT_MINE`] trailers.
fn kept_mine(remote: &dyn SyncRemote, from: Option<&str>, to: Option<&str>) -> HashSet<String> {
    let (Some(from), Some(to)) = (from, to) else { return HashSet::new() };
    remote.messages(from, to).unwrap_or_default().iter()
        .flat_map(|m| m.lines().filter_map(|l| l.strip_prefix(KEPT_MINE)).map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// The state saved, and bases no longer needed dropped.
fn finish(dir: &Path, state: &State) -> Result<()> {
    state.save(dir)?;
    let mut wanted: HashSet<&str> = state.files.values().map(String::as_str).collect();
    for (before, pushed) in state.mine.values() { wanted.extend(before.as_deref()); wanted.insert(pushed); }
    if let Ok(rd) = vfs::read_dir(dir.join(BASES)) {
        for e in rd.flatten() {
            if !e.file_name().to_str().is_some_and(|n| wanted.contains(n)) { let _ = vfs::remove_file(e.path()); }
        }
    }
    Ok(())
}

/// Files one side moved unchanged since `base` (by contents: a file gone
/// from its path whose exact bytes turned up at one new path), from → to.
fn moves(base: &BTreeMap<String, Sha>, side: &BTreeMap<String, Sha>) -> BTreeMap<String, String> {
    let mut gone: HashMap<&Sha, Vec<&String>> = HashMap::new();
    let mut new: HashMap<&Sha, Vec<&String>> = HashMap::new();
    for (p, s) in base { if !side.contains_key(p) { gone.entry(s).or_default().push(p) } }
    for (p, s) in side { if !base.contains_key(p) { new.entry(s).or_default().push(p) } }
    gone.iter().filter_map(|(s, from)| match (from.as_slice(), new.get(s)?.as_slice()) { ([f], [t]) => Some(((*f).clone(), (*t).clone())), _ => None }).collect()
}

/// Folders a side moved whole (every file in it under its old path moved to
/// the same place under one new path, and nothing left there), old → new.
fn folder_moves(base: &BTreeMap<String, Sha>, side: &BTreeMap<String, Sha>, moved: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (from, to) in moved {
        let (f, t): (Vec<&str>, Vec<&str>) = (from.split('/').collect(), to.split('/').collect());
        let k = f.iter().rev().zip(t.iter().rev()).take_while(|(a, b)| a == b).count();
        if k == 0 || k >= f.len() || k >= t.len() { continue }
        let (d, d2) = (f[..f.len() - k].join("/"), t[..t.len() - k].join("/"));
        if out.iter().any(|(a, _)| *a == d) { continue }
        let pre = format!("{d}/");
        let whole = base.keys().filter(|p| p.starts_with(&pre)).all(|p| moved.get(p).is_some_and(|q| *q == format!("{d2}/{}", &p[pre.len()..])));
        if whole && !side.keys().any(|p| p.starts_with(&pre)) { out.push((d, d2)) }
    }
    out
}

/// Renames (cloud-sync.md §6.2): a file one side moved and the other changed
/// ends up once, at the new path, with the change, instead of twice. When
/// both moved it, this side's name wins (the later). A file the other side
/// added to a folder one side moved lands in the moved folder. Moves made
/// here are done to the folder now; moves to make on the remote are
/// returned (from → to) and `theirs` is rewritten as if they were made.
/// `base` follows so the file still merges three ways.
fn follow_moves(folder: &dyn Folder, base: &mut BTreeMap<String, Sha>, ours: &mut BTreeMap<String, Sha>, theirs: &mut BTreeMap<String, Sha>, out: &mut Outcome) -> Result<Vec<(String, String)>> {
    let (mine, other) = (moves(base, ours), moves(base, theirs));
    let (mine_dirs, other_dirs) = (folder_moves(base, ours, &mine), folder_moves(base, theirs, &other));
    let mut remote = vec![];
    let mut local = vec![];
    for (from, to) in &other {
        // Moved there, changed (and not moved) here: move it here too.
        if mine.contains_key(from) || ours.contains_key(to) { continue }
        if let Some(l) = ours.get(from) && Some(l) != base.get(from) { local.push((from.clone(), to.clone())) }
    }
    for (d, d2) in &other_dirs {
        let pre = format!("{d}/");
        for p in ours.keys().filter(|p| p.starts_with(&pre) && !base.contains_key(*p) && !theirs.contains_key(*p)) {
            let to = format!("{d2}/{}", &p[pre.len()..]);
            if !ours.contains_key(&to) && !theirs.contains_key(&to) { local.push((p.clone(), to)) }
        }
    }
    for (from, to) in local {
        let Some(sha) = ours.remove(&from) else { continue };
        folder.write(&to, &folder.read(&from)?)?;
        folder.remove(&from)?;
        ours.insert(to.clone(), sha);
        if let Some(b) = base.remove(&from) { base.insert(to.clone(), b); }
        out.downloaded.extend([from, to]);
    }
    for (from, to) in &mine {
        if theirs.contains_key(to) { continue }
        // Moved here; there changed, or moved elsewhere: theirs comes here.
        let at = match other.get(from) { Some(t) if t != to && !ours.contains_key(t) => t.clone(), Some(_) => continue, None => from.clone() };
        let Some(r) = theirs.get(&at) else { continue };
        if at == *from && Some(r) == base.get(from) { continue }
        let r = r.clone();
        theirs.remove(&at);
        theirs.insert(to.clone(), r);
        if let Some(b) = base.remove(from) { base.insert(to.clone(), b); }
        remote.push((at, to.clone()));
    }
    for (d, d2) in &mine_dirs {
        let pre = format!("{d}/");
        let added: Vec<String> = theirs.keys().filter(|p| p.starts_with(&pre) && !base.contains_key(*p) && !ours.contains_key(*p)).cloned().collect();
        for p in added {
            let to = format!("{d2}/{}", &p[pre.len()..]);
            if ours.contains_key(&to) || theirs.contains_key(&to) { continue }
            let r = theirs.remove(&p).expect("listed");
            theirs.insert(to.clone(), r);
            remote.push((p, to));
        }
    }
    Ok(remote)
}

/// The folder's synced files by id, reading only those whose size or time changed.
fn scan(folder: &dyn Folder, state: &mut State) -> Result<BTreeMap<String, Sha>> { scan_timed(folder, state, &mut HashMap::new()) }

/// [`scan`], with each file's time (ms since 1970) where known.
fn scan_timed(folder: &dyn Folder, state: &mut State, times: &mut HashMap<String, u64>) -> Result<BTreeMap<String, Sha>> {
    let files = folder.list()?;
    let present: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    // A conflict copy the person removed is dealt with.
    state.held.retain(|p| present.contains(p.as_str()));
    // A file changed within the last two seconds may change again without its
    // time moving (coarse clocks): read it next time too.
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut out = BTreeMap::new();
    let mut seen = BTreeMap::new();
    // A file left in iCloud (its placeholder here) is as it was last synced: not gone, not changed.
    // One never synced waits until it is downloaded.
    for real in files.iter().filter_map(|f| placeholder(&f.path)) {
        if present.contains(real.as_str()) || !synced(&real) { continue }
        if let Some(sha) = state.files.get(&real) { out.insert(real, sha.clone()); }
    }
    for f in files {
        if !synced(&f.path) || state.held.contains(&f.path) { continue }
        let sha = match state.seen.get(&f.path) {
            Some(s) if f.modified != 0 && s.size == f.size && s.modified == f.modified => s.sha.clone(),
            _ => blob_sha(&folder.read(&f.path)?),
        };
        if f.modified != 0 && now.saturating_sub(f.modified) > 2_000_000_000 {
            seen.insert(f.path.clone(), Seen { size: f.size, modified: f.modified, sha: sha.clone() });
        }
        if f.modified != 0 { times.insert(f.path.clone(), (f.modified / 1_000_000) as u64); }
        out.insert(f.path, sha);
    }
    state.seen = seen;
    Ok(out)
}

/// The base of a merge: cached, or fetched by its id.
fn base_blob(dir: &Path, remote: &dyn SyncRemote, sha: &str) -> Result<Vec<u8>> {
    if let Ok(b) = vfs::read(dir.join(BASES).join(sha)) && blob_sha(&b) == sha { return Ok(b) }
    remote.blob(sha)
}

/// [`keep_base`] in a first download's batch: ordered, not synced (a base lost to a power cut is fetched again).
fn keep_base_batched(dir: &Path, o: &Options, path: &str, sha: &str, bytes: &[u8]) {
    if !o.merger.mergeable(path) { return }
    let d = dir.join(BASES);
    if vfs::create_dir_all(&d).is_ok() && !d.join(sha).fs_is_file() { let _ = crate::store::write_atomic_with(&d.join(sha), bytes, false, crate::store::Flush::Ordered); }
}

/// A mergeable file's contents kept as a future base.
fn keep_base(dir: &Path, o: &Options, path: &str, sha: &str, bytes: &[u8]) {
    if !o.merger.mergeable(path) { return }
    let d = dir.join(BASES);
    if vfs::create_dir_all(&d).is_ok() && !d.join(sha).fs_is_file() { let _ = crate::store::write_atomic(&d.join(sha), bytes); }
}

/// `name`, or `name (2)`, `name (3)` … before the extension, whichever is free.
fn free_name(folder: &dyn Folder, name: &str, taken: &HashSet<String>) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !s.ends_with('/') && !e.contains('/') => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let free = |n: &str| !folder.exists(n) && !taken.contains(n);
    if free(name) { return name.to_string() }
    (2..).map(|i| format!("{stem} ({i}){ext}")).find(|n| free(n)).expect("a free name")
}

#[cfg(test)]
mod tests;
