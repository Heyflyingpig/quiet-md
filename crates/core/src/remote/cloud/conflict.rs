//! Conflict records (cloud-sync.md §6.5): where cloud sync puts "theirs"
//! when both devices changed the same blocks, instead of the conflict copy
//! GitHub sync writes next to the file. A record lives only on the device
//! that found the conflict, in the app's data (never in the folder, so it is
//! never synced); the editor shows a bar over each region it names and
//! [`apply`]s the person's pick, then the record goes.
//!
//! `<app data>/roots/<folder key>/conflicts/<path id>/<time>.json`, the path
//! id being a hash of the file's path in the folder.

use super::super::{Error, Result};
use crate::merge::Conflict as Place;
use crate::merge_file::{self, Kind};
use crate::model::{Block, Document};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// The file's path in the folder when the conflict was found.
    pub path: String,
    /// The other device's whole file, as it was.
    #[serde(with = "b64")]
    pub theirs: Vec<u8>,
    pub theirs_device: String,
    /// That device's id, where known (records from before it was kept have none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub theirs_device_id: String,
    /// Where ours was kept over theirs; empty: the whole file (not a document, or no common base).
    pub regions: Vec<Region>,
    /// Milliseconds since 1970.
    pub time: u64,
    /// Reversed (`engine::Found::reverse`): the file took the other device's
    /// blocks, which it kept over ours in a conflict; `theirs` holds ours that
    /// lost. Picks keep their meaning on the file: Mine leaves it, Theirs puts
    /// ours back, Both keeps both.
    #[serde(default)]
    pub reverse: bool,
    /// Not another device's: a program on this computer (an agent, a script) changed the file
    /// while it was edited here, and the editor's save merged the two (`Store::save_editor_since`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
}

/// One place where ours was kept: `len` blocks from `start` among the
/// children of the block at `parent` (indices; empty: the document's own
/// blocks), as the merged file had them, with both sides' blocks as DocxXML.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub parent: Vec<usize>,
    pub start: usize,
    pub len: usize,
    /// Our blocks there (what the file had), to find them again after edits.
    pub ours: String,
    /// Their blocks there, which lost.
    pub theirs: String,
    /// The document's title, icon or cover conflicted instead of blocks.
    #[serde(default)]
    pub head: bool,
}

/// What the person picked on a bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick { Mine, Theirs, Both }

fn fragment(blocks: &[Block]) -> String {
    crate::docxml::serialize(&Document { title: Default::default(), icon: None, cover: None, blocks: blocks.to_vec(), props: None, comments: vec![] })
}

/// The record for a conflict sync just found (`engine::Found`).
pub fn from_found(path: &str, merged: &[u8], theirs: &[u8], places: &[Place], device: &str, time: u64) -> Conflict {
    let doc = merge_file::parse_doc(merged, Kind::of_name(path));
    let regions = places.iter().filter_map(|p| match p {
        Place::Blocks { parent, start, len, theirs } => {
            let list = siblings(doc.as_ref()?, parent)?;
            let ours = list.get(*start..*start + *len)?;
            Some(Region { parent: parent.clone(), start: *start, len: *len, ours: fragment(ours), theirs: fragment(theirs), head: false })
        }
        _ => Some(Region { parent: vec![], start: 0, len: 0, ours: String::new(), theirs: String::new(), head: true }),
    }).collect();
    Conflict { path: path.into(), theirs: theirs.to_vec(), theirs_device: device.into(), theirs_device_id: String::new(), regions, time, reverse: false, outside: false }
}

fn siblings<'a>(doc: &'a Document, parent: &[usize]) -> Option<&'a Vec<Block>> {
    let mut list = &doc.blocks;
    for &i in parent { list = &list.get(i)?.children }
    Some(list)
}

fn siblings_mut<'a>(doc: &'a mut Document, parent: &[usize]) -> Option<&'a mut Vec<Block>> {
    let mut list = &mut doc.blocks;
    for &i in parent { list = &mut list.get_mut(i)?.children }
    Some(list)
}

