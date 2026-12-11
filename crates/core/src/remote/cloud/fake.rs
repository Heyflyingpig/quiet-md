//! [`FakeCloud`]: the service's API in memory, as an [`Http`], so the client,
//! the desktop runtime and the interface can be built and tested without
//! Cloudflare (cloud-sync.md §14, L7). It keeps the service's rules that
//! sync depends on — sign-in, per-account objects checked against their ids,
//! the head moved only from where the mover expects and only once what it
//! needs is stored, the space limit — and can play the network going away,
//! errors, and another device moving the head first.
//!
//! Sign in with `id_token` `fake:<email>`. [`FakeCloud::self_hosted`] plays a
//! server on someone's own Cloudflare (cloud-self-host.md): no Google, one
//! user, devices paired with its key or a one-time code.

use super::api::{self, ChangedFile, Changes, ChangesFrom, ErrorBody, Head, Libraries, Library, Log, LogEntry, Me, MoveHead, NewLibrary, Push, RenameLibrary, Shas, SignedIn, User};
use super::e2ee;
use super::object::{self, Commit, Item, Kind};
use super::super::{Error, Http, Request, Response, Result, Sha};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

type Hook = Box<dyn FnOnce() + Send>;

/// User ids unique across every fake cloud in a run: what is kept per account outside the cloud (the
/// test escrow, one for the whole run once a test sets it) never mixes two tests' accounts.
static NEXT_USER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
pub struct FakeCloud {
    inner: Mutex<Inner>,
    /// Run (outside the lock) just before the next head move is handled.
    before_move: Mutex<Option<Hook>>,
}

#[derive(Default)]
struct Inner {
    /// What `/v1/status` says of end-to-end encryption (None: an older service, says nothing).
    e2ee: Option<String>,
    /// Session token → user id.
    sessions: HashMap<String, String>,
    users: BTreeMap<String, User>,
    libraries: BTreeMap<String, Lib>,
    /// Objects by (user id, sha).
    objects: HashMap<(String, Sha), (Kind, Vec<u8>)>,
    quota: u64,
    offline: bool,
    /// Responses given instead of the next requests' (status, error code).
    fail: Vec<(u16, String)>,
    requests: Vec<(String, String)>,
    next_id: u64,
    /// Plays a service from before `/commit` and `/changes` (`no route`).
    legacy: bool,
    /// A self-hosted server's key; pairing codes not yet used.
    key: Option<String>,
    codes: Vec<String>,
    /// Lists every library as plaintext (a service lying to a device joining an encrypted one).
    hide_enc: bool,
    /// End-to-end encryption's keys (cloud-e2ee.md §7): each account's device log and root key
    /// boxes, each library's key boxes, the pairing mailboxes (id → account, messages).
    key_log: HashMap<String, Vec<String>>,
    key_boxes: HashMap<String, BTreeMap<(u32, String), String>>,
    library_keys: HashMap<String, BTreeMap<u32, String>>,
    pairs: BTreeMap<String, Pair>,
}

/// A pairing mailbox, as keys.ts keeps it: between the session that opened it and the first other
/// session to write, each in one role (`h:` or `n:`).
#[derive(Default)]
struct Pair { user: String, messages: Vec<String>, owner: String, owner_role: Option<String>, peer: Option<String>, peer_role: Option<String> }

struct Lib {
    user: String,
    name: String,
    format: u32,
    head: Option<Sha>,
    seq: u64,
    log: Vec<LogEntry>,
    created: u64,
    updated: u64,
    deleted: bool,
    enc: Option<String>,
    meta: Option<String>,
}

impl FakeCloud {
    pub fn new() -> Self { let f = FakeCloud::default(); f.inner.lock().unwrap().quota = api::QUOTA_BYTES; f }

    /// A self-hosted server with key `key`.
    pub fn self_hosted(key: &str) -> Self { let f = FakeCloud::new(); f.inner.lock().unwrap().key = Some(key.into()); f }
    /// The service's end-to-end encryption mode (`opt-in`, `default`).
    pub fn set_e2ee(&self, mode: &str) { self.inner.lock().unwrap().e2ee = Some(mode.into()) }

    /// Every request fails as offline until set back.
    pub fn set_offline(&self, offline: bool) { self.inner.lock().unwrap().offline = offline }

    /// Each account's space.
    pub fn set_quota(&self, bytes: u64) { self.inner.lock().unwrap().quota = bytes }

    /// The next request is answered with this error.
    pub fn fail_next(&self, code: &str) {
        let status = ErrorBody::new(code, "").status();
        self.inner.lock().unwrap().fail.push((status, code.into()))
    }

