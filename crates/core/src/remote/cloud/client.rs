//! [`QuietCloud`]: one library in Quiet's cloud as a [`SyncRemote`], so
//! [`engine::sync`](super::super::engine::sync) runs on it unchanged. All the
//! work of trees and commits happens here; the service only stores objects
//! and guards the head.
//!
//! An edit goes up in one request (`/commit`: the new objects and the head
//! move together) and another device's edit comes down in one (`/changes`:
//! the changed paths and their small contents). Services from before those
//! two answer `no route`; then the separate requests are used, as before.

use super::api::{self, ChangedFile, Changes, ChangesFrom, ErrorBody, Head, Missing, MoveHead, Push, Shas};
use super::object::{self, Chunks, Codec, Commit, Item, Kind, Node};
use super::super::{Change, Entry, Error, Http, Request, Response, Result, Sent, Sha, Status, SyncRemote, blob_sha};
use crate::vfs::PathExt;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Who is syncing: the account's session and this device.
#[derive(Clone, Debug)]
pub struct Session {
    /// `https://api.quiet.md` (no trailing slash).
    pub base: String,
    /// Empty in the browser, where the session is a cookie the page can't read.
    pub token: String,
    /// FORMAT 6's device id and the name the person knows it by.
    pub device_id: String,
    pub device_name: String,
    /// `<version>/<platform>` (`Quiet-App`).
    pub app: String,
}

pub struct QuietCloud {
    http: Arc<dyn Http + Send + Sync>,
    session: Session,
    library: String,
    /// Trees, commits and chunk lists by id (never blobs: those are on disk).
    cache: Mutex<HashMap<Sha, Arc<Vec<u8>>>>,
    /// The same on disk, `<app data>/cloud/<user>/objects/`, when given.
    disk: Option<PathBuf>,
    /// Chunked files seen in trees: whole blob id → chunk list id.
    chunked: Mutex<HashMap<Sha, Sha>>,
    /// A head just read by the caller, for the next [`SyncRemote::head`] instead of asking again.
    primed: Mutex<Option<Option<Sha>>>,
    /// The last `/changes` answer: (from, to, the files).
    pulled: Mutex<Option<(Option<Sha>, Option<Sha>, Vec<ChangedFile>)>>,
    /// Contents that came with it, by blob id.
    inline: Mutex<HashMap<Sha, Vec<u8>>>,
    /// The commit the last push made ([`SyncRemote::tried`]).
    tried: Mutex<Option<Sha>>,
    /// Set: requests are given up the moment it is (the person paused).
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Contents fetched ahead (the browser's first download), taken first.
    ahead: Option<Ahead>,
    /// A first download's next batch, being fetched meanwhile ([`SyncRemote::prefetch`]): its shas and the answer to come.
    next: Mutex<Option<(Vec<Sha>, std::sync::mpsc::Receiver<Result<HashMap<Sha, Vec<u8>>>>)>>,
    /// Plain, or sealed under the library's keys (an encrypted library, cloud-e2ee.md).
    codec: Codec,
    /// An encrypted library's files seen in trees: plaintext blob id → sealed blob id (shared with a prefetching copy).
    located: Arc<Mutex<HashMap<Sha, Sha>>>,
    /// Heights of the encrypted commits read (§5.2).
    heights: Mutex<HashMap<Sha, u64>>,
    /// The highest commit this device saw of the library, (height, id): a head below it, or as
    /// high but another, is the service rolling the library back (§5.2).
    floor: Mutex<Option<(u64, Sha)>>,
}

/// What the live feed brought with recent head moves ([`api::Fed`]): (service,
/// library, from, when, the answer), for the pull each sets off. A few, newest
/// last; one is taken once, within [`FED_FOR`].
type Fed = (String, String, Option<Sha>, u64, Changes, Vec<(Sha, Kind, Vec<u8>)>);
static FED: Mutex<Vec<Fed>> = Mutex::new(Vec::new());
const FED_FOR: u64 = 30_000;

/// Keeps what the live feed of `library` on `base` sent with a head (a binary message); the head it moved to.
#[cfg(not(target_family = "wasm"))] // the browser's feed is the page's
pub fn fed(base: &str, library: &str, body: &[u8]) -> Result<Head> {
    let (f, objs): (api::Fed, _) = api::decode_framed(body)?;
    let head = f.changes.head.clone();
    let mut all = FED.lock().unwrap();
    let t = now();
    all.retain(|e| t.saturating_sub(e.3) < FED_FOR && !(e.0 == base && e.1 == library && e.2 == f.from));
    if all.len() >= 8 { all.remove(0); }
    all.push((base.into(), library.into(), f.from, t, f.changes, objs));
    Ok(head)
}

fn take_fed(base: &str, library: &str, from: Option<&str>) -> Option<(Changes, Vec<(Sha, Kind, Vec<u8>)>)> {
    let mut all = FED.lock().unwrap();
    let t = now();
    let i = all.iter().rposition(|e| e.0 == base && e.1 == library && e.2.as_deref() == from && t.saturating_sub(e.3) < FED_FOR)?;
    let e = all.remove(i);
    Some((e.4, e.5))
}

/// Services (by address) that answered `no route` to `/commit` or `/changes`: not asked again in this process.
static LEGACY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Downloads at once in a batch of files ([`QuietCloud::blobs`]): each request is a Worker of its
/// own on the service, whose R2 reads go six at a time (32 files ~1 s), so side by side is what
/// makes a first download fast. A computer eight (the engine's batch, 32 MB at most, split eight
/// ways), a phone four.
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub const PARALLEL: usize = 8;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub const PARALLEL: usize = 4;
/// A first upload's requests carry about this much (a larger object goes alone): on a slow link
/// each is there in a few minutes, and one cut short costs that much, not 32 MB; what went up
/// stays (the next try asks what's missing).
const UPLOAD_PART_BYTES: u64 = 4 * 1024 * 1024;

/// A first upload's requests side by side ([`QuietCloud::upload_all`]): each is a Worker of its
/// own on the service, whose R2 writes go six at a time, so 40 small objects take ~1.7 s whatever
/// their bytes; eight at once go about seven times as fast (staging, 2026-12-08). Fewer on a phone
/// (its radio and memory), one in the browser (a worker's requests are synchronous there).
#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
pub const UPLOAD_PARALLEL: usize = 8;
#[cfg(any(target_os = "ios", target_os = "android"))]
pub const UPLOAD_PARALLEL: usize = 3;
#[cfg(target_family = "wasm")]
pub const UPLOAD_PARALLEL: usize = 1;

/// Contents fetched ahead by blob id, taken (and let go of) by the next [`QuietCloud::blobs`] that
/// wants them. The browser's sync worker can't make requests side by side from the engine (its
/// requests are synchronous), so it fetches a first download's next batches with several async
/// requests between the engine's steps ([`Ahead::keep`]) and the engine finds them here. One per
/// [`Home`](super::local::Home), shared by its clones; blobs are named by their contents, so one is
/// right for any of its libraries.
#[derive(Clone, Default)]
pub struct Ahead(Arc<Mutex<HashMap<Sha, Vec<u8>>>>);

impl std::fmt::Debug for Ahead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Ahead({} blobs)", self.0.lock().unwrap().len()) }
}