fn blocks_of(xml: &str) -> Vec<Block> { if xml.is_empty() { vec![] } else { crate::docxml::parse(xml).map(|d| d.blocks).unwrap_or_default() } }

/// The file `current` with `pick` applied to every region of `c`; None
/// when nothing changes (Mine). A region whose blocks were edited since and
/// aren't found takes theirs where ours was, Theirs as Both.
/// A whole-file conflict with Theirs takes their file; with Both, their
/// blocks go after ours. Regions whose blocks were changed since are left.
pub fn apply(current: &[u8], c: &Conflict, pick: Pick) -> Option<Vec<u8>> {
    if pick == Pick::Mine { return None }
    let kind = Kind::of_name(&c.path);
    let whole = c.regions.is_empty() || c.regions.iter().all(|r| r.head);
    if whole && pick == Pick::Theirs { return Some(c.theirs.clone()) }
    let mut doc = merge_file::parse_doc(current, kind)?;
    if whole {
        doc.blocks.extend(merge_file::parse_doc(&c.theirs, kind)?.blocks);
    } else {
        let mut regions: Vec<&Region> = c.regions.iter().filter(|r| !r.head).collect();
        // Last first, so earlier positions stay right.
        regions.sort_by(|a, b| [&b.parent[..], &[b.start]].concat().cmp(&[&a.parent[..], &[a.start]].concat()));
        let mut changed = false;
        for r in regions {
            let Some(list) = siblings_mut(&mut doc, &r.parent) else { continue };
            let key = |bs: &[Block]| fragment(bs);
            // Where ours is now: where it was, or the nearest run equal to it.
            let at = if list.get(r.start..r.start + r.len).is_some_and(|bs| key(bs) == r.ours) { Some(r.start) }
                else if r.len == 0 { Some(r.start.min(list.len())) }
                else { (0..=list.len().saturating_sub(r.len)).filter(|&i| key(&list[i..i + r.len]) == r.ours).min_by_key(|&i| i.abs_diff(r.start)) };
            let theirs = blocks_of(&r.theirs);
            // ours edited since and not found: theirs goes where ours was, for either pick (the bar said so)
            let Some(at) = at else { if theirs.is_empty() { continue } let at = r.start.min(list.len()); list.splice(at..at, theirs); changed = true; continue };
            match pick {
                Pick::Theirs => { list.splice(at..at + r.len, theirs); }
                _ => { let end = at + r.len; list.splice(end..end, theirs); }
            }
            changed = true;
        }
        if !changed { return None }
    }
    Some(merge_file::write_doc(&doc, std::str::from_utf8(current).unwrap_or(""), kind).into_bytes())
}

/// Whether a reversed record has nothing left to tell: the blocks of ours it says lost are in
/// `current` again, every one (the device that kept its own over them then picked 都保留, or
/// took them). A whole-file one when the file is ours again. Other records are the person's to pick.
pub fn settled(c: &Conflict, current: &[u8]) -> bool {
    if !c.reverse { return false }
    let regions: Vec<&Region> = c.regions.iter().filter(|r| !r.head).collect();
    if regions.is_empty() { return current == c.theirs.as_slice() }
    let Some(doc) = merge_file::parse_doc(current, Kind::of_name(&c.path)) else { return false };
    fn holds(list: &[Block], run: &str, n: usize) -> bool {
        (n <= list.len() && (0..=list.len() - n).any(|i| fragment(&list[i..i + n]) == run)) || list.iter().any(|b| holds(&b.children, run, n))
    }
    regions.iter().all(|r| {
        let lost = blocks_of(&r.theirs);
        !lost.is_empty() && holds(&doc.blocks, &fragment(&lost), lost.len())
    })
}

// ------------------------------------------------------------ on disk

/// The folder that holds one top-level folder's records.
pub fn dir(app_data: &Path, root_key: &str) -> PathBuf { app_data.join("roots").join(root_key).join("conflicts") }