    /// `f` runs just before the next head move is handled: another device committing first.
    pub fn before_next_move(&self, f: impl FnOnce() + Send + 'static) { *self.before_move.lock().unwrap() = Some(Box::new(f)) }

    /// Answers `/commit` and `/changes` as a service from before them does.
    pub fn set_legacy(&self, legacy: bool) { self.inner.lock().unwrap().legacy = legacy }
    pub fn hide_enc(&self, hide: bool) { self.inner.lock().unwrap().hide_enc = hide }

    /// The email of the account `token` is signed in to.
    pub fn inner_email(&self, token: &str) -> String { let i = self.inner.lock().unwrap(); i.users[&i.sessions[token]].email.clone() }

    /// The requests so far, as (method, path).
    pub fn requests(&self) -> Vec<(String, String)> { self.inner.lock().unwrap().requests.clone() }

    /// A session for `email` without the round trip; returns the token.
    pub fn sign_in(&self, email: &str) -> String { self.inner.lock().unwrap().sign_in(email).0 }

    /// A library for the account of `token`; returns its id.
    pub fn create_library(&self, token: &str, name: &str) -> String {
        let mut i = self.inner.lock().unwrap();
        let user = i.sessions[token].clone();
        i.new_library(&user, name, api::FORMAT).id
    }

    /// An end-to-end encrypted library for the account of `token` (its key and meta not put yet); returns its id.
    pub fn create_encrypted_library(&self, token: &str) -> String {
        let mut i = self.inner.lock().unwrap();
        let user = i.sessions[token].clone();
        let id = i.new_library(&user, "", api::FORMAT).id;
        i.libraries.get_mut(&id).unwrap().enc = Some(api::ENC_E2EE.into());
        id
    }

    /// Everything the service keeps, as one run of bytes (objects, library names, logs): what a
    /// test searches for plaintext (cloud-e2ee.md §12).
    pub fn stored(&self) -> Vec<u8> {
        let i = self.inner.lock().unwrap();
        let mut out = vec![];
        for ((u, s), (k, b)) in &i.objects { out.extend(format!("{u} {s} {}\n", k.name()).bytes()); out.extend(b); out.push(b'\n') }
        for (id, l) in &i.libraries {
            out.extend(format!("{id} {} {} {:?}\n", l.name, l.format, l.head).bytes());
            for e in &l.log { out.extend(format!("{} {} {:?} {} {}\n", e.seq, e.commit, e.parent, e.device_name, e.message).bytes()) }
        }
        out
    }

    /// Plays a service that rolls a library back: its head set to `commit` as it is.
    pub fn set_head(&self, lib: &str, commit: Option<&str>) {
        let mut i = self.inner.lock().unwrap();
        let l = i.libraries.get_mut(lib).unwrap();
        l.head = commit.map(Into::into);
        l.seq += 1;
    }

    /// Plays a service that changes an object: one byte of it flipped.
    pub fn tamper(&self, sha: &str) {
        let mut i = self.inner.lock().unwrap();
        let o = i.objects.iter_mut().find(|((_, s), _)| s == sha).unwrap();
        let n = o.1.1.len();
        o.1.1[n - 1] ^= 1;
    }

    /// A stored object's kind and bytes.
    pub fn object(&self, sha: &str) -> Option<(Kind, Vec<u8>)> { self.inner.lock().unwrap().objects.iter().find(|((_, s), _)| s == sha).map(|(_, o)| o.clone()) }

    /// Every object id stored.
    pub fn object_ids(&self) -> Vec<(Sha, Kind)> { self.inner.lock().unwrap().objects.iter().map(|((_, s), (k, _))| (s.clone(), *k)).collect() }

    /// Bytes stored for the account of `token`.
    pub fn used(&self, token: &str) -> u64 { let i = self.inner.lock().unwrap(); let u = i.sessions[token].clone(); i.used(&u) }
}

impl Http for FakeCloud {
    /// The body told as it goes out, a little at a time (as a real connection does).
    fn send_counted(&self, req: Request, sent: &dyn Fn(u64)) -> Result<Response> {
        let n = req.body.as_ref().map_or(0, |b| b.len() as u64);
        for k in 1..=8 { sent(n * k / 8) }
        self.send(req)
    }
    fn send(&self, req: Request) -> Result<Response> {
        let path = req.url.split_once("://").map_or(req.url.as_str(), |(_, r)| r.find('/').map_or("/", |i| &r[i..])).to_string();
        if req.method == "POST" && (path.ends_with("/head") || path.ends_with("/commit")) {
            let hook = self.before_move.lock().unwrap().take();
            if let Some(f) = hook { f() }
        }
        let mut i = self.inner.lock().unwrap();
        if i.offline { return Err(Error::Offline("fake cloud is offline".into())) }
        i.requests.push((req.method.clone(), path.clone()));
        if !i.fail.is_empty() {
            let (status, code) = i.fail.remove(0);
            return Ok(err(status, &code, "injected"));
        }
        Ok(i.route(&req, &path).unwrap_or_else(|(status, code, msg)| err(status, code, &msg)))
    }
}

type Answer = std::result::Result<Response, (u16, &'static str, String)>;

/// A plain object's id is SHA-1 of it; an encrypted one's can't be checked here (it is keyed), only its envelope's shape and kind.
fn id_matches(sha: &str, kind: Kind, bytes: &[u8]) -> bool {
    if bytes.starts_with(e2ee::keys::MAGIC) { return object::is_sha(sha) && e2ee::keys::Header::parse(bytes).is_ok_and(|h| h.kind == kind) }
    object::object_sha(kind, bytes) == sha
}

fn err(status: u16, code: &str, msg: &str) -> Response {
    let mut b = ErrorBody::new(code, msg);
    if status == 429 { b.error.retry_after = Some(1) }
    // `head_moved` carries the head (in the message here, as JSON, on its way out).
    if code == "head_moved" && let Ok(h) = serde_json::from_str::<Head>(msg) { b.error.head = Some(h) }
    Response { status, headers: vec![], body: serde_json::to_vec(&b).unwrap() }
}

fn ok(v: &impl serde::Serialize) -> Answer { Ok(Response { status: 200, headers: vec![], body: serde_json::to_vec(v).unwrap() }) }

fn body<T: serde::de::DeserializeOwned>(req: &Request) -> std::result::Result<T, (u16, &'static str, String)> {
    serde_json::from_slice(req.body.as_deref().unwrap_or(b"")).map_err(|e| (400, "bad_request", e.to_string()))
}

fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> { req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()) }

impl Inner {
    fn sign_in(&mut self, email: &str) -> (String, User) {
        let user = match self.users.values().find(|u| u.email == email) {
            Some(u) => u.clone(),
            None => {
                let u = User { id: format!("u{}", NEXT_USER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)), email: email.into(), name: email.split('@').next().unwrap_or(email).into(), picture: None, plan: "beta".into() };
                self.users.insert(u.id.clone(), u.clone());
                u
            }
        };
        self.next_id += 1;
        let token = format!("qs_fake_{}_{}", user.id, self.next_id);
        self.sessions.insert(token.clone(), user.id.clone());
        (token, user)
    }