impl Ahead {
    /// Keeps the blobs of a `/v1/objects/batch` answer; how many came.
    pub fn keep(&self, body: &[u8]) -> Result<usize> {
        let objs = api::decode_batch(body)?;
        let mut map = self.0.lock().unwrap();
        let mut n = 0;
        for (sha, kind, bytes) in objs {
            if kind != Kind::Blob || blob_sha(&bytes) != sha { return Err(Error::Other(format!("object {sha} came back different"))) }
            map.insert(sha, bytes);
            n += 1;
        }
        Ok(n)
    }
    /// Whether `sha` is waiting here.
    pub fn has(&self, sha: &str) -> bool { self.0.lock().unwrap().contains_key(sha) }
    /// The bytes waiting here in all.
    pub fn bytes(&self) -> u64 { self.0.lock().unwrap().values().map(|b| b.len() as u64).sum() }
    /// Lets go of what wasn't taken.
    pub fn clear(&self) { self.0.lock().unwrap().clear() }
    fn take(&self, sha: &str) -> Option<Vec<u8>> { self.0.lock().unwrap().remove(sha) }
}

/// What a one-request push came to when it didn't move the head.
enum Pushed { Moved, Unsupported, Missing }

/// How a request of [`QuietCloud::upload_all`] is getting on: part `i`, `w` bytes of its body out; part `i` stored.
enum Up { Sent(usize, u64), Done(usize) }

impl QuietCloud {
    pub fn new(http: Arc<dyn Http + Send + Sync>, session: Session, library: &str) -> Self {
        QuietCloud { http, session, library: library.into(), cache: Mutex::default(), disk: None, chunked: Mutex::default(), primed: Mutex::default(), pulled: Mutex::default(), inline: Mutex::default(), tried: Mutex::default(), stop: None, ahead: None, next: Mutex::default(), codec: Codec::Plain, located: Arc::default(), heights: Mutex::default(), floor: Mutex::default() }
    }

    /// An encrypted library: objects sealed and opened with `vault`'s keys (cloud-e2ee.md §3).
    pub fn with_vault(mut self, vault: Arc<super::e2ee::vault::Vault>) -> Self { self.codec = Codec::Sealed(vault); self }
    pub fn sealed(&self) -> bool { self.codec.sealed() }
    /// The highest commit seen before (kept in the sync state): heads below it are refused.
    pub fn with_floor(self, floor: Option<(u64, Sha)>) -> Self { *self.floor.lock().unwrap() = floor; self }
    /// The highest commit seen now, to keep for next time.
    pub fn floor(&self) -> Option<(u64, Sha)> { self.floor.lock().unwrap().clone() }

    /// A new head of an encrypted library: not lower than the highest commit seen (a service
    /// serving an old head is refused, §5.2), and not written by a device after it was removed
    /// (set aside, [`Self::past_removed`]): the head to take, which is `head` or the one set over it.
    fn check_head(&self, head: Option<&str>) -> Result<Option<Sha>> {
        let Codec::Sealed(v) = &self.codec else { return Ok(head.map(Into::into)) };
        let mut floor = self.floor.lock().unwrap();
        let Some(h) = head else {
            return if floor.is_some() { Err(Error::Other("the cloud says this folder is empty, though it wasn't: refused".into())) } else { Ok(None) }
        };
        let c = self.sealed_commit(h)?;
        match &*floor {
            Some((n, id)) if c.n < *n || (c.n == *n && id != h) => return Err(Error::Other("the cloud gave an older version of this folder than this device has seen: refused".into())),
            // Higher, and from the one seen: each parent one lower, down to it (an orphan or a
            // branch of the service's making, however high, isn't taken; cloud-sec-review finding 11).
            Some((n, id)) if c.n > *n && c.n - *n <= ANCESTRY_WALK => {
                let mut at = c.clone();
                while at.n > *n + 1 {
                    let p = at.parent.clone().ok_or_else(|| Error::Other("the newest version in the cloud doesn't come from the one this device has seen: refused".into()))?;
                    let pc = self.sealed_commit(&p)?;
                    if pc.n + 1 != at.n { return Err(Error::Other("a version in the cloud out of order: refused".into())) }
                    at = pc;
                }
                if at.parent.as_deref() != Some(id.as_str()) { return Err(Error::Other("the newest version in the cloud doesn't come from the one this device has seen: refused".into())) }
            }
            _ => {}
        }
        let seen = floor.as_ref().map(|(_, id)| id.clone());
        let (n, head) = if v.removed(&c.signer) { self.past_removed(v, h, &c, seen.as_deref())?.unwrap_or((c.n, h.into())) } else { (c.n, h.into()) };
        *floor = Some((n, head.clone()));
        Ok(Some(head))
    }

    /// A head from a device since removed (§6.6 6). Commits don't say where on the device list they
    /// were made, but a removed device is given no key after its removal: one of its commits whose
    /// tree is in an older epoch than a commit under it was made after a key change it wasn't let in
    /// on, so after it was removed. Such commits are set aside: a commit of this device's over them
    /// (the head still only moves forward) with the tree of the last one under them it trusts (from a
    /// device on the list, or one this device had taken already); the removed device's last changes
    /// are dropped. Its commits in no older epoch could be from before its removal and stay (None).
    fn past_removed(&self, v: &super::e2ee::vault::Vault, h: &str, c: &super::e2ee::vault::SealedCommit, seen: Option<&str>) -> Result<Option<(u64, Sha)>> {
        // The removed device's commits on top, newest first, down to one trusted (None: to the first).
        let mut top = vec![c.e];
        let mut base = None;
        let mut at = c.parent.clone();
        while let Some(p) = at {
            let pc = self.sealed_commit(&p)?;
            if Some(p.as_str()) == seen || !v.removed(&pc.signer) { base = Some(pc); break }
            if top.len() as u64 > ANCESTRY_WALK { return Err(Error::Other("the newest versions in the cloud: too many from a removed device".into())) }
            top.push(pc.e);
            at = pc.parent;
        }
        let mut high = base.as_ref().map_or(0, |b| b.e);
        let late = top.iter().rev().any(|&e| { let l = e < high; high = high.max(e); l });
        if !late { return Ok(None) }
        let Some(base) = base else { return Err(Error::Other("the newest version in the cloud: a new commit from a removed device".into())) };
        let n = c.n + 1;
        let mut s = super::e2ee::vault::SealedCommit {
            v: super::e2ee::vault::COMMIT_VERSION, tree: base.tree.clone(), e: base.e, parent: Some(h.into()), n,
            device: self.session.device_id.clone(), device_name: self.session.device_name.clone(), time: now(),
            message: "set aside a removed device's changes".into(), format: api::FORMAT, app: self.session.app.clone(),
            migrated_from: None, signer: String::new(), sig: String::new(),
        };
        v.sign(&mut s);
        let (id, env) = self.codec.seal(Kind::Commit, serde_json::to_vec(&s).expect("a commit encodes").into(), std::slice::from_ref(&base.tree));
        self.heights.lock().unwrap().insert(id.clone(), n);
        match self.push(Some(h), &id, &[(id.as_str(), Kind::Commit, &env)], None)? {
            Pushed::Moved => Ok(Some((n, id))),
            _ => Err(Error::Other("the newest version in the cloud is from a removed device: try again".into())),
        }
    }

    /// An encrypted copy of plaintext commit `plain` (its time, device and message as they were,
    /// `migrated_from` naming it) on encrypted commit `parent`, with `changes` over it: its objects
    /// uploaded (only those missing: a migration cut short goes on where it was), the head left
    /// alone (cloud-e2ee.md §8). The same contents under the same key give the same ids.
    pub fn seal_copy(&self, parent: Option<&str>, plain: &Commit, plain_id: &str, changes: &[(String, Option<Vec<u8>>)]) -> Result<Sha> {
        let mut objs = vec![];
        let id = self.seal_copy_pending(parent, plain, plain_id, changes, &mut objs)?;
        self.upload_pending(&objs)?;
        Ok(id)
    }