fn path_id(path: &str) -> String { let mut h = sha1_smol::Sha1::new(); h.update(path.as_bytes()); h.digest().to_string()[..16].to_string() }

/// Writes a record; returns its file.
pub fn save(app_data: &Path, root_key: &str, c: &Conflict) -> Result<PathBuf> {
    let d = dir(app_data, root_key).join(path_id(&c.path));
    crate::vfs::create_dir_all(&d).map_err(|e| Error::Local(format!("{}: {e}", d.display())))?;
    let p = d.join(format!("{}.json", c.time));
    let bytes = serde_json::to_vec_pretty(c).map_err(|e| Error::Local(e.to_string()))?;
    crate::store::write_atomic(&p, &bytes).map_err(|e| Error::Local(format!("{}: {e}", p.display())))?;
    Ok(p)
}

/// The ids this device goes by in `app_data`: one per service it signed in to (`local::Config`), and
/// the one its metadata goes by (`meta::device`, `device.json`), which is all a browser's page has.
fn own_ids(app_data: &Path) -> Vec<String> {
    #[derive(Deserialize)]
    struct Config { #[serde(default, alias = "id")] device_id: String }
    let read = |p: PathBuf| serde_json::from_slice::<Config>(&crate::vfs::read(p).ok()?).ok();
    crate::vfs::read_dir(app_data.join("cloud")).into_iter().flatten().flatten().filter_map(|e| read(e.path().join("config.json")))
        .chain(read(app_data.join("device.json")))
        .map(|c| c.device_id).filter(|id| !id.is_empty()).collect()
}

/// Whether a record was never anything to decide, and goes as it is found:
/// - a file that now comes together on its own (`engine::merges_itself`: the library's marker,
///   which a web or desktop copy opened mid-download gave an id of its own);
/// - this device against itself (a push whose answer was lost, pulled back as another's by
///   builds before `engine::State::sending`), or this device's own metadata, which only it writes;
/// - another app on this computer (its name: a preview beside the installed app), whose edits and
///   this one's are one person's one after the other, the later's kept (`engine::Options::other`;
///   records made before 0.2.6 said otherwise). The file has this one's.
fn moot(c: &Conflict, own: &[String]) -> bool {
    let own_meta = |id: &String| c.path.strip_prefix(".quiet/meta/").and_then(|r| r.strip_prefix(id.as_str())).is_some_and(|r| r.starts_with('/') || r == ".json")
        || c.path.strip_prefix(".quiet/comments/").and_then(|r| r.strip_prefix(id.as_str())).is_some_and(|r| r.starts_with('/'));
    crate::remote::engine::merges_itself(&c.path) || own.contains(&c.theirs_device_id) || own.iter().any(own_meta)
        || (!c.outside && !c.theirs_device.is_empty() && c.theirs_device == crate::store::device().label())
}

fn read_dir_records(d: &Path, own: &[String]) -> Vec<(PathBuf, Conflict)> {
    crate::vfs::read_dir(d).into_iter().flatten().flatten()
        .filter_map(|e| { let p = e.path(); let c: Conflict = serde_json::from_slice(&crate::vfs::read(&p).ok()?).ok()?; Some((p, c)) })
        .filter(|(p, c)| !moot(c, own) || resolve(p).is_err())
        .collect()
}

/// A file's records, oldest first.
pub fn load(app_data: &Path, root_key: &str, path: &str) -> Vec<(PathBuf, Conflict)> {
    let mut out = read_dir_records(&dir(app_data, root_key).join(path_id(path)), &own_ids(app_data));
    out.retain(|(_, c)| c.path == path);
    out.sort_by_key(|(_, c)| c.time);
    out
}

/// Every record of a top-level folder, oldest first.
pub fn all(app_data: &Path, root_key: &str) -> Vec<(PathBuf, Conflict)> {
    let own = own_ids(app_data);
    let mut out: Vec<_> = crate::vfs::read_dir(dir(app_data, root_key)).into_iter().flatten().flatten().flat_map(|e| read_dir_records(&e.path(), &own)).collect();
    out.sort_by_key(|(_, c)| c.time);
    out
}

/// How many records a top-level folder has, for its status.
pub fn count(app_data: &Path, root_key: &str) -> usize { all(app_data, root_key).len() }

/// A file was renamed: its records follow.
pub fn rename(app_data: &Path, root_key: &str, from: &str, to: &str) -> Result<()> {
    for (f, mut c) in load(app_data, root_key, from) { c.path = to.into(); save(app_data, root_key, &c)?; resolve(&f)? }
    Ok(())
}

/// The record is done with.
pub fn resolve(file: &Path) -> Result<()> {
    match crate::vfs::remove_file(file) {
        Ok(()) => { if let Some(d) = file.parent() { let _ = crate::vfs::remove_dir(d); } Ok(()) }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Local(format!("{}: {e}", file.display()))),
    }
}