    fn new_library(&mut self, user: &str, name: &str, format: u32) -> Library {
        self.next_id += 1;
        let id = format!("lib{}", self.next_id);
        let t = super::client::now();
        self.libraries.insert(id.clone(), Lib { user: user.into(), name: name.into(), format, head: None, seq: 0, log: vec![], created: t, updated: t, deleted: false, enc: None, meta: None });
        self.library(&id)
    }

    fn boxes_of(&self, user: &str) -> api::KeyBoxes {
        api::KeyBoxes { boxes: self.key_boxes.get(user).map(|m| m.iter().map(|((e, r), b)| api::KeyBox { epoch: *e, recipient: r.clone(), sealed: b.clone() }).collect()).unwrap_or_default() }
    }

    fn keys_of(&self, lib: &str) -> api::LibraryKeys {
        api::LibraryKeys { keys: self.library_keys.get(lib).map(|m| m.iter().map(|(e, b)| api::LibraryKey { epoch: *e, sealed: b.clone() }).collect()).unwrap_or_default() }
    }

    fn library(&self, id: &str) -> Library {
        let l = &self.libraries[id];
        Library { id: id.into(), name: l.name.clone(), format: l.format, head: l.head.clone(), created: l.created, updated: l.updated, bytes: 0, files: 0, enc: if self.hide_enc { None } else { l.enc.clone() }, meta: l.meta.clone(), plaintext_purged: None }
    }

    fn used(&self, user: &str) -> u64 { self.objects.iter().filter(|((u, _), _)| u == user).map(|(_, (_, b))| b.len() as u64).sum() }