    /// [`seal_copy`](Self::seal_copy) without the upload: its objects added to `out` for
    /// [`upload_pending`](Self::upload_pending) (several commits' in one go), its trees and commit
    /// kept here so the next copy builds on it before anything went up.
    pub fn seal_copy_pending(&self, parent: Option<&str>, plain: &Commit, plain_id: &str, changes: &[(String, Option<Vec<u8>>)], out: &mut Vec<(Sha, Kind, Vec<u8>)>) -> Result<Sha> {
        let Codec::Sealed(v) = &self.codec else { return Err(Error::Other("not an encrypted library".into())) };
        let base_tree = match parent { Some(p) => Some(self.commit_obj(p)?.tree), None => None };
        let fetch = |s: &str| self.tree_items(s);
        let mut root = Node::open(base_tree.as_deref(), &fetch)?;
        let mut objs: Vec<(Sha, Kind, std::borrow::Cow<[u8]>)> = vec![];
        for (path, bytes) in changes {
            match bytes {
                Some(b) => { let (item, o) = object::file_objects_in(&self.codec, "", b); objs.extend(o); root.set(path, Some(item), &fetch)? }
                None => root.set(path, None, &fetch)?,
            }
        }
        let mut trees = vec![];
        let tree = root.write_in(&self.codec, &mut trees);
        objs.extend(trees.into_iter().map(|(s, b)| (s, Kind::Tree, b.into())));
        let n = match parent { Some(p) => self.sealed_commit(p)?.n + 1, None => 1 };
        let mut c = super::e2ee::vault::SealedCommit {
            v: super::e2ee::vault::COMMIT_VERSION, tree: tree.clone(), e: v.current, parent: parent.map(Into::into), n,
            device: plain.device.clone(), device_name: plain.device_name.clone(), time: plain.time, message: plain.message.clone(),
            format: plain.format, app: plain.app.clone(), migrated_from: Some(plain_id.into()), signer: String::new(), sig: String::new(),
        };
        v.sign(&mut c);
        let (id, env) = self.codec.seal(Kind::Commit, serde_json::to_vec(&c).expect("a commit encodes").into(), &[tree]);
        self.heights.lock().unwrap().insert(id.clone(), n);
        objs.push((id.clone(), Kind::Commit, env.into_owned().into()));
        for (s, k, b) in objs {
            if matches!(k, Kind::Tree | Kind::Commit) && !self.cache.lock().unwrap().contains_key(&s) && let Ok(p) = self.codec.open(&s, k, b.to_vec()) { self.cache.lock().unwrap().insert(s.clone(), Arc::new(p)); }
            out.push((s, k, b.into_owned()));
        }
        Ok(id)
    }

    /// `objs` the service lacks, uploaded ([`UPLOAD_PARALLEL`] requests at a time).
    pub fn upload_pending(&self, objs: &[(Sha, Kind, Vec<u8>)]) -> Result<()> {
        let mut seen = HashSet::new();
        let objs: Vec<&(Sha, Kind, Vec<u8>)> = objs.iter().filter(|(s, _, _)| seen.insert(s.clone())).collect();
        let ids: Vec<Sha> = objs.iter().map(|(s, _, _)| s.clone()).collect();
        let missing: HashSet<Sha> = self.missing(&ids)?.into_iter().collect();
        let need: Vec<(&str, Kind, &[u8])> = objs.iter().filter(|(s, _, _)| missing.contains(s)).map(|(s, k, b)| (s.as_str(), *k, b.as_slice())).collect();
        self.upload_all(&Self::parts(&need), false, &mut |_| {})
    }

    /// `commits` and every tree they reach that isn't here yet, fetched a folder level at a time for
    /// all of them together (a few requests for hundreds of commits, not a few for each).
    pub fn prefetch_commits(&self, commits: &[Sha]) {
        self.prefetch(commits, Kind::Commit);
        let mut level: Vec<Sha> = commits.iter().filter_map(|c| self.commit_obj(c).ok()).map(|c| c.tree).collect();
        while !level.is_empty() {
            level.sort();
            level.dedup();
            // Only what wasn't here before is new: what was, its folders came with it.
            let new: Vec<Sha> = level.into_iter().filter(|t| !self.cache.lock().unwrap().contains_key(t)).collect();
            self.prefetch(&new, Kind::Tree);
            level = new.iter().filter_map(|t| self.tree_items(t).ok()).flatten().filter(|i| i.kind == object::ItemKind::Dir).map(|i| i.sha).collect();
        }
    }

    /// Files `shas` fetched together, several requests side by side, for [`blob`](SyncRemote::blob) to take;
    /// [`forget_blobs`](Self::forget_blobs) lets them go.
    pub fn prefetch_blobs(&self, shas: &[Sha]) -> Result<()> {
        let small: Vec<Sha> = { let ch = self.chunked.lock().unwrap(); shas.iter().filter(|s| !ch.contains_key(*s)).cloned().collect() };
        let got = self.small_blobs(&small)?;
        self.inline.lock().unwrap().extend(got);
        Ok(())
    }
    pub fn forget_blobs(&self) { self.inline.lock().unwrap().clear() }

    /// The encrypted commit at or below `head` that was made from plaintext commit `plain` (a device
    /// that synced before the library was encrypted takes it as where it was, §8).
    pub fn find_migrated(&self, head: &str, plain: &str) -> Result<Option<Sha>> {
        let mut at = Some(head.to_string());
        for _ in 0..100_000 {
            let Some(c) = at else { break };
            let sc = self.sealed_commit(&c)?;
            if sc.migrated_from.as_deref() == Some(plain) { return Ok(Some(c)) }
            if sc.migrated_from.is_none() && sc.n == 0 { break }
            at = sc.parent;
        }
        Ok(None)
    }

    /// The id an object is stored under: a plaintext blob id → its sealed blob's, in an encrypted library.
    pub(crate) fn stored_id(&self, sha: &str) -> Sha {
        if !self.sealed() { return sha.into() }
        self.located.lock().unwrap().get(sha).cloned().unwrap_or_else(|| sha.into())
    }

    /// An encrypted commit, opened and its signature checked (as history: any device that was on the list).
    fn sealed_commit(&self, sha: &str) -> Result<super::e2ee::vault::SealedCommit> {
        let Codec::Sealed(v) = &self.codec else { return Err(Error::Other("not an encrypted library".into())) };
        let c: super::e2ee::vault::SealedCommit = serde_json::from_slice(&self.meta(sha, Kind::Commit)?).map_err(|e| Error::Other(format!("bad commit {sha}: {e}")))?;
        v.verify(&c, false).map_err(|e| Error::Other(format!("commit {sha}: {e}")))?;
        self.heights.lock().unwrap().insert(sha.into(), c.n);
        Ok(c)
    }