// ------------------------------------------------------------ the list

/// One record as 设置 › 同步 › 待确认的改动 and `quiet sync conflicts` list it: the file it is about
/// now (followed when it moved), who changed it, and whether the file is still there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub record: PathBuf,
    pub path: String,
    pub device: String,
    pub time: u64,
    /// How many places it names (a pick settles them all); 1 for a whole file.
    pub places: usize,
    pub reverse: bool,
    pub outside: bool,
    /// The file is no longer at `path` and wasn't found elsewhere in the folder (deleted, or moved
    /// to a name of its own): only their version can come back, or the record go.
    pub gone: bool,
}

/// Every record of a top-level folder at `root`, oldest first, each on its file as it is now. A
/// record whose file is gone follows it when the folder has exactly one file of the same name
/// elsewhere (moved outside Quiet, which would have [`rename`]d it); otherwise it says `gone`.
pub fn pending(app_data: &Path, root_key: &str, root: &Path) -> Vec<Pending> {
    use crate::remote::engine::{Dir, Folder};
    let folder = Dir(root.to_path_buf());
    let mut files: Option<Vec<String>> = None;
    all(app_data, root_key).into_iter().map(|(mut record, c)| {
        let mut path = c.path.clone();
        let mut gone = !folder.exists(&path);
        if gone {
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let files = files.get_or_insert_with(|| folder.list().map(|l| l.into_iter().map(|f| f.path).collect()).unwrap_or_default());
            let same: Vec<&String> = files.iter().filter(|f| !f.starts_with(".quiet/") && f.rsplit('/').next() == Some(name.as_str())).collect();
            if let [to] = same[..] {
                let moved = Conflict { path: to.clone(), ..c.clone() };
                if let Ok(p) = save(app_data, root_key, &moved) { let _ = resolve(&record); record = p; path = to.clone(); gone = false; }
            }
        }
        Pending { record, path, device: c.theirs_device.clone(), time: c.time, places: c.regions.len().max(1), reverse: c.reverse, outside: c.outside, gone }
    }).collect()
}

/// A pick made away from the page (the list's buttons, `quiet sync resolve`): applied to the file
/// in `root`, then the record goes. With the file gone, Theirs and Both bring their version back
/// and Mine lets the record go.
pub fn settle(root: &Path, record: &Path, pick: Pick) -> Result<()> {
    use crate::remote::engine::{Dir, Folder};
    let bytes = crate::vfs::read(record).map_err(|e| Error::Local(format!("{}: {e}", record.display())))?;
    let c: Conflict = serde_json::from_slice(&bytes).map_err(|e| Error::Local(format!("{}: {e}", record.display())))?;
    let folder = Dir(root.to_path_buf());
    if !folder.exists(&c.path) {
        if pick != Pick::Mine { folder.write(&c.path, &c.theirs)? }
    } else {
        let current = folder.read(&c.path)?;
        if let Some(b) = apply(&current, &c, pick) { folder.write(&c.path, &b)? }
    }
    resolve(record)
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> { s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(b)) }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD.decode(s).map_err(serde::de::Error::custom)
    }
}
