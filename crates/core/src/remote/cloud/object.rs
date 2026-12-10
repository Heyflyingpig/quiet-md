//! The objects a library is made of (cloud-sync.md §2): the contract between
//! this engine and the service, mirrored in `cloud/shared/objects.ts`.
//!
//! Every object is named by a git-style SHA-1 over `"<kind> <length>\0"` and
//! its bytes, so a blob's id is [`blob_sha`] and a file on disk can be
//! compared with the cloud's without fetching it. Objects never change once
//! written; only garbage collection removes them.
//!
//! - blob: a file's bytes; a file past [`CHUNK_THRESHOLD`] is not stored as
//!   one blob but as [`CHUNK_SIZE`] blobs listed by a [`Chunks`] object, its
//!   tree item keeping the whole file's blob id (what sync compares) and
//!   naming the list in `chunks`.
//! - tree: one directory, its [`Item`]s sorted by name, compact JSON.
//! - commit: a [`Commit`], compact JSON.

use super::super::{Error, Result, Sha, blob_sha};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The version of this format; a commit says which it was written in.
pub const OBJECT_VERSION: u32 = 1;
/// Files past this are split into chunks.
pub const CHUNK_THRESHOLD: u64 = 32 * 1024 * 1024;
/// The size of every chunk but a file's last.
pub const CHUNK_SIZE: u64 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Blob, Tree, Commit, Chunks }

impl Kind {
    pub fn name(self) -> &'static str {
        match self { Kind::Blob => "blob", Kind::Tree => "tree", Kind::Commit => "commit", Kind::Chunks => "chunks" }
    }
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s { "blob" => Kind::Blob, "tree" => Kind::Tree, "commit" => Kind::Commit, "chunks" => Kind::Chunks, _ => return None })
    }
}

/// An object's id: SHA-1 over `"<kind> <length>\0"` and the bytes.
pub fn object_sha(kind: Kind, bytes: &[u8]) -> Sha {
    let mut h = sha1_smol::Sha1::new();
    h.update(format!("{} {}\0", kind.name(), bytes.len()).as_bytes());
    h.update(bytes);
    h.digest().to_string()
}

/// 40 lowercase hex digits.
pub fn is_sha(s: &str) -> bool { s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind { File, Dir }

/// One entry of a tree. Field order is the encoding's: keep it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    /// A file's blob id (the whole file's, also when chunked), a directory's tree id.
    pub sha: Sha,
    /// A file's size in bytes; absent for a directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// A chunked file: its [`Chunks`] object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunks: Option<Sha>,
    /// An encrypted library (cloud-e2ee.md §3.3): a file's sealed blob (when not chunked; `sha`
    /// stays the plaintext's blob id, what sync compares). Never in a plain tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Sha>,
    /// An encrypted library: the epoch of what [`stored`](Self::stored) names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<u32>,
}

impl Item {
    pub fn file(name: &str, sha: Sha, size: u64, chunks: Option<Sha>) -> Item { Item { name: name.into(), kind: ItemKind::File, sha, size: Some(size), chunks, id: None, e: None } }
    pub fn dir(name: &str, sha: Sha) -> Item { Item { name: name.into(), kind: ItemKind::Dir, sha, size: None, chunks: None, id: None, e: None } }
    /// The object that holds this item's contents: the chunk list of a chunked file, an encrypted
    /// library's sealed blob, else `sha`.
    pub fn stored(&self) -> (&str, Kind) {
        match (&self.chunks, &self.id, self.kind) {
            (Some(c), _, _) => (c, Kind::Chunks),
            (None, Some(i), ItemKind::File) => (i, Kind::Blob),
            (None, _, ItemKind::File) => (&self.sha, Kind::Blob),
            (None, _, ItemKind::Dir) => (&self.sha, Kind::Tree),
        }
    }
}

/// A tree's bytes: its items sorted by name (bytewise), compact JSON.
pub fn encode_tree(items: &[Item]) -> Vec<u8> {
    let mut v: Vec<&Item> = items.iter().collect();
    v.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    serde_json::to_vec(&v).expect("a tree encodes")
}