    /// Keeps trees and commits in `dir` too, so a restart doesn't fetch them again.
    pub fn with_cache(mut self, dir: PathBuf) -> Self { self.disk = Some(dir); self }
    /// Gives requests up as soon as `stop` is set, and fails the rest of the sync ([`Http::send_until`]).
    pub fn with_stop(mut self, stop: Option<Arc<std::sync::atomic::AtomicBool>>) -> Self { self.stop = stop; self }
    /// Takes blobs from `ahead` before asking the service ([`Ahead`]).
    pub fn with_ahead(mut self, ahead: Ahead) -> Self { self.ahead = Some(ahead); self }
    fn stopped(&self) -> bool { self.stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::SeqCst)) }

    pub fn library(&self) -> &str { &self.library }

    // ------------------------------------------------------------ requests

    fn send(&self, method: &str, path: &str, body: Option<Vec<u8>>, kind: Option<Kind>) -> Result<Response> {
        let r = self.raw(method, path, body, kind)?;
        if (200..300).contains(&r.status) { Ok(r) } else { Err(self.failed(&r)) }
    }

    /// A failed response as an error; a `head_moved` that says where the head is primes it for the retry.
    fn failed(&self, r: &Response) -> Error {
        if r.status == 409 && let Ok(b) = serde_json::from_slice::<ErrorBody>(&r.body) && b.error.code == "head_moved" && let Some(h) = b.error.head {
            self.prime_head(h.commit);
        }
        api::error_from(r.status, &r.body, now() / 1000)
    }

    /// The service doesn't know the route (older than `/commit` and `/changes`).
    fn no_route(&self, r: &Response) -> bool {
        let gone = r.status == 404 && serde_json::from_slice::<ErrorBody>(&r.body).is_ok_and(|b| b.error.code == "not_found" && b.error.message.starts_with("no route"));
        if gone { LEGACY.lock().unwrap().get_or_insert_default().insert(self.session.base.clone()); }
        gone
    }

    fn legacy(&self) -> bool { LEGACY.lock().unwrap().as_ref().is_some_and(|l| l.contains(&self.session.base)) }

    fn raw(&self, method: &str, path: &str, body: Option<Vec<u8>>, kind: Option<Kind>) -> Result<Response> { self.raw_counted(method, path, body, kind, None) }

    /// [`raw`](Self::raw), told as the body goes out how many of its bytes have.
    fn raw_counted(&self, method: &str, path: &str, body: Option<Vec<u8>>, kind: Option<Kind>, sent: Option<&dyn Fn(u64)>) -> Result<Response> {
        let s = &self.session;
        let mut headers = vec![(api::H_PROTOCOL.into(), api::PROTOCOL.to_string()), (api::H_APP.into(), s.app.clone())];
        // No token: the browser's session cookie goes with the request instead (the web client).
        if !s.token.is_empty() { headers.push(("Authorization".into(), format!("Bearer {}", s.token))) }
        match kind {
            Some(k) => {
                headers.push((api::H_OBJECT.into(), k.name().into()));
                if body.is_some() { headers.push(("Content-Type".into(), "application/octet-stream".into())) }
            }
            None if body.is_some() => headers.push(("Content-Type".into(), "application/json".into())),
            None => {}
        }
        let req = Request { method: method.into(), url: format!("{}{path}", s.base), headers, body };
        match (&self.stop, sent) {
            (Some(stop), sent) => self.http.send_until(req, sent.unwrap_or(&|_| {}), stop),
            (None, Some(f)) => self.http.send_counted(req, f),
            (None, None) => self.http.send(req),
        }
    }

    fn json<T: serde::de::DeserializeOwned>(&self, method: &str, path: &str, body: Option<&impl serde::Serialize>) -> Result<T> {
        let body = body.map(|b| serde_json::to_vec(b).expect("a request encodes"));
        let r = self.send(method, path, body, None)?;
        serde_json::from_slice(&r.body).map_err(|e| Error::Other(format!("{path}: {e}")))
    }

    fn lib(&self, rest: &str) -> String { format!("/v1/libraries/{}{rest}", self.library) }

    /// The library's head and its sequence number.
    /// The next `head()` answers `head` without a request (it was just read).
    /// Stale is harmless: moving the head checks it, and the sync tries again.
    pub fn prime_head(&self, head: Option<Sha>) { *self.primed.lock().unwrap() = Some(head) }
    pub fn head_seq(&self) -> Result<Head> { self.json("GET", &self.lib("/head"), None::<&()>) }

    /// The head, asked together with what changed since `from` (the commit
    /// last synced), so a sync that finds the head moved has the changes and
    /// their small contents already: one request instead of several.
    pub fn head_since(&self, from: Option<&str>) -> Result<Option<Sha>> {
        if let Some(f) = from && let Some(c) = self.changes_from(Some(f), None)? { return self.check_head(c.head.commit.as_deref()) }
        let h = self.head_seq()?.commit;
        self.check_head(h.as_deref())
    }

    /// `/changes` from `from` to `to` (None: the head); None when the service predates it.
    fn changes_from(&self, from: Option<&str>, to: Option<&str>) -> Result<Option<Changes>> {
        // Up to the head and the live feed brought it: no request.
        let fed = if to.is_none() { take_fed(&self.session.base, &self.library, from) } else { None };
        let (c, objs): (Changes, _) = match fed {
            Some(f) => f,
            None => {
                if self.legacy() { return Ok(None) }
                let q = ChangesFrom { from: from.map(Into::into), to: to.map(Into::into), budget: None };
                let r = self.raw("POST", &self.lib("/changes"), Some(serde_json::to_vec(&q).expect("a request encodes")), None)?;
                if self.no_route(&r) { return Ok(None) }
                if !(200..300).contains(&r.status) { return Err(self.failed(&r)) }
                api::decode_framed(&r.body)?
            }
        };
        // The new commit and its new trees (kept, for building on it), then contents.
        for (sha, kind, stored) in objs {
            let bytes = self.codec.open(&sha, kind, stored.clone())?;
            match kind {
                // By the plaintext's blob id: what the engine asks for.
                Kind::Blob => { let id = if self.sealed() { blob_sha(&bytes) } else { sha }; self.inline.lock().unwrap().insert(id, bytes); }
                _ => { self.keep_on_disk(&sha, &stored); self.cache.lock().unwrap().insert(sha, Arc::new(bytes)); }
            }
        }
        if let Some(list) = &c.changes {
            let mut ch = self.chunked.lock().unwrap();
            for f in list { if let (Some(s), Some(l)) = (&f.sha, &f.chunks) { ch.insert(s.clone(), l.clone()); } }
            *self.pulled.lock().unwrap() = Some((from.map(Into::into), c.to.clone(), list.clone()));
        }
        Ok(Some(c))
    }

    /// An object by id, checked against it.
    fn get(&self, sha: &str, kind: Kind) -> Result<Vec<u8>> {
        // The kind tells the service where to look (blobs are in R2, the rest in the account).
        let r = self.send("GET", &format!("/v1/objects/{sha}"), None, Some(kind))?;
        self.codec.open(sha, kind, r.body)
    }

    /// Object `sha` as stored (an envelope, in an encrypted library), for the disk cache.
    fn get_stored(&self, sha: &str, kind: Kind) -> Result<(Vec<u8>, Vec<u8>)> {
        let r = self.send("GET", &format!("/v1/objects/{sha}"), None, Some(kind))?;
        let plain = self.codec.open(sha, kind, r.body.clone())?;
        Ok((r.body, plain))
    }

    /// A tree, commit or chunk list: from memory, disk, or the service.
    fn meta(&self, sha: &str, kind: Kind) -> Result<Arc<Vec<u8>>> {
        if let Some(b) = self.cache.lock().unwrap().get(sha) { return Ok(b.clone()) }
        let file = self.disk.as_ref().map(|d| d.join(&sha[..2]).join(sha));
        let bytes = match file.as_ref().and_then(|f| crate::vfs::read(f).ok()).and_then(|b| self.codec.open(sha, kind, b).ok()) {
            Some(b) => b,
            None => { let (stored, b) = self.get_stored(sha, kind)?; self.keep_on_disk(sha, &stored); b }
        };
        let b = Arc::new(bytes);
        self.cache.lock().unwrap().insert(sha.into(), b.clone());
        Ok(b)
    }

    fn keep_on_disk(&self, sha: &str, bytes: &[u8]) {
        let Some(d) = &self.disk else { return };
        let f = d.join(&sha[..2]).join(sha);
        if !f.fs_is_file() && let Some(p) = f.parent() && crate::vfs::create_dir_all(p).is_ok() { let _ = crate::store::write_atomic(&f, bytes); }
    }

    pub fn commit_obj(&self, sha: &str) -> Result<Commit> {
        if !self.sealed() { return Commit::decode(&self.meta(sha, Kind::Commit)?) }
        let c = self.sealed_commit(sha)?;
        Ok(Commit { v: c.v, tree: c.tree, parent: c.parent, device: c.device, device_name: c.device_name, time: c.time, message: c.message, enc: super::e2ee::keys::ENC.into(), format: c.format, app: c.app })
    }

    /// Who made `commit`: the device's id and name.
    pub fn author(&self, commit: &str) -> Result<(String, String)> { let c = self.commit_obj(commit)?; Ok((c.device, c.device_name)) }

    /// A commit's root tree.
    pub fn root(&self, commit: &str) -> Result<Sha> { Ok(self.commit_obj(commit)?.tree) }

    /// One directory's entries.
    pub fn tree_items(&self, sha: &str) -> Result<Vec<Item>> {
        let items = object::decode_tree(&self.meta(sha, Kind::Tree)?)?;
        let mut ch = self.chunked.lock().unwrap();
        for it in &items { if let Some(c) = &it.chunks { ch.insert(it.sha.clone(), c.clone()); } }
        if self.sealed() {
            let mut at = self.located.lock().unwrap();
            for it in &items { if let Some(i) = &it.id { at.insert(it.sha.clone(), i.clone()); } }
        }
        Ok(items)
    }

    /// Objects of `kind` not cached here yet, a batch request for each 1000 (one request
    /// per folder level of a first walk instead of one per folder: 30 folders took 4–5 s).
    /// Best effort: what doesn't come is fetched one by one when asked for.
    fn prefetch(&self, shas: &[Sha], kind: Kind) {
        let want: Vec<Sha> = shas.iter().filter(|s| !self.cache.lock().unwrap().contains_key(*s)
            && !self.disk.as_ref().is_some_and(|d| d.join(&s[..2]).join(s).fs_is_file())).cloned().collect();
        for part in want.chunks(api::MAX_SHAS_PER_REQUEST) {
            if part.len() < 2 { continue }
            let Ok(r) = self.send("POST", "/v1/objects/batch", Some(serde_json::to_vec(&Shas { shas: part.to_vec() }).unwrap()), None) else { return };
            let Ok(objs) = api::decode_batch(&r.body) else { return };
            for (sha, k, stored) in objs {
                if k != kind { continue }
                let Ok(bytes) = self.codec.open(&sha, kind, stored.clone()) else { continue };
                self.keep_on_disk(&sha, &stored);
                self.cache.lock().unwrap().insert(sha, Arc::new(bytes));
            }
        }
    }

    /// A commit's whole tree as (path, item).
    pub fn files(&self, commit: &str) -> Result<Vec<(String, Item)>> {
        let c = self.commit_obj(commit)?;
        // The folders a level at a time, each level in one request; the walk then reads them here.
        let mut level = vec![c.tree.clone()];
        while !level.is_empty() {
            self.prefetch(&level, Kind::Tree);
            level = level.iter().filter_map(|t| self.tree_items(t).ok()).flatten().filter(|i| i.kind == object::ItemKind::Dir).map(|i| i.sha).collect();
        }
        let mut out = vec![];
        object::walk(&c.tree, "", &|s| self.tree_items(s), &mut out)?;
        Ok(out)
    }

    /// Which of `shas` the service lacks.
    fn missing(&self, shas: &[Sha]) -> Result<Vec<Sha>> {
        let mut out = vec![];
        for part in shas.chunks(api::MAX_SHAS_PER_REQUEST) {
            let m: Missing = self.json("POST", "/v1/objects/missing", Some(&Shas { shas: part.to_vec() }))?;
            out.extend(m.missing);
        }
        Ok(out)
    }

    fn upload(&self, objs: &[(&str, Kind, &[u8])], sent: Option<&dyn Fn(u64)>) -> Result<()> {
        let r = self.raw_counted("POST", "/v1/objects/upload", Some(api::encode_batch(objs)), Some(Kind::Blob), sent)?;
        if (200..300).contains(&r.status) { Ok(()) } else { Err(self.failed(&r)) }
    }

    /// `objs` stored and the head moved to `commit`, in one request. When the answer doesn't
    /// say so (lost: the connection cut, a server error; or a resent request refused because the
    /// head moved, to this very commit) the head is asked: it may have landed all the same.
    fn push(&self, expect: Option<&str>, commit: &str, objs: &[(&str, Kind, &[u8])], sent: Option<&dyn Fn(u64)>) -> Result<Pushed> {
        if self.legacy() { return Ok(Pushed::Unsupported) }
        let body = api::encode_framed(&Push { expect: expect.map(Into::into), commit: commit.into() }, objs);
        let r = match self.raw_counted("POST", &self.lib("/commit"), Some(body), Some(Kind::Blob), sent) {
            Ok(r) => r,
            Err(e) => return if self.landed(commit) { Ok(Pushed::Moved) } else { Err(e) },
        };
        if (200..300).contains(&r.status) { return Ok(Pushed::Moved) }
        if self.no_route(&r) { return Ok(Pushed::Unsupported) }
        let body = serde_json::from_slice::<ErrorBody>(&r.body).ok();
        if r.status == 409 && body.as_ref().is_some_and(|b| b.error.code == "missing_objects") { return Ok(Pushed::Missing) }
        if r.status == 409 && body.as_ref().and_then(|b| b.error.head.as_ref()).is_some_and(|h| h.commit.as_deref() == Some(commit)) { return Ok(Pushed::Moved) }
        if r.status >= 500 && self.landed(commit) { return Ok(Pushed::Moved) }
        Err(self.failed(&r))
    }

    /// Whether the head is `commit` now (a push whose answer was lost landed); false when that
    /// can't be told either (the next sync finds out, `engine::State::sending`).
    fn landed(&self, commit: &str) -> bool { self.head_seq().ok().and_then(|h| h.commit).as_deref() == Some(commit) }

    /// `parts`, [`UPLOAD_PARALLEL`] requests at a time (a part only once the one before it was
    /// taken, so a dropped upload resumes much where it stopped: the next asks what's missing);
    /// `on` told on this thread how each goes, `counted` how far its body is. The first failure
    /// ends it, the requests under way let finish (or given up, paused); a pause between requests too.
    fn upload_all(&self, parts: &[Vec<(&str, Kind, &[u8])>], counted: bool, on: &mut dyn FnMut(Up)) -> Result<()> {
        let n = UPLOAD_PARALLEL.min(parts.len());
        #[cfg(not(target_family = "wasm"))]
        if n > 1 {
            use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
            enum Ev { Sent(usize, u64), Done(usize, Result<()>) }
            let (next, failed) = (&AtomicUsize::new(0), &AtomicBool::new(false));
            let (tx, rx) = std::sync::mpsc::channel::<Ev>();
            return std::thread::scope(|s| {
                for _ in 0..n {
                    let tx = tx.clone();
                    s.spawn(move || loop {
                        if failed.load(SeqCst) || self.stopped() { break }
                        let i = next.fetch_add(1, SeqCst);
                        let Some(p) = parts.get(i) else { break };
                        let t = tx.clone();
                        let tell = move |w: u64| { let _ = t.send(Ev::Sent(i, w)); };
                        let r = self.upload(p, counted.then_some(&tell as &dyn Fn(u64)));
                        if r.is_err() { failed.store(true, SeqCst) }
                        if tx.send(Ev::Done(i, r)).is_err() { break }
                    });
                }
                drop(tx);
                let (mut done, mut err) = (0, None);
                for e in rx {
                    match e {
                        Ev::Sent(i, w) => if err.is_none() { on(Up::Sent(i, w)) },
                        Ev::Done(i, Ok(())) => { done += 1; if err.is_none() { on(Up::Done(i)) } }
                        Ev::Done(_, Err(e)) => { err.get_or_insert(e); }
                    }
                }
                match err {
                    Some(e) => Err(e),
                    None if done < parts.len() => Err(Error::Offline(super::super::PAUSED.into())),
                    None => Ok(()),
                }
            });
        }
        let _ = n;
        let on = std::cell::RefCell::new(on);
        for (i, p) in parts.iter().enumerate() {
            let tell = |w: u64| (on.borrow_mut())(Up::Sent(i, w));
            self.upload(p, counted.then_some(&tell as &dyn Fn(u64)))?;
            (on.borrow_mut())(Up::Done(i));
        }
        Ok(())
    }

    /// Uploads in requests of up to [`api::MAX_UPLOAD_OBJECTS`] / [`UPLOAD_PART_BYTES`], in order.
    fn parts<'a>(objs: &[(&'a str, Kind, &'a [u8])]) -> Vec<Vec<(&'a str, Kind, &'a [u8])>> {
        let mut out = vec![];
        let mut part: Vec<(&str, Kind, &[u8])> = vec![];
        let mut size = 0u64;
        for &(sha, kind, bytes) in objs {
            if !part.is_empty() && (part.len() == api::MAX_UPLOAD_OBJECTS || size + bytes.len() as u64 + 128 > UPLOAD_PART_BYTES) {
                out.push(std::mem::take(&mut part));
                size = 0;
            }
            part.push((sha, kind, bytes));
            size += bytes.len() as u64 + 64;
        }
        if !part.is_empty() { out.push(part) }
        out
    }

    /// Small blobs, many per request; what didn't come is fetched one by one.
    fn small_blobs(&self, shas: &[Sha]) -> Result<HashMap<Sha, Vec<u8>>> {
        let mut got = HashMap::new();
        {
            let inline = self.inline.lock().unwrap();
            for s in shas { if let Some(b) = inline.get(s) { got.insert(s.clone(), b.clone()); } }
            // Fetched ahead under the stored id (an encrypted library's: sealed, opened here).
            if let Some(a) = &self.ahead {
                for s in shas {
                    if got.contains_key(s) { continue }
                    let id = self.stored_id(s);
                    if let Some(b) = a.take(&id) && let Ok(b) = self.codec.open(&id, Kind::Blob, b) && blob_sha(&b) == *s { got.insert(s.clone(), b); }
                }
            }
        }
        let rest: Vec<Sha> = shas.iter().filter(|s| !got.contains_key(*s)).cloned().collect();
        // Several requests side by side (a request's answer carries at most `MAX_BATCH_BYTES`,
        // and one at a time a phone fetched 450 MB of pictures at about 2 MB/s).
        #[cfg(not(target_family = "wasm"))]
        if rest.len() > 1 {
            let n = rest.len().div_ceil(PARALLEL.min(rest.len()));
            let parts: Vec<Result<HashMap<Sha, Vec<u8>>>> = std::thread::scope(|s| {
                let running: Vec<_> = rest.chunks(n).map(|part| s.spawn(move || self.batch_blobs(part))).collect();
                running.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(Error::Other("a download thread stopped".into())))).collect()
            });
            for p in parts { got.extend(p?) }
            return Ok(got)
        }
        got.extend(self.batch_blobs(&rest)?);
        Ok(got)
    }

    /// `shas` by `/v1/objects/batch`, one request after another; what didn't come is fetched one by one.
    fn batch_blobs(&self, shas: &[Sha]) -> Result<HashMap<Sha, Vec<u8>>> {
        let mut got = HashMap::new();
        for part in shas.chunks(api::MAX_SHAS_PER_REQUEST) { self.batch_into(part, &mut got)? }
        Ok(got)
    }

    /// [`QuietCloud::batch_blobs`] for one request's worth. A request that times out or is cut
    /// off (a slow link: a phone fetching pictures across the world at 50 KB/s never got a 16 MB
    /// answer inside the timeout, and started the same batch over each time) is asked again as
    /// two of half the size, down to one object a request; what came is kept.
    fn batch_into(&self, part: &[Sha], got: &mut HashMap<Sha, Vec<u8>>) -> Result<()> {
        let mut want: Vec<Sha> = part.iter().filter(|s| !got.contains_key(*s)).cloned().collect();
        // Asked for by the stored id (a sealed blob's, in an encrypted library), kept by the plaintext's.
        let plain_of: HashMap<Sha, Sha> = want.iter().map(|s| (self.stored_id(s), s.clone())).collect();
        while !want.is_empty() {
            let ids: Vec<Sha> = want.iter().map(|s| self.stored_id(s)).collect();
            let r = match self.send("POST", "/v1/objects/batch", Some(serde_json::to_vec(&Shas { shas: ids }).unwrap()), None) {
                Ok(r) => r,
                Err(Error::Offline(_)) if want.len() > 1 && !self.stopped() => {
                    let (a, b) = want.split_at(want.len() / 2);
                    self.batch_into(a, got)?;
                    return self.batch_into(b, got)
                }
                Err(e) => return Err(e),
            };
            let objs = api::decode_batch(&r.body)?;
            if objs.is_empty() { break }
            for (id, kind, stored) in objs {
                let Some(sha) = plain_of.get(&id) else { return Err(Error::Other(format!("object {id} wasn't asked for"))) };
                let bytes = if kind == Kind::Blob { self.codec.open(&id, Kind::Blob, stored)? } else { vec![] };
                if kind != Kind::Blob || blob_sha(&bytes) != *sha { return Err(Error::Other(format!("object {id} came back different"))) }
                got.insert(sha.clone(), bytes);
            }
            want.retain(|s| !got.contains_key(s));
        }
        for s in want { let b = self.blob(&s)?; got.insert(s, b); }
        Ok(())
    }
}