    fn route(&mut self, req: &Request, path: &str) -> Answer {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let m = req.method.as_str();
        let own = self.key.is_some();
        if parts == ["v1", "status"] {
            let server = own.then(|| api::ServerInfo { version: "fake".into(), storage: "do".into(), region: "auto".into(), key: "set".into(), quota: self.quota });
            return ok(&api::Status { ok: true, protocol: api::PROTOCOL, min_protocol: 1, min_app: None, message: None, mode: own.then(|| "selfhost".into()), server, e2ee: self.e2ee.clone() });
        }
        match header(req, api::H_PROTOCOL).and_then(|v| v.parse::<u32>().ok()) {
            Some(p) if p >= 1 => {}
            _ => return Err((426, "upgrade_required", "send Quiet-Protocol".into())),
        }
        if own && (parts.get(2) == Some(&"google") || parts.get(2) == Some(&"apple")) { return Err((404, "not_found", "this server has no accounts".into())) }
        if own && m == "POST" && parts == ["v1", "auth", "pair"] {
            let b: api::PairSignIn = body(req)?;
            let known = Some(&b.secret) == self.key.as_ref() || self.codes.contains(&b.secret);
            if !known { return Err((401, "unauthorized", "that isn't this server's key".into())) }
            self.codes.retain(|c| *c != b.secret);
            let (token, mut user) = self.sign_in("");
            user.plan = "self".into();
            return ok(&SignedIn { token, user });
        }
        if m == "POST" && parts == ["v1", "auth", "google"] {
            let b: api::GoogleSignIn = body(req)?;
            // Google's code traded here as an id token would be (`fake:<email>` either way).
            let token = b.code.as_ref().filter(|_| b.id_token.is_empty()).map_or(b.id_token.as_str(), |c| c.code.as_str());
            let Some(email) = token.strip_prefix("fake:") else { return Err((401, "unauthorized", "bad id_token".into())) };
            let (token, user) = self.sign_in(email);
            return ok(&SignedIn { token, user });
        }
        if m == "POST" && parts == ["v1", "auth", "apple"] {
            let b: api::AppleSignIn = body(req)?;
            let Some(email) = b.identity_token.strip_prefix("fake:") else { return Err((401, "unauthorized", "bad identity_token".into())) };
            if b.nonce.is_empty() || b.authorization_code.is_empty() { return Err((400, "bad_request", "nonce and authorization_code".into())) }
            let (token, user) = self.sign_in(email);
            return ok(&SignedIn { token, user });
        }
        // Email: every code is 123456.
        if m == "POST" && parts == ["v1", "auth", "email", "start"] {
            let b: api::EmailStart = body(req)?;
            if !b.email.contains('@') { return Err((400, "bad_request", "that doesn't look like an email address".into())) }
            return ok(&api::EmailSent { resend_after: 60, expires_in: 600 });
        }
        if m == "POST" && parts == ["v1", "auth", "email", "verify"] {
            let b: api::EmailSignIn = body(req)?;
            if b.code != "123456" { return Err((401, "unauthorized", api::EMAIL_CODE_WRONG.into())) }
            let (token, user) = self.sign_in(&b.email.trim().to_lowercase());
            return ok(&SignedIn { token, user });
        }
        let token = header(req, "Authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("");
        let Some(user) = self.sessions.get(token).cloned() else { return Err((401, "unauthorized", "sign in".into())) };
        match (m, parts.as_slice()) {
            ("POST", ["v1", "auth", "logout"]) => { self.sessions.remove(token); ok(&serde_json::json!({})) }
            ("POST", ["v1", "pair"]) if own => {
                self.next_id += 1;
                let code = format!("qp_fake{:019}", self.next_id);
                self.codes.push(code.clone());
                ok(&api::PairCode { link: format!("https://fake.test/pair#{code}"), code, expires: super::client::now() + 600_000 })
            }
            ("POST", ["v1", "selfhost", "key"]) if own => {
                self.next_id += 1;
                let key = format!("qk_fake{:045}", self.next_id);
                self.key = Some(key.clone());
                ok(&api::NewKey { link: format!("https://fake.test/pair#{key}"), key })
            }
            ("GET", ["v1", "me"]) => {
                let used = self.used(&user);
                ok(&Me {
                    user: self.users[&user].clone(),
                    usage: api::Usage { current: used, history: 0, quota: self.quota, pending: 0 },
                    limits: api::Limits { max_file_bytes: api::MAX_FILE_BYTES, max_files_per_library: api::MAX_FILES_PER_LIBRARY, upload_bytes_per_hour: api::UPLOAD_BYTES_PER_HOUR },
                    sign_ins: vec![api::SignInMethod { provider: "google".into(), email: self.users[&user].email.clone() }],
                })
            }
            ("GET", ["v1", "libraries"]) => {
                let ids: Vec<String> = self.libraries.iter().filter(|(_, l)| l.user == user && !l.deleted).map(|(k, _)| k.clone()).collect();
                ok(&Libraries { libraries: ids.iter().map(|id| self.library(id)).collect() })
            }
            ("POST", ["v1", "libraries"]) => {
                let b: NewLibrary = body(req)?;
                let sealed = b.enc.as_deref() == Some(api::ENC_E2EE);
                let id = self.new_library(&user, if sealed { "" } else { &b.name }, b.format).id;
                if sealed { let l = self.libraries.get_mut(&id).unwrap(); l.enc = b.enc; l.meta = b.meta; }
                ok(&self.library(&id))
            }
            ("GET", ["v1", "keys", "log"]) => {
                let after: usize = query.split('&').find_map(|kv| kv.strip_prefix("after=")).and_then(|v| v.parse().ok()).unwrap_or(0);
                let log = self.key_log.get(&user).cloned().unwrap_or_default();
                ok(&api::KeyLog { records: log.into_iter().enumerate().skip(after).map(|(i, body)| api::KeyRecord { seq: i as u64 + 1, body }).collect() })
            }
            ("POST", ["v1", "keys", "log"]) => {
                let b: api::KeyRecord = body(req)?;
                let log = self.key_log.entry(user.clone()).or_default();
                if b.seq != log.len() as u64 + 1 { return Err((409, "head_moved", "the device list moved on".into())) }
                log.push(b.body);
                ok(&api::KeyLog::default())
            }
            ("GET", ["v1", "keys", "boxes"]) => ok(&self.boxes_of(&user)),
            ("PUT", ["v1", "keys", "boxes"]) => {
                let b: api::PutKeyBoxes = body(req)?;
                let m = self.key_boxes.entry(user.clone()).or_default();
                for x in b.boxes { m.insert((x.epoch, x.recipient), x.sealed); }
                for x in b.remove { m.remove(&(x.epoch, x.recipient)); }
                ok(&self.boxes_of(&user))
            }
            ("GET", ["v1", "keys", "pair"]) => ok(&api::PairBoxes { pairings: self.pairs.iter().rev().filter(|(_, p)| p.user == user).map(|(id, _)| api::PairBox { id: id.clone(), expires: 0 }).collect() }),
            ("POST", ["v1", "keys", "pair"]) => {
                self.next_id += 1;
                let id = format!("p_{:08}", self.next_id);
                self.pairs.insert(id.clone(), Pair { user: user.clone(), owner: token.to_string(), ..Default::default() });
                ok(&api::PairBox { id, expires: 0 })
            }
            (m @ ("PUT" | "GET" | "DELETE"), ["v1", "keys", "pair", id]) => {
                let id = id.to_string();
                if !self.pairs.get(&id).is_some_and(|p| p.user == user) { return Err((404, "not_found", "no such pairing".into())) }
                match m {
                    "PUT" => {
                        let b: serde_json::Value = body(req)?;
                        let msg = b["body"].as_str().unwrap_or("").to_string();
                        let role = msg.get(..2).filter(|r| *r == "h:" || *r == "n:").ok_or((400, "bad_request", "role".to_string()))?.to_string();
                        let p = self.pairs.get_mut(&id).unwrap();
                        let forbidden = || Err((403, "forbidden", "this pairing is between two other devices".to_string()));
                        if p.owner == token {
                            if p.owner_role.as_ref().map_or(p.peer_role.as_ref() == Some(&role), |r| *r != role) { return forbidden() }
                            p.owner_role = Some(role);
                        } else if p.peer.as_deref().is_none_or(|s| s == token) {
                            if p.peer_role.as_ref().map_or(p.owner_role.as_ref() == Some(&role), |r| *r != role) { return forbidden() }
                            p.peer = Some(token.to_string());
                            p.peer_role = Some(role);
                        } else { return forbidden() }
                        p.messages.push(msg);
                        ok(&api::PairMessages::default())
                    }
                    "GET" => {
                        let after: usize = query.split('&').find_map(|kv| kv.strip_prefix("after=")).and_then(|v| v.parse().ok()).unwrap_or(0);
                        ok(&api::PairMessages { messages: self.pairs[&id].messages.iter().enumerate().skip(after).map(|(i, b)| api::PairMessage { n: i as u64 + 1, body: b.clone() }).collect() })
                    }
                    _ => {
                        if self.pairs[&id].owner == token || self.pairs[&id].peer.as_deref() == Some(token) { self.pairs.remove(&id); }
                        ok(&serde_json::json!({}))
                    }
                }
            }
            (_, ["v1", "libraries", id, rest @ ..]) => {
                let id = id.to_string();
                match self.libraries.get(&id) { Some(l) if l.user == user && !l.deleted => {} _ => return Err((404, "not_found", "no such library".into())) }
                self.in_library(req, &user, &id, rest, query)
            }
            ("POST", ["v1", "objects", "missing"]) => {
                let b: Shas = body(req)?;
                if b.shas.len() > api::MAX_SHAS_PER_REQUEST { return Err((400, "bad_request", "too many ids".into())) }
                ok(&api::Missing { missing: b.shas.into_iter().filter(|s| !self.objects.contains_key(&(user.clone(), s.clone()))).collect() })
            }
            ("POST", ["v1", "objects", "batch"]) => {
                let b: Shas = body(req)?;
                let mut out: Vec<(&str, Kind, &[u8])> = vec![];
                let mut size = 0;
                for s in &b.shas {
                    let Some((k, bytes)) = self.objects.get(&(user.clone(), s.clone())) else { continue };
                    if size > 0 && size + bytes.len() as u64 > api::MAX_BATCH_BYTES { break }
                    size += bytes.len() as u64;
                    out.push((s, *k, bytes));
                }
                Ok(Response { status: 200, headers: vec![], body: api::encode_batch(&out) })
            }
            ("POST", ["v1", "objects", "upload"]) => {
                let objs = api::decode_batch(req.body.as_deref().unwrap_or(b"")).map_err(|e| (400, "bad_request", e.to_string()))?;
                self.store(&user, objs)?;
                ok(&serde_json::json!({}))
            }
            ("PUT", ["v1", "objects", sha]) => {
                let kind = header(req, api::H_OBJECT).and_then(Kind::parse).ok_or((400, "bad_request", "Quiet-Object".into()))?;
                let bytes = req.body.clone().unwrap_or_default();
                if bytes.len() as u64 > api::MAX_REQUEST_BYTES { return Err((413, "too_large", "object too large".into())) }
                if !id_matches(sha, kind, &bytes) { return Err((400, "bad_object", "id doesn't match".into())) }
                let key = (user.clone(), sha.to_string());
                if !self.objects.contains_key(&key) {
                    if self.used(&user) + bytes.len() as u64 > self.quota { return Err((413, "quota_exceeded", "the account's space is full".into())) }
                    self.objects.insert(key, (kind, bytes));
                }
                ok(&serde_json::json!({}))
            }
            ("GET", ["v1", "objects", sha]) => match self.objects.get(&(user.clone(), sha.to_string())) {
                Some((k, b)) => Ok(Response { status: 200, headers: vec![(api::H_OBJECT.into(), k.name().into())], body: b.clone() }),
                None => Err((404, "not_found", "no such object".into())),
            },
            _ => Err((404, "not_found", format!("no route {m} {path}"))),
        }
    }

    /// Objects of `/objects/upload` or `/commit`: checked, then all or none against the space.
    fn store(&mut self, user: &str, objs: Vec<(Sha, Kind, Vec<u8>)>) -> std::result::Result<(), (u16, &'static str, String)> {
        if objs.len() > api::MAX_UPLOAD_OBJECTS { return Err((400, "bad_request", "too many objects".into())) }
        if objs.iter().any(|(s, k, b)| !id_matches(s, *k, b)) { return Err((400, "bad_object", "id doesn't match".into())) }
        let adding: u64 = objs.iter().filter(|(s, _, _)| !self.objects.contains_key(&(user.to_string(), s.clone()))).map(|(_, _, b)| b.len() as u64).sum();
        if self.used(user) + adding > self.quota { return Err((413, "quota_exceeded", "the account's space is full".into())) }
        for (s, k, b) in objs { self.objects.entry((user.to_string(), s)).or_insert((k, b)); }
        Ok(())
    }

    fn get(&self, user: &str, s: &str, k: Kind) -> Option<Vec<u8>> { self.objects.get(&(user.to_string(), s.to_string())).filter(|(kk, _)| *kk == k).map(|(_, b)| b.clone()) }

    /// The ids an encrypted object names (its envelope's readable refs); none for a plain one.
    fn refs(&self, user: &str, s: &str) -> Option<Vec<Sha>> {
        let (_, b) = self.objects.get(&(user.to_string(), s.to_string()))?;
        e2ee::keys::Header::parse(b).ok().map(|h| h.refs)
    }

    /// Everything reachable from `root` by refs (what the service sees of an encrypted library); the ids not stored.
    fn closure(&self, user: &str, root: &str) -> (HashSet<Sha>, Vec<Sha>) {
        let (mut seen, mut missing, mut todo) = (HashSet::new(), vec![], vec![root.to_string()]);
        while let Some(s) = todo.pop() {
            if !seen.insert(s.clone()) { continue }
            match self.refs(user, &s) { Some(r) => todo.extend(r), None => if !self.objects.contains_key(&(user.to_string(), s.clone())) { missing.push(s) } }
        }
        (seen, missing)
    }

    /// Moves `id`'s head from `expect` to `commit` once what it needs is stored.
    fn move_head(&mut self, user: &str, id: &str, expect: Option<Sha>, commit: Sha) -> Answer {
        let head = |l: &Lib| Head { commit: l.head.clone(), seq: l.seq };
        let l = &self.libraries[id];
        if l.head != expect { return Err((409, "head_moved", serde_json::to_string(&head(l)).unwrap())) }
        let get = |s: &str, k: Kind| self.get(user, s, k);
        let c = get(&commit, Kind::Commit).ok_or((409, "missing_objects", "commit".into()))?;
        // An encrypted library takes only encrypted commits, a plaintext one only plaintext.
        if c.starts_with(e2ee::keys::MAGIC) != l.enc.is_some() { return Err((400, "bad_object", "the library's encryption and the commit's differ".into())) }
        // An encrypted commit can't be read: complete when everything its refs reach is stored (cloud-e2ee.md §7).
        if c.starts_with(e2ee::keys::MAGIC) {
            let (_, missing) = self.closure(user, &commit);
            if !missing.is_empty() { return Err((409, "missing_objects", missing.join(","))) }
            let l = self.libraries.get_mut(id).unwrap();
            l.seq += 1;
            l.head = Some(commit.clone());
            l.updated = super::client::now();
            l.log.push(LogEntry { seq: l.seq, commit, parent: expect, time: l.updated, device_name: String::new(), message: String::new() });
            return ok(&head(l))
        }
        let c = Commit::decode(&c).map_err(|e| (400, "bad_object", e.to_string()))?;
        if c.parent != expect { return Err((400, "bad_object", "the commit's parent isn't the expected head".into())) }
        if c.format > api::FORMAT { return Err((426, "upgrade_required", "folder format".into())) }
        let old_tree = c.parent.as_ref().and_then(|p| get(p, Kind::Commit)).and_then(|b| Commit::decode(&b).ok()).map(|p| p.tree);
        let fetch = |s: &str| -> Result<Vec<Item>> { object::decode_tree(&get(s, Kind::Tree).ok_or_else(|| Error::NotFound(s.into()))?) };
        let mut need = vec![];
        if let Err(e) = object::introduced(&c.tree, old_tree.as_deref(), &fetch, &mut need) {
            return Err((409, "missing_objects", e.to_string()));
        }
        let missing: Vec<Sha> = need.into_iter().filter(|(s, k)| get(s, *k).is_none()).map(|(s, _)| s).collect();
        if !missing.is_empty() { return Err((409, "missing_objects", missing.join(","))) }
        let l = self.libraries.get_mut(id).unwrap();
        l.seq += 1;
        l.head = Some(commit.clone());
        l.updated = super::client::now();
        l.log.push(LogEntry { seq: l.seq, commit, parent: c.parent, time: c.time, device_name: c.device_name, message: c.message });
        ok(&head(l))
    }

    /// `/changes`: the files that differ, with the small new contents, smallest first, up to the budget.
    fn changes(&self, user: &str, id: &str, q: ChangesFrom) -> Answer {
        let l = &self.libraries[id];
        let head = Head { commit: l.head.clone(), seq: l.seq };
        let to = q.to.or_else(|| head.commit.clone());
        // An encrypted library: no files to name, only the objects `to` reaches and `from` doesn't
        // (commit, trees, chunk lists, then the smallest blobs), for the device to compare itself.
        if let Some(t) = &to && self.refs(user, t).is_some() {
            let old = q.from.as_ref().map(|f| self.closure(user, f).0).unwrap_or_default();
            let (new, _) = self.closure(user, t);
            let mut fresh: Vec<(Sha, Kind, Vec<u8>)> = new.into_iter().filter(|s| !old.contains(s)).filter_map(|s| {
                let (k, b) = self.objects.get(&(user.to_string(), s.clone()))?;
                Some((s, *k, b.clone()))
            }).collect();
            fresh.sort_by_key(|(s, k, b)| (*k == Kind::Blob, b.len(), s != t, s.clone()));
            let budget = q.budget.unwrap_or(api::MAX_INLINE_BYTES).min(api::MAX_INLINE_BYTES);
            let (mut size, mut blobs) = (0u64, 0);
            fresh.retain(|(_, k, b)| {
                if *k != Kind::Blob { return true }
                if blobs == 32 || size + b.len() as u64 > budget { return false }
                size += b.len() as u64;
                blobs += 1;
                true
            });
            let objs: Vec<(&str, Kind, &[u8])> = fresh.iter().map(|(s, k, b)| (s.as_str(), *k, b.as_slice())).collect();
            return Ok(Response { status: 200, headers: vec![], body: api::encode_framed(&Changes { head, to, changes: None }, &objs) })
        }
        let tree_of = |c: &Option<Sha>| -> Option<Option<Sha>> {
            match c { None => Some(None), Some(c) => self.get(user, c, Kind::Commit).and_then(|b| Commit::decode(&b).ok()).map(|c| Some(c.tree)) }
        };
        let fetch = |s: &str| -> Result<Vec<Item>> { object::decode_tree(&self.get(user, s, Kind::Tree).ok_or_else(|| Error::NotFound(s.into()))?) };
        let list = if q.from == to { Some(vec![]) } else {
            match (tree_of(&q.from), tree_of(&to)) {
                (Some(a), Some(b)) => {
                    let mut d = vec![];
                    object::diff(a.as_deref(), b.as_deref(), "", &fetch, &mut d).ok().map(|_| d.into_iter().map(|(path, x, y)| ChangedFile {
                        path, before: x.map(|i| i.sha), size: y.as_ref().and_then(|i| i.size).unwrap_or(0), chunks: y.as_ref().and_then(|i| i.chunks.clone()), sha: y.map(|i| i.sha),
                    }).collect::<Vec<_>>())
                }
                _ => None,
            }
        };
        let budget = q.budget.unwrap_or(api::MAX_INLINE_BYTES).min(api::MAX_INLINE_BYTES);
        let mut want: Vec<(Sha, u64)> = list.iter().flatten().filter(|f| f.chunks.is_none() && f.size <= budget).filter_map(|f| f.sha.clone().map(|s| (s, f.size))).collect();
        want.sort_by_key(|w| w.1);
        want.dedup();
        // `to`'s commit and the trees it adds over `from`, then contents.
        let mut out: Vec<(Sha, Kind, Vec<u8>)> = vec![];
        if list.is_some() && let Some(t) = &to && let Some(cb) = self.get(user, t, Kind::Commit) {
            let (a, b) = (tree_of(&q.from).flatten(), Commit::decode(&cb).map(|c| c.tree).ok());
            out.push((t.clone(), Kind::Commit, cb));
            let mut need = vec![];
            if let Some(b) = b && object::introduced(&b, a.as_deref(), &fetch, &mut need).is_ok() {
                for (s, k) in need { if k == Kind::Tree && let Some(tb) = self.get(user, &s, k) { out.push((s, k, tb)) } }
            }
        }
        let mut size = 0;
        for (s, n) in want.into_iter().take(32) {
            if size + n > budget { break }
            let Some(b) = self.get(user, &s, Kind::Blob) else { continue };
            size += b.len() as u64;
            out.push((s, Kind::Blob, b));
        }
        let objs: Vec<(&str, Kind, &[u8])> = out.iter().map(|(s, k, b)| (s.as_str(), *k, b.as_slice())).collect();
        Ok(Response { status: 200, headers: vec![], body: api::encode_framed(&Changes { head, to, changes: list }, &objs) })
    }

    fn in_library(&mut self, req: &Request, user: &str, id: &str, rest: &[&str], query: &str) -> Answer {
        let head = |l: &Lib| Head { commit: l.head.clone(), seq: l.seq };
        match (req.method.as_str(), rest) {
            ("GET", []) => ok(&self.library(id)),
            ("PATCH", []) => {
                let b: RenameLibrary = body(req)?;
                let l = self.libraries.get_mut(id).unwrap();
                if l.enc.is_some() { l.meta = b.meta } else { l.name = b.name }
                ok(&self.library(id))
            }
            ("POST", ["encrypt"]) => {
                let b: api::EncryptLibrary = body(req)?;
                let l = &self.libraries[id];
                if l.enc.is_some() { return Err((400, "bad_request", "encrypted already".into())) }
                if l.head != b.expect { return Err((409, "head_moved", serde_json::to_string(&head(l)).unwrap())) }
                for c in &b.commits {
                    if !self.get(user, c, Kind::Commit).is_some_and(|x| x.starts_with(e2ee::keys::MAGIC)) { return Err((400, "bad_object", "not an encrypted commit".into())) }
                    let (_, missing) = self.closure(user, c);
                    if !missing.is_empty() { return Err((409, "missing_objects", missing.join(","))) }
                }
                let m = self.library_keys.entry(id.to_string()).or_default();
                for k in b.keys { m.entry(k.epoch).or_insert(k.sealed); }
                let l = self.libraries.get_mut(id).unwrap();
                let t = super::client::now();
                l.log = b.commits.iter().enumerate().map(|(i, c)| LogEntry { seq: l.seq + 1 + i as u64, commit: c.clone(), parent: None, time: t, device_name: String::new(), message: String::new() }).collect();
                l.seq += b.commits.len() as u64;
                l.head = b.commits.last().cloned();
                l.enc = Some(api::ENC_E2EE.into());
                l.meta = Some(b.meta);
                l.name = String::new();
                ok(&head(l))
            }
            ("GET", ["keys"]) => ok(&self.keys_of(id)),
            ("PUT", ["keys"]) => {
                let b: api::LibraryKeys = body(req)?;
                let m = self.library_keys.entry(id.to_string()).or_default();
                for k in b.keys { m.entry(k.epoch).or_insert(k.sealed); }
                ok(&self.keys_of(id))
            }
            ("DELETE", []) => { self.libraries.get_mut(id).unwrap().deleted = true; ok(&serde_json::json!({})) }
            ("GET", ["head"]) => ok(&head(&self.libraries[id])),
            ("POST", ["head"]) => { let b: MoveHead = body(req)?; self.move_head(user, id, b.expect, b.commit) }
            ("POST", ["commit"]) if !self.legacy => {
                let (p, objs): (Push, _) = api::decode_framed(req.body.as_deref().unwrap_or(b"")).map_err(|e| (400, "bad_request", e.to_string()))?;
                self.store(user, objs)?;
                self.move_head(user, id, p.expect, p.commit)
            }
            ("POST", ["changes"]) if !self.legacy => { let q: ChangesFrom = body(req)?; self.changes(user, id, q) }
            ("GET", ["log"]) => {
                let q: HashMap<&str, &str> = query.split('&').filter_map(|kv| kv.split_once('=')).collect();
                let before: u64 = q.get("before").and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
                let limit: usize = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(100);
                let l = &self.libraries[id];
                ok(&Log { commits: l.log.iter().rev().filter(|e| e.seq < before).take(limit).cloned().collect() })
            }
            (m, _) => Err((404, "not_found", format!("no route {m} {}", rest.join("/")))),
        }
    }
}