/// A name a tree may hold: one path part.
pub fn valid_name(n: &str) -> bool { !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\0']) }

pub fn decode_tree(bytes: &[u8]) -> Result<Vec<Item>> {
    let items: Vec<Item> = serde_json::from_slice(bytes).map_err(|e| Error::Other(format!("bad tree: {e}")))?;
    let mut last: Option<&str> = None;
    for it in &items {
        let ok = valid_name(&it.name) && is_sha(&it.sha) && it.chunks.as_deref().is_none_or(is_sha) && it.id.as_deref().is_none_or(is_sha)
            && (it.kind == ItemKind::File || it.id.is_none())
            && (it.kind == ItemKind::File) == it.size.is_some() && (it.kind == ItemKind::File || it.chunks.is_none())
            && last.is_none_or(|l| l.as_bytes() < it.name.as_bytes());
        if !ok { return Err(Error::Other(format!("bad tree item {:?}", it.name))) }
        last = Some(&it.name);
    }
    Ok(items)
}

/// One point in a library's history. Field order is the encoding's: keep it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    /// [`OBJECT_VERSION`].
    pub v: u32,
    pub tree: Sha,
    /// None for a library's first commit.
    pub parent: Option<Sha>,
    /// The device that made it: its id (FORMAT 6's) and its name as the person sees it.
    pub device: String,
    pub device_name: String,
    /// Milliseconds since 1970, by the device's clock: for showing, never for ordering.
    pub time: u64,
    pub message: String,
    /// Encryption of the objects: `"none"` (room for end-to-end later, §17).
    pub enc: String,
    /// The folder's `store::FORMAT` when it was made.
    pub format: u32,
    /// `<version>/<platform>` of the app that made it.
    pub app: String,
}

impl Commit {
    pub fn encode(&self) -> Vec<u8> { serde_json::to_vec(self).expect("a commit encodes") }
    pub fn decode(bytes: &[u8]) -> Result<Commit> {
        let c: Commit = serde_json::from_slice(bytes).map_err(|e| Error::Other(format!("bad commit: {e}")))?;
        if !is_sha(&c.tree) || c.parent.as_deref().is_some_and(|p| !is_sha(p)) { return Err(Error::Other("bad commit ids".into())) }
        Ok(c)
    }
}

/// A chunked file: its size, its whole blob id and its chunks in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunks {
    pub size: u64,
    pub sha: Sha,
    pub chunks: Vec<Sha>,
}

impl Chunks {
    pub fn encode(&self) -> Vec<u8> { serde_json::to_vec(self).expect("a chunk list encodes") }
    pub fn decode(bytes: &[u8]) -> Result<Chunks> {
        let c: Chunks = serde_json::from_slice(bytes).map_err(|e| Error::Other(format!("bad chunk list: {e}")))?;
        if !is_sha(&c.sha) || !c.chunks.iter().all(|s| is_sha(s)) { return Err(Error::Other("bad chunk list ids".into())) }
        Ok(c)
    }
}

/// How objects are stored: as themselves (a plain library, ids SHA-1 of the bytes), or sealed
/// under the library's keys (an encrypted one, cloud-e2ee.md §3; ids keyed, bytes envelopes).
#[derive(Clone, Default)]
pub enum Codec {
    #[default]
    Plain,
    Sealed(std::sync::Arc<crate::remote::cloud::e2ee::vault::Vault>),
}

/// What reading an end-to-end encrypted library without its keys says (the service says it too, refusing a
/// plaintext commit there): the folder is then marked encrypted, unlocked and synced again ([`super::local`]).
pub const ENCRYPTED: &str = "this folder is end-to-end encrypted";

impl Codec {
    pub fn sealed(&self) -> bool { matches!(self, Codec::Sealed(_)) }
    /// The epoch new objects are sealed in.
    pub fn epoch(&self) -> Option<u32> { match self { Codec::Plain => None, Codec::Sealed(v) => Some(v.current) } }

    /// `plain` as stored, and its id; `refs` (the ids it names) are readable in a sealed one.
    pub fn seal<'a>(&self, kind: Kind, plain: std::borrow::Cow<'a, [u8]>, refs: &[Sha]) -> (Sha, std::borrow::Cow<'a, [u8]>) {
        match self {
            Codec::Plain => (object_sha(kind, &plain), plain),
            Codec::Sealed(v) => { let (id, env) = v.now().seal_object(kind, &plain, refs); (id, env.into()) }
        }
    }

    /// Object `id` as stored → its contents, checked against the id.
    pub fn open(&self, id: &str, kind: Kind, stored: Vec<u8>) -> Result<Vec<u8>> {
        match self {
            Codec::Plain if object_sha(kind, &stored) == id => Ok(stored),
            Codec::Plain if stored.starts_with(crate::remote::cloud::e2ee::keys::MAGIC) => Err(Error::Other(ENCRYPTED.into())),
            Codec::Plain => Err(Error::Other(format!("object {id} came back different"))),
            Codec::Sealed(v) => {
                let o = v.open(id, &stored).map_err(|e| Error::Other(format!("object {id}: {e}")))?;
                if o.kind != kind { return Err(Error::Other(format!("object {id} is a {}, not a {}", o.kind.name(), kind.name()))) }
                Ok(o.plain.to_vec())
            }
        }
    }

    /// Files past this are chunked: 32 MB plain, 1 MiB sealed (§3.3).
    pub fn chunk_threshold(&self) -> u64 { if self.sealed() { crate::remote::cloud::e2ee::keys::CHUNK as u64 } else { CHUNK_THRESHOLD } }
    pub fn chunk_size(&self) -> u64 { if self.sealed() { crate::remote::cloud::e2ee::keys::CHUNK as u64 } else { CHUNK_SIZE } }
}