/// How many commits above the highest seen a new head is followed down to it (beyond, the height alone: a device long offline).
const ANCESTRY_WALK: u64 = 256;

impl SyncRemote for QuietCloud {
    fn head(&self, _branch: &str) -> Result<Option<Sha>> {
        if let Some(h) = self.primed.lock().unwrap().take() { return self.check_head(h.as_deref()) }
        let h = self.head_seq()?.commit;
        self.check_head(h.as_deref())
    }

    fn changed(&self, from: &str, to: &str) -> Result<Vec<Change>> {
        let cached = self.pulled.lock().unwrap().take().filter(|(f, t, _)| f.as_deref() == Some(from) && t.as_deref() == Some(to)).map(|(_, _, l)| l);
        // An encrypted library's changes are worked out here from its two signed commits: a list
        // the service made up would have this device remove or replace files (finding 5).
        let list = if self.sealed() { None } else { match cached { Some(l) => Some(l), None => self.changes_from(Some(from), Some(to))?.and_then(|c| c.changes) } };
        if let Some(list) = list {
            return Ok(list.into_iter().map(|f| {
                let status = match (&f.before, &f.sha) { (None, _) => Status::Added, (_, None) => Status::Removed, _ => Status::Modified };
                Change { path: f.path, status, sha: f.sha, previous: None }
            }).collect());
        }
        // The service left it to us (or predates `/changes`): compare the trees here.
        let (a, b) = (self.commit_obj(from)?, self.commit_obj(to)?);
        let mut d = vec![];
        object::diff(Some(&a.tree), Some(&b.tree), "", &|s| self.tree_items(s), &mut d)?;
        Ok(d.into_iter().map(|(path, x, y)| {
            let status = match (&x, &y) { (None, _) => Status::Added, (_, None) => Status::Removed, _ => Status::Modified };
            Change { path, status, sha: y.map(|i| i.sha), previous: None }
        }).collect())
    }

