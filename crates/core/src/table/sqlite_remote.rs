//! The 数据表 file in the web build, which has no SQLite. In an agent's panel the panel's server
//! does the work on the real file, with `sqlite.rs` itself (`set_remote`; integrations/codex/PANEL.md,
//! "数据表"): the same calls, each a request that returns when the file is read or written.
//! Anywhere else there is no way to the file: `available()` is false and every call fails
//! (`is_table_file` says yes, as the web build's listing always did).

use super::model::Base;
use super::ops::Dirty;
use super::wire;
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The way to the panel's server: `call(op, file, query, body)` answers the body, or the status and
/// what the server said (409: the file's stamp now).
#[derive(Clone, Copy)]
pub struct Remote { pub call: fn(&str, &Path, &[(&str, &str)], &[u8]) -> Result<Vec<u8>, (u16, String)> }

static REMOTE: Mutex<Option<Remote>> = Mutex::new(None);
/// What the server said of each file's kind, with the size and times it had then.
static KIND: Mutex<Option<HashMap<PathBuf, (u64, Option<(u64, u64)>, bool)>>> = Mutex::new(None);

pub fn set_remote(r: Remote) { *REMOTE.lock().unwrap() = Some(r); }
/// Whether table files can be read and written here (an agent's panel).
pub fn available() -> bool { REMOTE.lock().unwrap().is_some() }

/// A save made over a stamp the file no longer has (`save_over`): nothing was written.
#[derive(Debug)]
pub struct Changed(pub Option<u64>);
impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("数据库文件在别处改过了，没有写入") }
}
impl std::error::Error for Changed {}

fn call(op: &str, path: &Path, q: &[(&str, &str)], body: &[u8]) -> Result<Vec<u8>> {
    let r = (*REMOTE.lock().unwrap()).ok_or_else(|| anyhow!("{}: 数据表 isn't available here", path.display()))?;
    (r.call)(op, path, q, body).map_err(|(status, said)| if status == 409 { anyhow::Error::new(Changed(said.parse().ok())) } else { anyhow!("{}: {said}", path.display()) })
}

fn count(b: Vec<u8>) -> usize { String::from_utf8_lossy(&b).trim().parse().unwrap_or(0) }

/// Make the file (an error if it is there already) and write `base` to it.
pub fn create(path: &Path, base: &Base) -> Result<()> { call("create", path, &[], &wire::encode(base, &Dirty::default())).map(drop) }

/// Write what `dirty` says changed (`sqlite::save`).
pub fn save(path: &Path, base: &Base, dirty: &Dirty) -> Result<()> { save_over(path, base, dirty, None) }

/// `save`, unless the file's stamp is no longer `seen` (Some): then nothing is written and the
/// error is a `Changed`.
pub fn save_over(path: &Path, base: &Base, dirty: &Dirty, seen: Option<u64>) -> Result<()> {
    if dirty.is_clean() { return Ok(()); }
    let seen = seen.map_or_else(|| "*".to_string(), |s| s.to_string());
    call("save", path, &[("base", &seen)], &wire::encode(base, dirty)).map(drop)
}

/// The file's `sqlite::stamp`.
pub fn stamp(path: &Path) -> Option<u64> { call("stamp", path, &[], &[]).ok().and_then(|b| String::from_utf8(b).ok()?.trim().parse().ok()) }

/// Whether `path` is a 数据表 file (`sqlite::is_table_file`), asked again only when the file changed.
pub fn is_table_file(path: &Path) -> bool {
    if !available() { return true }
    let now = (crate::vfs::metadata(path).map_or(0, |m| m.len()), crate::vfs::file_times(path));
    if let Some(&(len, at, yes)) = KIND.lock().unwrap().as_ref().and_then(|k| k.get(path)) && (len, at) == now { return yes }
    let yes = call("is", path, &[], &[]).is_ok_and(|b| b == b"1");
    KIND.lock().unwrap().get_or_insert_default().insert(path.to_path_buf(), (now.0, now.1, yes));
    yes
}

pub fn load(path: &Path) -> Result<Base> { load_marked(path).map(|(base, _)| base) }

/// `sqlite::load_marked`: the base and the rows the file has to be told about.
pub fn load_marked(path: &Path) -> Result<(Base, Dirty)> { wire::decode(&call("load", path, &[], &[])?) }

/// `sqlite::all_text`.
pub fn all_text(path: &Path) -> Result<String> { Ok(String::from_utf8_lossy(&call("text", path, &[], &[])?).into_owned()) }

/// `sqlite::rewrite_notes`: the file's 笔记 cells come here, the new paths go back.
pub fn rewrite_notes(path: &Path, f: impl Fn(&str) -> Option<String>) -> Result<usize> {
    let hrefs: Vec<String> = serde_json::from_slice(&call("notes", path, &[], &[])?)?;
    let map: HashMap<String, String> = hrefs.into_iter().filter_map(|h| f(&h).map(|n| (h, n))).collect();
    if map.is_empty() { return Ok(0) }
    Ok(count(call("rewrite", path, &[], &serde_json::to_vec(&map)?)?))
}

/// `sqlite::replace_text`.
pub fn replace_text(path: &Path, from: &str, to: &str) -> Result<usize> { Ok(count(call("replace", path, &[("from", from), ("to", to)], &[])?)) }