/// [`file_objects`], sealed by `codec`: the item keeps the plaintext's blob id in `sha` and names
/// the sealed blob (`id`) or chunk list (`chunks`) with its epoch.
pub fn file_objects_in<'a>(codec: &Codec, name: &str, bytes: &'a [u8]) -> (Item, Vec<(Sha, Kind, std::borrow::Cow<'a, [u8]>)>) {
    if !codec.sealed() { return file_objects(name, bytes) }
    let sha = blob_sha(bytes);
    let e = codec.epoch();
    if (bytes.len() as u64) <= codec.chunk_threshold() {
        let (id, env) = codec.seal(Kind::Blob, bytes.into(), &[]);
        let item = Item { id: Some(id.clone()), e, ..Item::file(name, sha, bytes.len() as u64, None) };
        return (item, vec![(id, Kind::Blob, env)]);
    }
    let mut out = vec![];
    let mut list = Chunks { size: bytes.len() as u64, sha: sha.clone(), chunks: vec![] };
    for part in bytes.chunks(codec.chunk_size() as usize) {
        let (id, env) = codec.seal(Kind::Blob, part.into(), &[]);
        list.chunks.push(id.clone());
        out.push((id, Kind::Blob, env));
    }
    let (ls, env) = codec.seal(Kind::Chunks, list.encode().into(), &list.chunks);
    out.push((ls.clone(), Kind::Chunks, env));
    (Item { e, ..Item::file(name, sha, bytes.len() as u64, Some(ls)) }, out)
}

/// A file's tree item and the objects that hold it: one blob, or past
/// [`CHUNK_THRESHOLD`] its chunks (as blobs) and their list.
pub fn file_objects<'a>(name: &str, bytes: &'a [u8]) -> (Item, Vec<(Sha, Kind, std::borrow::Cow<'a, [u8]>)>) {
    let sha = blob_sha(bytes);
    if (bytes.len() as u64) <= CHUNK_THRESHOLD {
        return (Item::file(name, sha.clone(), bytes.len() as u64, None), vec![(sha, Kind::Blob, bytes.into())]);
    }
    let mut out = vec![];
    let mut list = Chunks { size: bytes.len() as u64, sha: sha.clone(), chunks: vec![] };
    for part in bytes.chunks(CHUNK_SIZE as usize) {
        let s = blob_sha(part);
        list.chunks.push(s.clone());
        out.push((s, Kind::Blob, part.into()));
    }
    let enc = list.encode();
    let ls = object_sha(Kind::Chunks, &enc);
    out.push((ls.clone(), Kind::Chunks, enc.into()));
    (Item::file(name, sha, bytes.len() as u64, Some(ls)), out)
}

// ------------------------------------------------------------ editing and comparing trees

/// Reads a tree by id (from a cache or the service).
pub type FetchTree<'a> = dyn Fn(&str) -> Result<Vec<Item>> + 'a;

/// A tree being edited: directories are opened only along changed paths.
#[derive(Default)]
pub struct Node { items: BTreeMap<String, Slot> }

enum Slot { File(Item), Dir(Item), Open(Node) }

impl Node {
    pub fn open(sha: Option<&str>, fetch: &FetchTree) -> Result<Node> {
        let mut n = Node::default();
        if let Some(s) = sha {
            for it in fetch(s)? {
                let slot = match it.kind { ItemKind::File => Slot::File(it.clone()), ItemKind::Dir => Slot::Dir(it.clone()) };
                n.items.insert(it.name, slot);
            }
        }
        Ok(n)
    }

    /// Puts `item` at `path` (a file's item; its name is replaced by the
    /// path's last part), or removes what is there when None. A file in the
    /// way of a directory, or the other way round, gives way.
    pub fn set(&mut self, path: &str, item: Option<Item>, fetch: &FetchTree) -> Result<()> {
        match path.split_once('/') {
            None => match item {
                Some(mut it) => { it.name = path.into(); self.items.insert(path.into(), Slot::File(it)); }
                None => { self.items.remove(path); }
            },
            Some((head, rest)) => {
                let mut sub = match self.items.remove(head) {
                    Some(Slot::Open(n)) => n,
                    Some(Slot::Dir(d)) => Node::open(Some(&d.sha), fetch)?,
                    // Removing under a file, or under nothing: nothing to do.
                    Some(Slot::File(f)) if item.is_none() => { self.items.insert(head.into(), Slot::File(f)); return Ok(()) }
                    None if item.is_none() => return Ok(()),
                    Some(Slot::File(_)) | None => Node::default(),
                };
                sub.set(rest, item, fetch)?;
                if !sub.items.is_empty() { self.items.insert(head.into(), Slot::Open(sub)); }
            }
        }
        Ok(())
    }

    /// Encodes the opened trees bottom-up, adding each to `out` (id, bytes);
    /// the root's id. Directories that emptied are dropped, as in git.
    pub fn write(&self, out: &mut Vec<(Sha, Vec<u8>)>) -> Sha { self.write_in(&Codec::Plain, out) }

    /// [`write`](Self::write), each tree sealed by `codec` (stored as it gives them).
    pub fn write_in(&self, codec: &Codec, out: &mut Vec<(Sha, Vec<u8>)>) -> Sha {
        let items: Vec<Item> = self.items.iter().map(|(name, slot)| match slot {
            Slot::File(it) => it.clone(),
            Slot::Dir(d) => Item { name: name.clone(), ..d.clone() },
            Slot::Open(n) => Item { e: codec.epoch(), ..Item::dir(name, n.write_in(codec, out)) },
        }).collect();
        let bytes = encode_tree(&items);
        let refs = items.iter().map(|i| i.stored().0.to_string()).collect::<Vec<_>>();
        let (sha, stored) = codec.seal(Kind::Tree, bytes.into(), &refs);
        out.push((sha.clone(), stored.into_owned()));
        sha
    }
}

/// Every file under tree `sha`, with its path from `prefix`.
pub fn walk(sha: &str, prefix: &str, fetch: &FetchTree, out: &mut Vec<(String, Item)>) -> Result<()> {
    for it in fetch(sha)? {
        let path = join(prefix, &it.name);
        match it.kind {
            ItemKind::File => out.push((path, it)),
            ItemKind::Dir => walk(&it.sha, &path, fetch, out)?,
        }
    }
    Ok(())
}

/// The files that differ between trees `a` and `b` (None: empty), as (path,
/// before, after), reading only directories whose ids differ.
pub fn diff(a: Option<&str>, b: Option<&str>, prefix: &str, fetch: &FetchTree, out: &mut Vec<(String, Option<Item>, Option<Item>)>) -> Result<()> {
    if a == b { return Ok(()) }
    let load = |s: Option<&str>| -> Result<BTreeMap<String, Item>> {
        Ok(match s { Some(s) => fetch(s)?.into_iter().map(|i| (i.name.clone(), i)).collect(), None => BTreeMap::new() })
    };
    let (la, lb) = (load(a)?, load(b)?);
    let names: std::collections::BTreeSet<&String> = la.keys().chain(lb.keys()).collect();
    for name in names {
        let (x, y) = (la.get(name), lb.get(name));
        if x.map(|i| (&i.sha, i.kind)) == y.map(|i| (&i.sha, i.kind)) { continue }
        let path = join(prefix, name);
        let dir = |i: Option<&Item>| i.filter(|i| i.kind == ItemKind::Dir).map(|i| i.sha.clone());
        let file = |i: Option<&Item>| i.filter(|i| i.kind == ItemKind::File).cloned();
        diff(dir(x).as_deref(), dir(y).as_deref(), &path, fetch, out)?;
        let (fx, fy) = (file(x), file(y));
        if fx.is_some() || fy.is_some() { out.push((path, fx, fy)) }
    }
    Ok(())
}

fn join(prefix: &str, name: &str) -> String { if prefix.is_empty() { name.into() } else { format!("{prefix}/{name}") } }

/// The objects commit `new` needs that its parent's tree didn't have, as
/// (id, kind): what the service checks are stored before it moves a head.
/// Only directories whose ids differ are read, so the work is bounded by
/// the change, not the library. Chunk lists are listed, not opened.
pub fn introduced(new_tree: &str, old_tree: Option<&str>, fetch: &FetchTree, out: &mut Vec<(Sha, Kind)>) -> Result<()> {
    if Some(new_tree) == old_tree { return Ok(()) }
    out.push((new_tree.into(), Kind::Tree));
    let old: BTreeMap<String, Item> = match old_tree { Some(s) => fetch(s)?.into_iter().map(|i| (i.name.clone(), i)).collect(), None => BTreeMap::new() };
    for it in fetch(new_tree)? {
        let before = old.get(&it.name);
        if before == Some(&it) { continue }
        match it.kind {
            ItemKind::Dir => introduced(&it.sha, before.filter(|b| b.kind == ItemKind::Dir).map(|b| b.sha.as_str()), fetch, out)?,
            ItemKind::File => { let (s, k) = it.stored(); out.push((s.into(), k)) }
        }
    }
    Ok(())
}