    fn tree(&self, commit: &str) -> Result<Vec<Entry>> {
        Ok(self.files(commit)?.into_iter().map(|(path, it)| Entry { path, sha: it.sha, size: it.size.unwrap_or(0) }).collect())
    }

    fn blob(&self, sha: &str) -> Result<Vec<u8>> {
        if let Some(b) = self.inline.lock().unwrap().get(sha) { return Ok(b.clone()) }
        let list = self.chunked.lock().unwrap().get(sha).cloned();
        let Some(list) = list else {
            let b = self.get(&self.stored_id(sha), Kind::Blob)?;
            if self.sealed() && blob_sha(&b) != sha { return Err(Error::Other(format!("file {sha} came back different"))) }
            return Ok(b)
        };
        let c = Chunks::decode(&self.meta(&list, Kind::Chunks)?)?;
        let mut out = Vec::with_capacity(c.size as usize);
        for s in &c.chunks { out.extend(self.get(s, Kind::Blob)?) }
        if blob_sha(&out) != sha { return Err(Error::Other(format!("file {sha} came back different"))) }
        Ok(out)
    }

    fn snapshot(&self, commit: &str) -> Result<Vec<(String, Vec<u8>)>> {
        let files = self.files(commit)?;
        let small: Vec<Sha> = files.iter().filter(|(_, i)| i.chunks.is_none()).map(|(_, i)| i.sha.clone()).collect();
        let got = self.small_blobs(&small)?;
        let mut out = vec![];
        for (path, it) in files {
            let bytes = match got.get(&it.sha) { Some(b) if it.chunks.is_none() => b.clone(), _ => self.blob(&it.sha)? };
            out.push((path, bytes));
        }
        Ok(out)
    }

    /// Chunked ones (a caller's mistake) are fetched whole, one by one.
    fn blobs(&self, shas: &[Sha]) -> Result<HashMap<Sha, Vec<u8>>> {
        let (chunked, small): (Vec<Sha>, Vec<Sha>) = {
            let ch = self.chunked.lock().unwrap();
            shas.iter().cloned().partition(|s| ch.contains_key(s))
        };
        // Fetched meanwhile: waited for. Failed (or another batch): asked for again here as before.
        let next = self.next.lock().unwrap().take();
        let early = next.filter(|(s, _)| *s == small).and_then(|(_, rx)| rx.recv().ok()).and_then(|r| r.ok());
        let mut got = early.unwrap_or_default();
        let rest: Vec<Sha> = small.iter().filter(|s| !got.contains_key(*s)).cloned().collect();
        got.extend(self.small_blobs(&rest)?);
        for s in chunked { let b = self.blob(&s)?; got.insert(s, b); }
        Ok(got)
    }

    /// On a thread of its own, by a copy of this client (no caches; the same pause), the answer kept
    /// for the [`blobs`](SyncRemote::blobs) that asks for these. Not in a browser (no threads there)
    /// nor where contents come [`Ahead`]: whoever gives them fetches ahead itself.
    fn prefetch(&self, shas: &[Sha]) {
        #[cfg(not(target_family = "wasm"))]
        if self.ahead.is_none() {
            let small: Vec<Sha> = { let ch = self.chunked.lock().unwrap(); shas.iter().filter(|s| !ch.contains_key(*s)).cloned().collect() };
            let mut c = QuietCloud::new(self.http.clone(), self.session.clone(), &self.library).with_stop(self.stop.clone());
            (c.codec, c.located) = (self.codec.clone(), self.located.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            // What came with `/changes` is here already (blobs takes it then).
            let want: Vec<Sha> = { let inline = self.inline.lock().unwrap(); small.iter().filter(|s| !inline.contains_key(*s)).cloned().collect() };
            if std::thread::Builder::new().name("quiet-prefetch".into()).spawn(move || { let _ = tx.send(c.small_blobs(&want)); }).is_ok() {
                *self.next.lock().unwrap() = Some((small, rx));
            }
        }
        #[cfg(target_family = "wasm")]
        let _ = shas;
    }

    fn blob_parts(&self, sha: &str, part: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let list = self.chunked.lock().unwrap().get(sha).cloned();
        let Some(list) = list else { return part(&self.blob(sha)?) };
        let c = Chunks::decode(&self.meta(&list, Kind::Chunks)?)?;
        // Each chunk is checked by its own id as it comes; the whole by the file's, at the end.
        let mut h = sha1_smol::Sha1::new();
        h.update(format!("blob {}\0", c.size).as_bytes());
        for s in &c.chunks { let b = self.get(s, Kind::Blob)?; h.update(&b); part(&b)?; }
        if h.digest().to_string() != sha { return Err(Error::Other(format!("file {sha} came back different"))) }
        Ok(())
    }

    fn messages(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let mut out = vec![];
        let mut at = Some(to.to_string());
        // Usually one or two commits; a long way back isn't worth the requests.
        while let Some(c) = at.filter(|c| c != from) {
            if out.len() == 50 { break }
            let commit = self.commit_obj(&c)?;
            out.push(commit.message);
            at = commit.parent;
        }
        Ok(out)
    }

    fn commit(&self, _branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str) -> Result<Sha> {
        self.put(parent, changes, message, None)
    }

    fn tried(&self) -> Option<Sha> { self.tried.lock().unwrap().clone() }

    /// Up the parents from `head`, no further than `since` and 50 commits (a push whose answer was
    /// lost is found again by the next sync, a commit or two later).
    fn descends(&self, head: &str, commit: &str, since: Option<&str>) -> Result<bool> {
        let mut at = Some(head.to_string());
        for _ in 0..50 {
            let Some(c) = at else { break };
            if c == commit { return Ok(true) }
            if Some(c.as_str()) == since { break }
            at = self.commit_obj(&c)?.parent;
        }
        Ok(false)
    }

    fn commit_sent(&self, _branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str, sent: &dyn Fn(Sent)) -> Result<Sha> {
        self.put(parent, changes, message, Some(sent))
    }
}

impl QuietCloud {
    /// `changes` on `parent` up and the head moved to them; `sent` (a first upload): in small requests, told after each.
    fn put(&self, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str, sent: Option<&dyn Fn(Sent)>) -> Result<Sha> {
        // None until this push's commit is made: an error before that leaves no commit to look for.
        *self.tried.lock().unwrap() = None;
        let base_tree = match parent { Some(p) => Some(self.commit_obj(p)?.tree), None => None };
        let fetch = |s: &str| self.tree_items(s);
        let mut root = Node::open(base_tree.as_deref(), &fetch)?;
        // Contents to upload, in order: blobs and chunks, chunk lists, trees, the commit.
        let mut objs: Vec<(Sha, Kind, std::borrow::Cow<[u8]>)> = vec![];
        // Each file's last object (its blob, or its chunk list): once that is up, so is the file.
        let mut files: HashMap<Sha, u64> = HashMap::new();
        for (path, bytes) in changes {
            if !super::super::safe_path(path) { return Err(Error::Local(format!("can't sync a file named {path:?}"))) }
            match bytes {
                Some(b) => {
                    if b.len() as u64 > api::MAX_FILE_BYTES { return Err(Error::Quota(format!("{path} is larger than 1 GB"))) }
                    let (item, o) = object::file_objects_in(&self.codec, "", b);
                    if let Some((s, _, _)) = o.last() { *files.entry(s.clone()).or_default() += 1 }
                    objs.extend(o);
                    root.set(path, Some(item), &fetch)?;
                }
                None => root.set(path, None, &fetch)?,
            }
        }
        let mut trees = vec![];
        let tree = root.write_in(&self.codec, &mut trees);
        objs.extend(trees.into_iter().map(|(s, b)| (s, Kind::Tree, b.into())));
        let (commit, cb) = match &self.codec {
            Codec::Plain => {
                let c = Commit {
                    v: object::OBJECT_VERSION, tree, parent: parent.map(Into::into),
                    device: self.session.device_id.clone(), device_name: self.session.device_name.clone(),
                    time: now(), message: message.into(), enc: "none".into(), format: api::FORMAT, app: self.session.app.clone(),
                };
                let cb = c.encode();
                (object::object_sha(Kind::Commit, &cb), cb)
            }
            Codec::Sealed(v) => {
                let n = match parent { Some(p) => self.sealed_commit(p)?.n + 1, None => 1 };
                let mut c = super::e2ee::vault::SealedCommit {
                    v: super::e2ee::vault::COMMIT_VERSION, tree: tree.clone(), e: v.current, parent: parent.map(Into::into), n,
                    device: self.session.device_id.clone(), device_name: self.session.device_name.clone(),
                    time: now(), message: message.into(), format: api::FORMAT, app: self.session.app.clone(),
                    migrated_from: None, signer: String::new(), sig: String::new(),
                };
                v.sign(&mut c);
                let (id, env) = self.codec.seal(Kind::Commit, serde_json::to_vec(&c).expect("a commit encodes").into(), &[tree]);
                self.heights.lock().unwrap().insert(id.clone(), n);
                (id, env.into_owned())
            }
        };
        *self.tried.lock().unwrap() = Some(commit.clone());
        objs.push((commit.clone(), Kind::Commit, cb.into()));

        let mut seen = std::collections::HashSet::new();
        objs.retain(|(s, _, _)| seen.insert(s.clone()));
        let all: Vec<(&str, Kind, &[u8])> = objs.iter().map(|(s, k, b)| (s.as_str(), *k, &**b)).collect();
        let expect = parent;
        let size: u64 = all.iter().map(|(_, _, b)| b.len() as u64 + 64).sum();
        // A small push (an edit): everything new in one request, without asking what the service has.
        let mut done = sent.is_none() && all.len() <= api::MAX_UPLOAD_OBJECTS && size + 1024 <= api::MAX_REQUEST_BYTES && matches!(self.push(expect, &commit, &all, None)?, Pushed::Moved);
        if !done {
            // A big one (or a first upload, which is told how far it has got): only what's missing, many
            // objects per request (blobs before the trees and commit that name them); the last request moves the head too.
            let ids: Vec<Sha> = all.iter().map(|(s, _, _)| s.to_string()).collect();
            let missing: HashSet<Sha> = self.missing(&ids)?.into_iter().collect();
            let need: Vec<(&str, Kind, &[u8])> = all.iter().copied().filter(|(s, _, _)| missing.contains(*s)).collect();
            let mut parts = Self::parts(&need);
            let last = parts.pop().unwrap_or_default();
            // What the service has already counts as sent; each request moves on as its body goes out:
            // the bytes, and each file whose last object the body has passed.
            let len = |p: &[(&str, Kind, &[u8])]| p.iter().map(|(_, _, b)| b.len() as u64).sum::<u64>();
            let all_files = files.values().sum::<u64>();
            let up_files = |p: &[(&str, Kind, &[u8])]| p.iter().filter_map(|(s, _, _)| files.get(*s)).sum::<u64>();
            let total = len(&all);
            let at = std::cell::Cell::new(Sent { files: (all_files - up_files(&need), all_files), bytes: (total - len(&need), total) });
            // Never back: a request sent again (a dropped connection) counts its body from the start.
            let shown = std::cell::Cell::new(Sent::default());
            let tell = |s: Sent| if let Some(f) = sent && s.bytes.0 >= shown.get().bytes.0 && s.files.0 >= shown.get().files.0 { shown.set(s); f(s) };
            tell(at.get());
            // One request's body (after `head` bytes of its own): where each object ends in it, its size, its files.
            let request = |p: &[(&str, Kind, &[u8])], head: u64| {
                let mut end = head;
                p.iter().map(|(s, k, b)| {
                    end += format!("{s} {} {}\n", k.name(), b.len()).len() as u64 + b.len() as u64;
                    (end, b.len() as u64, files.get(*s).copied().unwrap_or(0))
                }).collect::<Vec<_>>()
            };
            // A request `w` bytes into its body: the files it has passed, and its bytes.
            let partial = |marks: &[(u64, u64, u64)], w: u64| {
                let (mut f, mut b, mut prev) = (0, 0, 0);
                for &(end, size, n) in marks {
                    if w >= end { f += n; b += size } else { b += size * w.saturating_sub(prev).min(end - prev) / (end - prev).max(1); break }
                    prev = end;
                }
                (f, b)
            };
            let going = |marks: &[(u64, u64, u64)], w: u64| {
                let (base, (f, b)) = (at.get(), partial(marks, w));
                tell(Sent { files: (base.files.0 + f, all_files), bytes: (base.bytes.0 + b, total) });
            };
            let finished = |p: &[(&str, Kind, &[u8])]| { let a = at.get(); at.set(Sent { files: (a.files.0 + up_files(p), all_files), bytes: (a.bytes.0 + len(p), total) }); tell(at.get()) };
            // Several requests side by side (`upload_all`): what is done, plus how far each under way has got.
            let marks: Vec<_> = parts.iter().map(|p| request(p, 0)).collect();
            let mut flying: HashMap<usize, u64> = HashMap::new();
            self.upload_all(&parts, sent.is_some(), &mut |e| {
                match e { Up::Sent(i, w) => { flying.insert(i, w); } Up::Done(i) => { flying.remove(&i); finished(&parts[i]); } }
                let base = at.get();
                let (f, b) = flying.iter().map(|(&i, &w)| partial(&marks[i], w)).fold((0, 0), |(f, b), (g, c)| (f + g, b + c));
                tell(Sent { files: (base.files.0 + f, all_files), bytes: (base.bytes.0 + b, total) });
            })?;
            let head = serde_json::to_vec(&Push { expect: expect.map(Into::into), commit: commit.clone() }).map_or(0, |v| v.len() as u64 + 1);
            let marks = request(&last, head);
            let counted = |w: u64| going(&marks, w);
            done = matches!(self.push(expect, &commit, &last, sent.map(|_| &counted as &dyn Fn(u64)))?, Pushed::Moved);
            if !done {
                if !last.is_empty() { self.upload(&last, None)? }
                let _: Head = self.json("POST", &self.lib("/head"), Some(&MoveHead { expect: expect.map(Into::into), commit: commit.clone() }))?;
            }
            finished(&last);
        }
        // What this device just wrote it needn't fetch back next time (each sync has its own client).
        for (sha, kind, bytes) in objs {
            if kind == Kind::Blob { continue }
            self.keep_on_disk(&sha, &bytes);
            if let Ok(plain) = self.codec.open(&sha, kind, bytes.into_owned()) { self.cache.lock().unwrap().insert(sha, Arc::new(plain)); }
        }
        // This device's own commit is as high as it has seen now.
        if let Some(n) = self.heights.lock().unwrap().get(&commit).copied() { *self.floor.lock().unwrap() = Some((n, commit.clone())); }
        Ok(commit)
    }
}

/// Milliseconds since 1970.
pub fn now() -> u64 { web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }
