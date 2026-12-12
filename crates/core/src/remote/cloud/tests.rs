use super::api::{self, Head};
use super::object::{self, Chunks, Commit, Item, Kind, Node};
use super::*;
use crate::remote::engine::{self, Dir, Folder, KeepBoth, Options, State};
use crate::remote::{Error, SyncRemote, blob_sha};
use crate::vfs;
use std::collections::BTreeMap;
use std::sync::Arc;

const SHARED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cloud/shared");

// ------------------------------------------------------------ the contract with cloud/shared

#[test]
fn limits_match_the_shared_protocol() {
    let p: serde_json::Value = serde_json::from_slice(&std::fs::read(format!("{SHARED}/protocol.json")).unwrap()).unwrap();
    let n = |k: &str| p[k].as_u64().unwrap_or_else(|| panic!("{k}"));
    assert_eq!(n("protocol"), api::PROTOCOL as u64);
    assert_eq!(n("object_version"), object::OBJECT_VERSION as u64);
    assert_eq!(n("format"), api::FORMAT as u64);
    assert_eq!(n("chunk_threshold"), object::CHUNK_THRESHOLD);
    assert_eq!(n("chunk_size"), object::CHUNK_SIZE);
    assert_eq!(n("max_request_bytes"), api::MAX_REQUEST_BYTES);
    assert_eq!(n("max_file_bytes"), api::MAX_FILE_BYTES);
    assert_eq!(n("quota_bytes"), api::QUOTA_BYTES);
    assert_eq!(n("max_files_per_library"), api::MAX_FILES_PER_LIBRARY);
    assert_eq!(n("max_shas_per_request"), api::MAX_SHAS_PER_REQUEST as u64);
    assert_eq!(n("max_batch_bytes"), api::MAX_BATCH_BYTES);
    assert_eq!(n("max_upload_objects"), api::MAX_UPLOAD_OBJECTS as u64);
    assert_eq!(n("max_inline_bytes"), api::MAX_INLINE_BYTES);
    assert_eq!(n("requests_per_minute"), api::REQUESTS_PER_MINUTE as u64);
    assert_eq!(n("upload_bytes_per_hour"), api::UPLOAD_BYTES_PER_HOUR);
    assert_eq!(n("commits_per_window"), api::COMMITS_PER_WINDOW as u64);
    assert_eq!(n("commit_window_seconds"), api::COMMIT_WINDOW_SECONDS as u64);
    assert_eq!(n("auth_per_ip_per_minute"), api::AUTH_PER_IP_PER_MINUTE as u64);
    let errors: BTreeMap<String, u16> = serde_json::from_value(p["errors"].clone()).unwrap();
    assert_eq!(errors, api::ERRORS.iter().map(|(c, s)| (c.to_string(), *s)).collect());
    let headers: BTreeMap<String, String> = serde_json::from_value(p["headers"].clone()).unwrap();
    assert_eq!(headers["protocol"], api::H_PROTOCOL);
    assert_eq!(headers["app"], api::H_APP);
    assert_eq!(headers["object"], api::H_OBJECT);
}

/// The objects of `vectors.json`, which `cloud/shared` hashes and encodes too.
fn vector_objects() -> Vec<(&'static str, Kind, Vec<u8>)> {
    let tree = object::encode_tree(&[
        Item::file("周报.xml", blob_sha("<doc/>".as_bytes()), 6, None),
        Item::dir(".assets", object::object_sha(Kind::Tree, b"[]")),
        Item::file("big.bin", blob_sha(b"x"), 40 << 20, Some(object::object_sha(Kind::Chunks, b"{}"))),
        Item::file("a \"q\"\n.md", blob_sha(b""), 0, None),
    ]);
    let commit = Commit {
        v: 1, tree: object::object_sha(Kind::Tree, &tree), parent: None, device: "d1".into(), device_name: "Mac \u{1f600}".into(),
        time: 1764000000000, message: "周报 (Mac)".into(), enc: "none".into(), format: 6, app: "0.2.1/macos".into(),
    };
    let chunks = Chunks { size: 3, sha: blob_sha(b"abc"), chunks: vec![blob_sha(b"ab"), blob_sha(b"c")] };
    vec![("blob", Kind::Blob, "中文\n".as_bytes().to_vec()), ("tree", Kind::Tree, tree), ("commit", Kind::Commit, commit.encode()), ("chunks", Kind::Chunks, chunks.encode())]
}

/// `QUIET_WRITE_VECTORS=1` writes the file anew (after a deliberate change to the format).
#[test]
fn objects_match_the_shared_vectors() {
    let path = format!("{SHARED}/vectors.json");
    let got: serde_json::Map<String, serde_json::Value> = vector_objects().into_iter().map(|(name, kind, bytes)| {
        (name.to_string(), serde_json::json!({ "kind": kind.name(), "text": String::from_utf8(bytes.clone()).unwrap(), "sha": object::object_sha(kind, &bytes) }))
    }).collect();
    let mut got = serde_json::Value::Object(got);
    // `/commit`'s body (and `/changes`' answer): a line of JSON, then the batch framing.
    let blob = "中文\n".as_bytes();
    let framed = api::encode_framed(&api::Push { expect: None, commit: object::object_sha(Kind::Commit, &vector_objects()[2].2) }, &[(&blob_sha(blob), Kind::Blob, blob)]);
    got["push"] = serde_json::json!({ "text": String::from_utf8(framed).unwrap() });
    if std::env::var_os("QUIET_WRITE_VECTORS").is_some() { std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap() }
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v, got);
}

// ------------------------------------------------------------ objects

#[test]
fn ids_are_gits() {
    assert_eq!(object::object_sha(Kind::Blob, b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a");
    assert_eq!(object::object_sha(Kind::Blob, b"x"), blob_sha(b"x"));
    assert!(object::is_sha(&blob_sha(b"")) && !object::is_sha("ABC") && !object::is_sha(&"g".repeat(40)));
}

#[test]
fn trees_are_sorted_and_checked() {
    let a = object::encode_tree(&[Item::file("b", blob_sha(b"b"), 1, None), Item::file("a", blob_sha(b"a"), 1, None)]);
    let b = object::encode_tree(&[Item::file("a", blob_sha(b"a"), 1, None), Item::file("b", blob_sha(b"b"), 1, None)]);
    assert_eq!(a, b);
    assert_eq!(object::decode_tree(&a).unwrap()[0].name, "a");
    for bad in [
        r#"[{"name":"b","kind":"file","sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391","size":0},{"name":"a","kind":"file","sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391","size":0}]"#,
        r#"[{"name":"a/b","kind":"file","sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391","size":0}]"#,
        r#"[{"name":"..","kind":"dir","sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"}]"#,
        r#"[{"name":"a","kind":"file","sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"}]"#,
        r#"[{"name":"a","kind":"dir","sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391","size":1}]"#,
        r#"[{"name":"a","kind":"file","sha":"nope","size":1}]"#,
    ] { assert!(object::decode_tree(bad.as_bytes()).is_err(), "{bad}") }
}

#[test]
fn big_files_are_chunked() {
    let small = vec![7u8; object::CHUNK_THRESHOLD as usize];
    let (it, objs) = object::file_objects("s", &small);
    assert!(it.chunks.is_none() && objs.len() == 1 && objs[0].0 == blob_sha(&small));
    let big: Vec<u8> = (0..object::CHUNK_THRESHOLD as usize + 5).map(|i| (i % 251) as u8).collect();
    let (it, objs) = object::file_objects("b", &big);
    assert_eq!(it.sha, blob_sha(&big));
    assert_eq!(it.size, Some(big.len() as u64));
    let list = Chunks::decode(&objs.last().unwrap().2).unwrap();
    assert_eq!(it.chunks.as_deref(), Some(objs.last().unwrap().0.as_str()));
    assert_eq!(list.chunks.len(), 5);
    let joined: Vec<u8> = objs[..5].iter().flat_map(|(_, _, b)| b.iter().copied()).collect();
    assert_eq!(joined, big);
}

/// Trees in memory, for the editing and comparing functions.
#[derive(Default)]
struct Trees(std::cell::RefCell<BTreeMap<String, Vec<u8>>>);
impl Trees {
    fn fetch(&self, s: &str) -> crate::remote::Result<Vec<Item>> { object::decode_tree(self.0.borrow().get(s).ok_or(Error::NotFound(s.into()))?) }
    fn build(&self, base: Option<&str>, edits: &[(&str, Option<&str>)]) -> String {
        let f = |s: &str| self.fetch(s);
        let mut n = Node::open(base, &f).unwrap();
        for (p, c) in edits { n.set(p, c.map(|c| Item::file("", blob_sha(c.as_bytes()), c.len() as u64, None)), &f).unwrap() }
        let mut out = vec![];
        let root = n.write(&mut out);
        self.0.borrow_mut().extend(out);
        root
    }
    fn files(&self, root: &str) -> Vec<String> {
        let mut out = vec![];
        object::walk(root, "", &|s| self.fetch(s), &mut out).unwrap();
        out.into_iter().map(|(p, _)| p).collect()
    }
}

#[test]
fn trees_edit_along_changed_paths() {
    let t = Trees::default();
    let r1 = t.build(None, &[("a/b/c.xml", Some("1")), ("a/d.xml", Some("2")), ("e.md", Some("3"))]);
    assert_eq!(t.files(&r1), ["a/b/c.xml", "a/d.xml", "e.md"]);
    let before = t.0.borrow().len();
    let r2 = t.build(Some(&r1), &[("a/d.xml", Some("2b"))]);
    // The root and `a` are new; `a/b` is untouched.
    assert_eq!(t.0.borrow().len(), before + 2);
    let mut d = vec![];
    object::diff(Some(&r1), Some(&r2), "", &|s| t.fetch(s), &mut d).unwrap();
    assert_eq!(d.iter().map(|(p, x, y)| (p.as_str(), x.is_some(), y.is_some())).collect::<Vec<_>>(), [("a/d.xml", true, true)]);
    // Removing the last file of a directory removes it; a file can take a directory's place.
    let r3 = t.build(Some(&r2), &[("a/b/c.xml", None), ("x/y.md", Some("4")), ("e.md/f.md", Some("5")), ("nope/z", None)]);
    assert_eq!(t.files(&r3), ["a/d.xml", "e.md/f.md", "x/y.md"]);
    let mut d = vec![];
    object::diff(Some(&r2), Some(&r3), "", &|s| t.fetch(s), &mut d).unwrap();
    let mut got: Vec<_> = d.iter().map(|(p, x, y)| (p.as_str(), x.is_some(), y.is_some())).collect();
    got.sort();
    assert_eq!(got, [("a/b/c.xml", true, false), ("e.md", true, false), ("e.md/f.md", false, true), ("x/y.md", false, true)]);
    // What r3 adds over r2: the new trees and the new files' blobs, not a/b.
    let mut need = vec![];
    object::introduced(&r3, Some(&r2), &|s| t.fetch(s), &mut need).unwrap();
    let blobs: Vec<_> = need.iter().filter(|(_, k)| *k == Kind::Blob).map(|(s, _)| s.clone()).collect();
    assert_eq!(blobs.len(), 2);
    assert!(blobs.contains(&blob_sha(b"4")) && blobs.contains(&blob_sha(b"5")));
    assert_eq!(need.iter().filter(|(_, k)| *k == Kind::Tree).count(), 4); // root, e.md, x, a
}

// ------------------------------------------------------------ the client against the fake service

fn device(cloud: &Arc<FakeCloud>, token: &str, lib: &str, name: &str) -> QuietCloud {
    let s = Session { base: "https://api.test".into(), token: token.into(), device_id: format!("dev-{name}"), device_name: name.into(), app: "0.0.0/test".into() };
    QuietCloud::new(cloud.clone(), s, lib)
}

fn setup() -> (Arc<FakeCloud>, String, String) {
    let cloud = Arc::new(FakeCloud::new());
    let token = cloud.sign_in("a@example.com");
    let lib = cloud.create_library(&token, "Quiet.md");
    (cloud, token, lib)
}

fn change(p: &str, c: Option<&str>) -> (String, Option<Vec<u8>>) { (p.into(), c.map(|c| c.as_bytes().to_vec())) }

#[test]
fn commits_go_up_and_come_back() {
    let (cloud, token, lib) = setup();
    let a = device(&cloud, &token, &lib, "Mac");
    assert_eq!(a.head("main").unwrap(), None);
    let c1 = a.commit("main", None, &[change("周报.xml", Some("<a/>")), change("d/x.md", Some("x"))], "m1").unwrap();
    assert_eq!(a.head("main").unwrap().as_deref(), Some(c1.as_str()));
    let b = device(&cloud, &token, &lib, "PC");
    let snap = b.snapshot(&c1).unwrap();
    assert_eq!(snap, [("d/x.md".into(), b"x".to_vec()), ("周报.xml".into(), b"<a/>".to_vec())]);
    let c2 = b.commit("main", Some(&c1), &[change("d/x.md", None), change("新.md", Some("n"))], "m2").unwrap();
    let ch = a.changed(&c1, &c2).unwrap();
    let mut got: Vec<_> = ch.iter().map(|c| (c.path.as_str(), c.status)).collect();
    got.sort_by_key(|g| g.0);
    use crate::remote::Status;
    assert_eq!(got, [("d/x.md", Status::Removed), ("新.md", Status::Added)]);
    assert_eq!(a.blob(&blob_sha(b"n")).unwrap(), b"n");
    // From a stale parent: refused, the head unchanged.
    assert_eq!(a.commit("main", Some(&c1), &[change("z.md", Some("z"))], "stale"), Err(Error::Rejected));
    assert_eq!(a.head("main").unwrap().as_deref(), Some(c2.as_str()));
    // A small push is one request, without asking what the service has (resending a blob it has is harmless).
    let n = cloud.requests().len();
    a.commit("main", Some(&c2), &[change("周报.xml", Some("<a/>")), change("t.md", Some("x"))], "same blobs").unwrap();
    assert_eq!(paths(&cloud.requests()[n..]), [format!("/v1/libraries/{lib}/commit")]);
}

fn paths(r: &[(String, String)]) -> Vec<String> { r.iter().map(|(_, p)| p.clone()).collect() }

/// An edit goes up in one request and comes down in one: the head asked
/// together with the changes, the small contents inline.
#[test]
fn an_edit_is_one_request_each_way() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    for i in 0..10 { a.write(&format!("d/{i}.md"), &format!("v0 {i}")); }
    a.sync().unwrap();
    b.sync().unwrap();
    a.write("d/3.md", "v1");
    let n = cloud.requests().len();
    a.sync_assuming().unwrap();
    assert_eq!(paths(&cloud.requests()[n..]), [format!("/v1/libraries/{lib}/commit")]);
    let n = cloud.requests().len();
    assert_eq!(b.sync_since().unwrap().downloaded, ["d/3.md"]);
    assert_eq!(paths(&cloud.requests()[n..]), [format!("/v1/libraries/{lib}/changes")]);
    assert_eq!(b.files(), a.files());
    // Nothing new: still one request.
    let n = cloud.requests().len();
    b.sync_since().unwrap();
    assert_eq!(cloud.requests().len() - n, 1);
    // Assumed wrong (B moved the head meanwhile): refused with the head, which the retry uses; nothing lost.
    b.write("d/4.md", "from b");
    b.sync_since().unwrap();
    a.write("d/5.md", "from a");
    let n = cloud.requests().len();
    a.sync_assuming().unwrap();
    let got = paths(&cloud.requests()[n..]);
    assert_eq!(got, [format!("/v1/libraries/{lib}/commit"), format!("/v1/libraries/{lib}/changes"), format!("/v1/libraries/{lib}/commit")]);
    b.sync_since().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files()["d/4.md"], "from b");
}

#[test]
fn an_older_service_gets_the_separate_requests() {
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_legacy(true);
    let token = cloud.sign_in("old@example.com");
    // Its own address, so the other tests' service isn't taken for an old one.
    let dev = |name: &str| {
        let s = Session { base: "https://old.test".into(), token: token.clone(), device_id: format!("dev-{name}"), device_name: name.into(), app: "0.0.0/test".into() };
        QuietCloud::new(cloud.clone(), s, &cloud.create_library(&token, name))
    };
    let a = dev("Mac");
    let c1 = a.commit("main", None, &[change("x.md", Some("1"))], "m").unwrap();
    let c2 = a.commit("main", Some(&c1), &[change("x.md", Some("2"))], "m").unwrap();
    assert_eq!(a.head_since(Some(&c1)).unwrap().as_deref(), Some(c2.as_str()));
    assert_eq!(a.changed(&c1, &c2).unwrap()[0].sha.as_deref(), Some(blob_sha(b"2").as_str()));
    let r = paths(&cloud.requests());
    // Asked once, then not again at that address.
    assert_eq!(r.iter().filter(|p| p.ends_with("/commit") || p.ends_with("/changes")).count(), 1, "{r:#?}");
    assert!(r.iter().any(|p| p.ends_with("/objects/upload")) && r.iter().any(|p| p.ends_with("/head")));
    // `/changes` too, at another.
    let s = Session { base: "https://old2.test".into(), token: token.clone(), device_id: "dev-PC".into(), device_name: "PC".into(), app: "0.0.0/test".into() };
    let b = QuietCloud::new(cloud.clone(), s, a.library());
    assert_eq!(b.changed(&c1, &c2).unwrap()[0].sha.as_deref(), Some(blob_sha(b"2").as_str()));
    assert_eq!(b.head_since(Some(&c1)).unwrap().as_deref(), Some(c2.as_str()));
    let r = paths(&cloud.requests());
    assert_eq!(r.iter().filter(|p| p.ends_with("/changes")).count(), 1, "{r:#?}");
}

#[test]
fn big_pushes_upload_whats_missing_and_move_the_head_with_the_last_part() {
    let (cloud, token, lib) = setup();
    let a = device(&cloud, &token, &lib, "Mac");
    let files: Vec<_> = (0..60).map(|i| change(&format!("f{i}.md"), Some(&format!("{i}")))).collect();
    let c = a.commit("main", None, &files, "many").unwrap();
    let r = paths(&cloud.requests());
    assert_eq!(r, ["/v1/objects/missing".to_string(), "/v1/objects/upload".into(), format!("/v1/libraries/{lib}/commit")]);
    let b = device(&cloud, &token, &lib, "PC");
    assert_eq!(b.snapshot(&c).unwrap().len(), 60);
}

#[test]
fn changes_bring_chunked_files_and_leave_unknown_commits_to_the_device() {
    let (cloud, token, lib) = setup();
    let a = device(&cloud, &token, &lib, "Mac");
    let c1 = a.commit("main", None, &[change("x.md", Some("x"))], "m").unwrap();
    let big: Vec<u8> = (0..object::CHUNK_THRESHOLD as usize + 1).map(|i| (i % 249) as u8).collect();
    let c2 = a.commit("main", Some(&c1), &[("视频.mov".into(), Some(big.clone())), change("y.md", Some("y"))], "big").unwrap();
    let b = device(&cloud, &token, &lib, "PC");
    let ch = b.changed(&c1, &c2).unwrap();
    assert_eq!(ch.len(), 2);
    let n = cloud.requests().len();
    // The small one came along; the chunked one is fetched by its chunks, without walking the trees.
    assert_eq!(b.blob(&blob_sha(b"y")).unwrap(), b"y");
    assert_eq!(cloud.requests().len(), n);
    assert_eq!(b.blob(&blob_sha(&big)).unwrap(), big);
    assert!(cloud.requests()[n..].iter().all(|(_, p)| p.starts_with("/v1/objects/")));
    // A commit the service doesn't have: compared here, which finds it gone.
    assert!(matches!(b.changed(&blob_sha(b"no such commit"), &c2), Err(Error::NotFound(_))));
}

#[test]
fn big_files_go_up_in_chunks() {
    let (cloud, token, lib) = setup();
    let a = device(&cloud, &token, &lib, "Mac");
    let big: Vec<u8> = (0..object::CHUNK_THRESHOLD as usize + 1).map(|i| (i % 253) as u8).collect();
    let c = a.commit("main", None, &[("视频.mov".into(), Some(big.clone()))], "big").unwrap();
    let b = device(&cloud, &token, &lib, "PC");
    assert_eq!(b.tree(&c).unwrap()[0].sha, blob_sha(&big));
    assert_eq!(b.blob(&blob_sha(&big)).unwrap(), big);
    assert_eq!(b.snapshot(&c).unwrap()[0].1, big);
}

#[test]
fn the_service_holds_its_rules() {
    let (cloud, token, lib) = setup();
    let a = device(&cloud, &token, &lib, "Mac");
    // Another account sees neither the library nor its objects.
    let other = cloud.sign_in("b@example.com");
    let c = a.commit("main", None, &[change("x.md", Some("secret"))], "m").unwrap();
    let b = device(&cloud, &other, &lib, "Eve");
    assert!(matches!(b.head("main"), Err(Error::NotFound(_))));
    assert!(matches!(b.blob(&blob_sha(b"secret")), Err(Error::NotFound(_))));
    // A bad token, a full account, an old protocol, a rate limit, no network.
    assert!(matches!(device(&cloud, "nope", &lib, "x").head("main"), Err(Error::Auth(_))));
    cloud.set_quota(cloud.used(&token) + 10);
    assert!(matches!(a.commit("main", Some(&c), &[change("y.md", Some(&"y".repeat(100)))], "m"), Err(Error::Quota(_))));
    assert_eq!(a.head("main").unwrap().as_deref(), Some(c.as_str()));
    cloud.set_quota(api::QUOTA_BYTES);
    cloud.fail_next("upgrade_required");
    assert_eq!(a.head("main"), Err(Error::Upgrade));
    cloud.fail_next("rate_limited");
    assert!(matches!(a.head("main"), Err(Error::RateLimited { reset: Some(_) })));
    cloud.set_offline(true);
    assert!(matches!(a.head("main"), Err(Error::Offline(_))));
    cloud.set_offline(false);
    // A head can't move to a commit whose objects aren't there.
    let fake_commit = Commit { v: 1, tree: blob_sha(b"no such tree"), parent: Some(c.clone()), device: "d".into(), device_name: "d".into(), time: 0, message: String::new(), enc: "none".into(), format: 6, app: String::new() };
    let bytes = fake_commit.encode();
    let sha = object::object_sha(Kind::Commit, &bytes);
    let send = |method: &str, path: &str, body: Vec<u8>, kind: Option<&str>| {
        let mut headers = vec![("Authorization".into(), format!("Bearer {token}")), ("Quiet-Protocol".into(), "1".into())];
        if let Some(k) = kind { headers.push(("Quiet-Object".into(), k.into())) }
        crate::remote::Http::send(&*cloud, crate::remote::Request { method: method.into(), url: format!("https://api.test{path}"), headers, body: Some(body) }).unwrap()
    };
    assert_eq!(send("PUT", &format!("/v1/objects/{sha}"), bytes.clone(), Some("commit")).status, 200);
    assert_eq!(send("PUT", &format!("/v1/objects/{}", blob_sha(b"x")), b"not x".to_vec(), Some("blob")).status, 400);
    let r = send("POST", &format!("/v1/libraries/{lib}/head"), serde_json::to_vec(&api::MoveHead { expect: Some(c.clone()), commit: sha }).unwrap(), None);
    assert_eq!(r.status, 409);
    assert!(String::from_utf8_lossy(&r.body).contains("missing_objects"));
    let h: Head = a.head_seq().unwrap();
    assert_eq!((h.commit.as_deref(), h.seq), (Some(c.as_str()), 1));
}

// ------------------------------------------------------------ two devices through the engine

struct Dev { root: vfs::TestDir, state: vfs::TestDir, remote: QuietCloud }

/// The live feed brings a head with its changes (`?caps=changes`): the pull it
/// sets off makes no request; a stale or other library's one is left alone.
#[test]
fn a_head_fed_with_its_changes_pulls_without_a_request() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    a.write("d/1.md", "one");
    a.sync().unwrap();
    b.sync().unwrap();
    let from = State::load(&b.state).unwrap().commit;
    a.write("d/1.md", "two");
    a.write("new.md", "n");
    a.sync_assuming().unwrap();
    // What the service would send on the feed: `/changes` from the head's parent, with `from`.
    let q = serde_json::to_vec(&api::ChangesFrom { from: from.clone(), to: None, budget: None }).unwrap();
    let r = crate::remote::Http::send(&*cloud, crate::remote::Request { method: "POST".into(), url: format!("https://api.test/v1/libraries/{lib}/changes"), headers: vec![("Authorization".into(), format!("Bearer {token}")), (api::H_PROTOCOL.into(), api::PROTOCOL.to_string())], body: Some(q) }).unwrap();
    let (c, objs): (api::Changes, Vec<(String, Kind, Vec<u8>)>) = api::decode_framed(&r.body).unwrap();
    let objs: Vec<(&str, Kind, &[u8])> = objs.iter().map(|(s, k, b)| (s.as_str(), *k, b.as_slice())).collect();
    let body = api::encode_framed(&api::Fed { from: from.clone(), changes: c.clone() }, &objs);
    // Another library's, and one from elsewhere in the history, aren't taken.
    super::client::fed("https://api.test", "another", &body).unwrap();
    let wrong = api::encode_framed(&api::Fed { from: Some("0".repeat(40)), changes: c.clone() }, &objs);
    super::client::fed("https://api.test", &lib, &wrong).unwrap();
    assert_eq!(super::client::fed("https://api.test", &lib, &body).unwrap(), c.head);
    let n = cloud.requests().len();
    let mut got = b.sync_since().unwrap().downloaded;
    got.sort();
    assert_eq!(got, ["d/1.md", "new.md"]);
    assert!(cloud.requests()[n..].is_empty(), "{:?}", &cloud.requests()[n..]);
    assert_eq!(b.files(), a.files());
    // Taken once: the next pull asks again.
    let n = cloud.requests().len();
    b.sync_since().unwrap();
    assert_eq!(paths(&cloud.requests()[n..]), [format!("/v1/libraries/{lib}/changes")]);
}

fn temp(what: &str) -> vfs::TestDir { vfs::TestDir::new(&format!("quiet-cloud-{what}")) }

impl Dev {
    fn new(cloud: &Arc<FakeCloud>, token: &str, lib: &str, name: &str) -> Dev { Dev { root: temp(name), state: temp(&format!("{name}-state")), remote: device(cloud, token, lib, name) } }
    fn write(&self, p: &str, s: &str) { Dir(self.root.to_path_buf()).write(p, s.as_bytes()).unwrap() }
    fn files(&self) -> BTreeMap<String, String> {
        let f = Dir(self.root.to_path_buf());
        f.list().unwrap().into_iter().filter(|l| engine::marked_folder(&l.path).is_none()).map(|l| (l.path.clone(), String::from_utf8(f.read(&l.path).unwrap()).unwrap())).collect()
    }
    /// A sync as the app makes it after an edit: the head taken to be where it was.
    fn sync_assuming(&self) -> crate::remote::Result<engine::Outcome> {
        self.remote.prime_head(State::load(&self.state).unwrap().commit);
        self.sync()
    }
    /// A sync as the app makes it otherwise: the head asked with the changes since the last.
    fn sync_since(&self) -> crate::remote::Result<engine::Outcome> {
        let h = self.remote.head_since(State::load(&self.state).unwrap().commit.as_deref())?;
        self.remote.prime_head(h);
        self.sync()
    }
    fn sync(&self) -> crate::remote::Result<engine::Outcome> {
        if !self.state.join("github.json").exists() { State::new("", "main").save(&self.state).unwrap() }
        let copy = |p: &str| format!("{p}.conflict");
        let msg = |paths: &[String]| engine::titles(paths).join(", ");
        let mut o = Options::new(&copy, &msg);
        o.merger = &KeepBoth;
        o.first = engine::First::Merge;
        engine::sync(&Dir(self.root.to_path_buf()), &self.remote, &self.state, &o)
    }
}

#[test]
fn two_devices_sync_through_the_cloud() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    a.write("周报.md", "a1");
    a.write("项目/计划.md", "p1");
    assert_eq!(a.sync().unwrap().uploaded, ["周报.md", "项目/计划.md"]);
    assert_eq!(b.sync().unwrap().downloaded, ["周报.md", "项目/计划.md"]);
    assert_eq!(a.files(), b.files());
    // Both edit different files; one removes.
    a.write("周报.md", "a2");
    b.write("新.md", "n");
    vfs::remove_file(b.root.join("项目/计划.md")).unwrap();
    a.sync().unwrap();
    let out = b.sync().unwrap();
    assert_eq!(out.downloaded, ["周报.md"]);
    // 项目 is left empty on PC, and stays a folder (engine::FOLDER_MARK): on the Mac too.
    assert_eq!(out.uploaded, ["新.md", "项目/.quiet-folder", "项目/计划.md"]);
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().keys().collect::<Vec<_>>(), ["周报.md", "新.md"]);
    assert!(a.root.join("项目").is_dir());
    // The same file on both: theirs kept as a copy (KeepBoth), nothing lost.
    a.write("周报.md", "mine");
    b.write("周报.md", "yours");
    a.sync().unwrap();
    let out = b.sync().unwrap();
    assert_eq!(out.conflicts.len(), 1);
    a.sync().unwrap();
    let f = a.files();
    assert_eq!(f["周报.md"], "yours");
    assert_eq!(f.get("周报.md.conflict"), None); // the copy stays on the device that found it
    assert_eq!(b.files()["周报.md.conflict"], "mine");
}

#[test]
fn another_device_moving_first_is_merged_and_retried() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    a.write("x.md", "x");
    a.sync().unwrap();
    b.sync().unwrap();
    b.write("from-b.md", "b");
    a.write("from-a.md", "a");
    // B's sync lands while A is about to move the head.
    let (c2, t2, l2) = (cloud.clone(), token.clone(), lib.clone());
    let b_root = b.root.to_path_buf();
    let b_state = b.state.to_path_buf();
    cloud.before_next_move(move || {
        let b = Dev { root: vfs::TestDir::alias(b_root), state: vfs::TestDir::alias(b_state), remote: device(&c2, &t2, &l2, "PC") };
        b.sync().unwrap();
    });
    let out = a.sync().unwrap();
    assert_eq!(out.downloaded, ["from-b.md"]);
    b.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().len(), 3);
    let log: api::Log = serde_json::from_slice(&crate::remote::Http::send(&*cloud, crate::remote::Request {
        method: "GET".into(), url: format!("https://api.test/v1/libraries/{lib}/log"),
        headers: vec![("Authorization".into(), format!("Bearer {token}")), ("Quiet-Protocol".into(), "1".into())], body: None,
    }).unwrap().body).unwrap();
    assert_eq!(log.commits.len(), 3);
    assert_eq!(log.commits[0].device_name, "Mac");
}

#[test]
fn offline_edits_go_up_later() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    a.write("x.md", "x");
    a.sync().unwrap();
    cloud.set_offline(true);
    a.write("x.md", "offline edit");
    assert!(matches!(a.sync(), Err(Error::Offline(_))));
    cloud.set_offline(false);
    a.sync().unwrap();
    b.sync().unwrap();
    assert_eq!(b.files()["x.md"], "offline edit");
}

// ------------------------------------------------------------ status and conflict records

#[test]
fn status_and_records_round_trip() {
    use status::*;
    let s = CloudStatus {
        account: AccountState::SignedIn { email: "a@example.com".into(), name: "A".into(), picture: None },
        usage: Some(api::Usage { current: 1, history: 2, quota: 3, pending: 1 }),
        folders: vec![
            FolderSync { key: "k1".into(), name: "Quiet.md".into(), library: Some("lib1".into()), state: SyncState::Syncing { phase: Phase::FirstUpload, done: 3, total: 9, bytes: None }, conflicts: 0 },
            FolderSync { key: "k2".into(), name: "工作".into(), library: Some("lib2".into()), state: SyncState::Attention(Reason::TooLarge { files: vec![("a.mov".into(), 2 << 30)] }), conflicts: 1 },
            FolderSync { key: "k3".into(), name: "x".into(), library: None, state: SyncState::Off, conflicts: 0 },
        ],
        elsewhere: vec![],
        paired: [("k3".to_string(), "lib4".to_string())].into(),
        pending: [("k2".to_string(), vec![conflict::Pending { record: "r.json".into(), path: "周报.xml".into(), device: "iPad".into(), time: 7, places: 2, reverse: false, outside: false, gone: true }])].into(),
        devices: vec![],
        sign_in_error: None,
        deleted: vec![api::DeletedLibrary { library: api::Library { id: "lib3".into(), name: "old".into(), format: 6, head: None, created: 1, updated: 2, bytes: 3, files: 4 , ..Default::default() }, deleted: 5, purge_at: 6 }],
        export: Some(api::Export { id: "x".into(), status: "ready".into(), history: true, created: 1, ready: Some(2), expires: Some(3), bytes: 4, files: 5, url: None }),
        sign_ins: vec![api::SignInMethod { provider: "google".into(), email: "a@example.com".into() }, api::SignInMethod { provider: "apple".into(), email: "a@privaterelay.appleid.com".into() }],
        adding: None,
        server: Some(OwnServer { base: "https://quiet-sync.example.workers.dev".into(), info: None, cloudflare: false }),
        setup: Some(Setup::Link { link: "https://quiet-sync.example.workers.dev/pair#qp_x".into(), app_link: "quietmd://open?view=sync".into(), expires: Some(9), key: false }),
        known: vec!["https://sync.example.com".into()],
        space: None,
        e2ee: E2ee { on: true, waiting: false, encrypted: vec!["lib1".into()], devices: vec![E2eeDevice { id: "d1".into(), name: "Mac".into(), here: true, via: "recovery".into(), since: 7 }], joins: vec![E2eeJoin { id: "p1".into(), since: 1 }], password: true,
            pairing: Some(Pairing::Allowing { digits: Some("4729".into()) }), recovery: true, remind: false, request: Some("p2".into()), needs_app: false, recovering: true, recover_error: Some("x".into()) },
    };
    let j = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<CloudStatus>(&j).unwrap().e2ee, s.e2ee);
    // off, it isn't written at all (quiet sync status --json as before)
    assert!(!serde_json::to_string(&CloudStatus::default()).unwrap().contains("e2ee"));
    assert!(!j.contains("adding"), "{j}");
    // A way to sign in added, as the service asks for it.
    assert_eq!(serde_json::to_value(api::LinkSignIn::Apple { identity_token: "t".into(), authorization_code: String::new(), nonce: "n".into(), name: None }).unwrap(), serde_json::json!({ "provider": "apple", "identity_token": "t", "nonce": "n" }));
    assert_eq!(serde_json::to_value(api::LinkSignIn::Google { id_token: "g".into(), code: None }).unwrap(), serde_json::json!({ "provider": "google", "id_token": "g" }));
    // Google's code for the service to trade, flat beside the provider, as for signing in.
    let code = api::GoogleCode { code: "c".into(), code_verifier: "v".into(), redirect_uri: "http://127.0.0.1:5".into(), nonce: "n".into() };
    let both = serde_json::json!({ "provider": "google", "code": "c", "code_verifier": "v", "redirect_uri": "http://127.0.0.1:5", "nonce": "n" });
    assert_eq!(serde_json::to_value(api::LinkSignIn::Google { id_token: String::new(), code: Some(code.clone()) }).unwrap(), both);
    assert_eq!(serde_json::from_value::<api::LinkSignIn>(both).unwrap(), api::LinkSignIn::Google { id_token: String::new(), code: Some(code.clone()) });
    let b = api::GoogleSignIn { id_token: String::new(), code: Some(code), device_id: "d".into(), device_name: "n".into(), platform: "windows".into() };
    assert_eq!(serde_json::to_value(&b).unwrap(), serde_json::json!({ "code": "c", "code_verifier": "v", "redirect_uri": "http://127.0.0.1:5", "nonce": "n", "device_id": "d", "device_name": "n", "platform": "windows" }));
    assert_eq!(serde_json::from_value::<api::GoogleSignIn>(serde_json::json!({ "id_token": "t", "device_id": "d", "device_name": "n", "platform": "cli" })).unwrap().code, None);
    // An older service's `/v1/me` has none.
    let me: api::Me = serde_json::from_str(r#"{"user":{"id":"u","email":"a@b","name":"","plan":"free"},"usage":{"current":0,"history":0,"quota":1},"limits":{"max_file_bytes":1,"max_files_per_library":1,"upload_bytes_per_hour":1}}"#).unwrap();
    assert!(me.sign_ins.is_empty());
    assert!(!j.contains("sign_in_error"), "{j}");
    assert_eq!(serde_json::from_str::<CloudStatus>(&j).unwrap(), s);
    assert!(j.contains(r#""state":"attention","reason":"too_large""#), "{j}");
    assert!(j.contains(r#""setup":{"kind":"link","#), "{j}");
    // Quiet's own service: neither is written.
    let j = serde_json::to_string(&CloudStatus { server: None, setup: None, ..s.clone() }).unwrap();
    assert!(!j.contains("server") && !j.contains("setup"), "{j}");

    let data = temp("appdata");
    let c = conflict::Conflict { path: "周报.xml".into(), theirs: vec![0, 1, 255], theirs_device: "PC".into(), theirs_device_id: String::new(), regions: vec![], time: 5, reverse: false, outside: false };
    let f = conflict::save(&data, "k2", &c).unwrap();
    assert_eq!(conflict::count(&data, "k2"), 1);
    assert_eq!(conflict::load(&data, "k2", "周报.xml"), [(f.clone(), c)]);
    conflict::rename(&data, "k2", "周报.xml", "a/周报.xml").unwrap();
    let (f, _) = conflict::load(&data, "k2", "a/周报.xml").pop().unwrap();
    assert!(conflict::load(&data, "k2", "周报.xml").is_empty());
    conflict::resolve(&f).unwrap();
    assert_eq!(conflict::count(&data, "k2"), 0);
}

fn xml(ps: &[&str]) -> String { format!("<title>t</title>\n{}", ps.iter().map(|p| format!("<p>{p}</p>\n")).collect::<String>()) }

/// Both devices change the same paragraph of a document: the file keeps
/// ours, a record keeps theirs (no copy in the folder), and each pick works.
#[test]
fn conflicts_become_records() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    let data = temp("records");
    let sync = |d: &Dev| {
        if !d.state.join("github.json").exists() { State::new("", "main").save(&d.state).unwrap() }
        let copy = |p: &str| format!("{p}.conflict");
        let msg = |paths: &[String]| engine::titles(paths).join(", ");
        // Each device keeps its own records (here: a key of its own).
        let key = if std::ptr::eq(d, &a) { "ka" } else { "k" };
        let record = |f: &engine::Found| conflict::save(&data, key, &conflict::Conflict { reverse: f.reverse, ..conflict::from_found(f.path, f.merged, f.theirs, f.places, "Mac", 1) }).map(|_| ());
        let mut o = Options::new(&copy, &msg);
        o.record_conflict = Some(&record);
        engine::sync(&Dir(d.root.to_path_buf()), &d.remote, &d.state, &o).unwrap()
    };
    a.write("周报.xml", &xml(&["one", "two", "three"]));
    sync(&a);
    sync(&b);
    a.write("周报.xml", &xml(&["one", "two (Mac)", "three", "four"]));
    b.write("周报.xml", &xml(&["zero", "one", "two (PC)", "three"]));
    sync(&a);
    let out = sync(&b);
    assert_eq!(out.conflicts.len(), 1);
    assert_eq!(out.conflicts[0].1, "");
    // B kept its paragraph and took A's other change; no copy in the folder.
    let merged = b.files();
    assert_eq!(merged.len(), 1, "{merged:?}");
    assert_eq!(merged["周报.xml"], xml(&["zero", "one", "two (PC)", "three", "four"]));
    let recs = conflict::load(&data, "k", "周报.xml");
    assert_eq!(recs.len(), 1);
    let rec = &recs[0].1;
    assert_eq!(rec.regions.len(), 1);
    assert!(rec.regions[0].ours.contains("two (PC)") && rec.regions[0].theirs.contains("two (Mac)"), "{:?}", rec.regions);
    let cur = merged["周报.xml"].as_bytes();
    assert_eq!(conflict::apply(cur, rec, conflict::Pick::Mine), None);
    assert_eq!(String::from_utf8(conflict::apply(cur, rec, conflict::Pick::Theirs).unwrap()).unwrap(), xml(&["zero", "one", "two (Mac)", "three", "four"]));
    assert_eq!(String::from_utf8(conflict::apply(cur, rec, conflict::Pick::Both).unwrap()).unwrap(), xml(&["zero", "one", "two (PC)", "two (Mac)", "three", "four"]));
    // After an edit elsewhere the region is found again; once edited away, theirs goes where ours was
    // (the bar said it can't be found), for Theirs as for Both, and Mine leaves it.
    let moved = xml(&["new first", "zero", "one", "two (PC)", "three", "four"]);
    assert_eq!(String::from_utf8(conflict::apply(moved.as_bytes(), rec, conflict::Pick::Theirs).unwrap()).unwrap(), xml(&["new first", "zero", "one", "two (Mac)", "three", "four"]));
    assert_eq!(String::from_utf8(conflict::apply(xml(&["gone"]).as_bytes(), rec, conflict::Pick::Theirs).unwrap()).unwrap(), xml(&["gone", "two (Mac)"]));
    assert_eq!(conflict::apply(xml(&["gone"]).as_bytes(), rec, conflict::Pick::Mine), None);
    // A, whose paragraph lost, is told: a reversed record with its own paragraph, the file as B left it.
    sync(&a);
    assert_eq!(a.files(), b.files());
    let recs = conflict::load(&data, "ka", "周报.xml");
    assert_eq!(recs.len(), 1, "A's records");
    let rec = &recs[0].1;
    assert!(rec.reverse && rec.regions.len() == 1, "{rec:?}");
    assert!(rec.regions[0].ours.contains("two (PC)") && rec.regions[0].theirs.contains("two (Mac)"), "{:?}", rec.regions);
    let cur = a.files()["周报.xml"].clone();
    assert_eq!(conflict::apply(cur.as_bytes(), rec, conflict::Pick::Mine), None);
    assert_eq!(String::from_utf8(conflict::apply(cur.as_bytes(), rec, conflict::Pick::Theirs).unwrap()).unwrap(), xml(&["zero", "one", "two (Mac)", "three", "four"]));
    // An edit B makes on top later is an ordinary change: no record.
    conflict::resolve(&recs[0].0).unwrap();
    b.write("周报.xml", &xml(&["zero", "one", "two (PC) again", "three", "four"]));
    sync(&b);
    sync(&a);
    assert_eq!(conflict::count(&data, "ka"), 0);
    // A's own edit, then B edits the same paragraph after seeing it: no record either.
    a.write("周报.xml", &xml(&["zero", "one", "two (Mac) 2", "three", "four"]));
    sync(&a);
    sync(&b);
    b.write("周报.xml", &xml(&["zero", "one", "two (PC) 2", "three", "four"]));
    sync(&b);
    sync(&a);
    assert_eq!(conflict::count(&data, "ka"), 0);
    assert_eq!(a.files()["周报.xml"], xml(&["zero", "one", "two (PC) 2", "three", "four"]));
}

#[test]
#[ignore]
fn print_requests_per_sync() {
    let (cloud, token, lib) = setup();
    let (a, b) = (Dev::new(&cloud, &token, &lib, "Mac"), Dev::new(&cloud, &token, &lib, "PC"));
    for i in 0..30 { a.write(&format!("d/{i}.xml"), &xml(&["one", "two"])); }
    a.sync().unwrap(); b.sync().unwrap();
    let n = cloud.requests().len();
    a.write("d/3.xml", &xml(&["one", "two!"]));
    a.sync().unwrap();
    let m = cloud.requests().len();
    eprintln!("A edit+sync: {:#?}", &cloud.requests()[n..m]);
    b.sync().unwrap();
    eprintln!("B pull: {:#?}", &cloud.requests()[m..]);
    let k = cloud.requests().len();
    b.sync().unwrap();
    eprintln!("B idle: {:#?}", &cloud.requests()[k..]);
}

/// An account not on the closed beta's list: one fixed sentence whatever the service words it as, so every client can tell it apart.
#[test]
fn closed_beta_is_its_own_sign_in_error() {
    let body = br#"{"error":{"code":"closed_beta","message":"anything"}}"#;
    assert_eq!(api::error_from(403, body, 0), Error::Auth(api::CLOSED_BETA.into()));
    assert!(matches!(api::error_from(403, br#"{"error":{"code":"forbidden","message":"no"}}"#, 0), Error::Auth(m) if m == "no"));
}

/// The service's own trouble (any 5xx) is passing, as the network's is: retried, never "needs attention"
/// with the server's words in it.
#[test]
fn server_errors_are_passing_trouble() {
    for status in [500, 502, 503, 504] {
        assert!(matches!(api::error_from(status, br#"{"error":{"code":"internal","message":"injected 500"}}"#, 0), Error::Offline(_)), "{status}");
        assert!(matches!(local::folder_state(&status::SyncState::Synced { at: 1 }, &Err(api::error_from(status, b"", 0))), status::SyncState::Offline), "{status}");
    }
}

/// A refusal in the service's words ends the sign-in; one that isn't (a proxy's or Cloudflare's page in front of a
/// server of one's own, which then showed its connection lost after an update) is only the network, tried again.
#[test]
fn only_the_service_ends_a_sign_in() {
    for status in [401, 403] {
        assert!(matches!(api::error_from(status, br#"{"error":{"code":"unauthorized","message":"signed out"}}"#, 0), Error::Auth(_)), "{status}");
        assert!(matches!(api::error_from(status, b"<html>Access denied</html>", 0), Error::Offline(_)), "{status}");
        assert!(matches!(api::error_from(status, b"", 0), Error::Offline(_)), "{status}");
    }
}

/// A file's history is asked for with the path in the body: the service's logs keep addresses, never file names.
#[test]
fn history_keeps_the_path_out_of_the_address() {
    struct Seen(std::sync::Mutex<Vec<crate::remote::Request>>);
    impl crate::remote::Http for Seen {
        fn send(&self, req: crate::remote::Request) -> crate::remote::Result<crate::remote::Response> {
            self.0.lock().unwrap().push(req);
            Ok(crate::remote::Response { status: 200, headers: vec![], body: br#"{"versions":[]}"#.to_vec() })
        }
    }
    let http = Arc::new(Seen(Default::default()));
    let api = local::Api { http: http.clone(), base: "https://api.test".into(), token: Some("qs_x".into()), app: "t".into() };
    assert_eq!(api.history("l_1", "工作/周报 2026.xml").unwrap(), vec![]);
    let req = http.0.lock().unwrap().pop().unwrap();
    assert_eq!((req.method.as_str(), req.url.as_str()), ("POST", "https://api.test/v1/libraries/l_1/history"));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&req.body.unwrap()).unwrap(), serde_json::json!({ "path": "工作/周报 2026.xml" }));
}

/// Where the account is signed in, and signing devices out: the routes and bodies the service answers (cloud/test/security.test.ts).
#[test]
fn sessions_list_and_sign_out() {
    struct Canned(std::sync::Mutex<Vec<crate::remote::Request>>);
    impl crate::remote::Http for Canned {
        fn send(&self, req: crate::remote::Request) -> crate::remote::Result<crate::remote::Response> {
            let body: &[u8] = if req.method == "GET" { br#"{"sessions":[{"id":"0123456789abcdef","kind":"app","device_name":"Mac","platform":"macos","app_version":"0.2.1","created":1,"last_seen":2,"current":true}]}"# } else { br#"{"revoked":1,"current":false}"# };
            self.0.lock().unwrap().push(req);
            Ok(crate::remote::Response { status: 200, headers: vec![], body: body.to_vec() })
        }
    }
    let http = Arc::new(Canned(Default::default()));
    let api = local::Api { http: http.clone(), base: "https://api.test".into(), token: Some("qs_x".into()), app: "t".into() };
    let s = api.sessions().unwrap();
    assert_eq!((s.len(), s[0].id.as_str(), s[0].current), (1, "0123456789abcdef", true));
    assert_eq!(api.revoke(Some("fedcba9876543210")).unwrap(), api::Revoked { revoked: 1, current: false });
    api.revoke(None).unwrap();
    let seen: Vec<(String, String)> = http.0.lock().unwrap().iter().map(|r| (r.method.clone(), r.url.clone())).collect();
    assert_eq!(seen, [("GET", "https://api.test/v1/sessions"), ("DELETE", "https://api.test/v1/sessions/fedcba9876543210"), ("DELETE", "https://api.test/v1/sessions")].map(|(m, u)| (m.to_string(), u.to_string())));
}

/// A record for the library's marker (builds that wrote one when a folder opened mid-download)
/// was never anything to decide: it goes as it is read, and the folder's count drops with it.
#[test]
fn marker_records_go_by_themselves() {
    let data = temp("marker-records");
    let c = |path: &str, time| conflict::Conflict { path: path.into(), theirs: b"{}".to_vec(), theirs_device: "Chrome".into(), theirs_device_id: String::new(), regions: vec![], time, reverse: false, outside: false };
    conflict::save(&data, "k", &c(".quiet/format.json", 1)).unwrap();
    conflict::save(&data, "k", &c(".quiet/format.json", 2)).unwrap();
    conflict::save(&data, "k", &c("周报.xml", 3)).unwrap();
    assert_eq!(conflict::count(&data, "k"), 1);
    assert!(conflict::load(&data, "k", ".quiet/format.json").is_empty());
    assert_eq!(conflict::all(&data, "k")[0].1.path, "周报.xml");
}

/// Records of this device against itself (a push whose answer was lost, pulled back as another's
/// by older builds) and of this device's own metadata were never anything to decide either.
#[test]
fn records_against_oneself_go_by_themselves() {
    let data = temp("own-records");
    let home = local::Home::at(&data, "https://api.test");
    home.update(|c| c.device_id = "me-1".into()).unwrap();
    let c = |path: &str, id: &str, time| conflict::Conflict { path: path.into(), theirs: b"{}".to_vec(), theirs_device: "Chrome on macOS".into(), theirs_device_id: id.into(), regions: vec![], time, reverse: false, outside: false };
    conflict::save(&data, "k", &c(".quiet/meta/me-1/0e.json", "", 1)).unwrap();
    conflict::save(&data, "k", &c("段落.xml", "me-1", 2)).unwrap();
    conflict::save(&data, "k", &c(".quiet/meta/other/0e.json", "other", 3)).unwrap();
    conflict::save(&data, "k", &c("段落.xml", "other", 4)).unwrap();
    conflict::save(&data, "k", &c("周报.xml", "", 5)).unwrap();
    let left: Vec<(String, u64)> = conflict::all(&data, "k").into_iter().map(|(_, c)| (c.path, c.time)).collect();
    assert_eq!(left, [(".quiet/meta/other/0e.json".to_string(), 3), ("段落.xml".into(), 4), ("周报.xml".into(), 5)]);
    assert_eq!(conflict::load(&data, "k", "段落.xml").len(), 1);
    assert_eq!(conflict::count(&data, "k"), 3);
}

/// A browser's page has no `cloud/*/config.json`, only the `device.json` its metadata goes by
/// (the worker's id): that is who it is too.
#[test]
fn a_page_knows_itself_by_its_device_file() {
    let data = temp("own-records-page");
    std::fs::write(data.join("device.json"), br#"{"id":"web-1","name":"Chrome on macOS","platform":"web"}"#).unwrap();
    let c = |path: &str, id: &str, time| conflict::Conflict { path: path.into(), theirs: b"{}".to_vec(), theirs_device: "Chrome on macOS".into(), theirs_device_id: id.into(), regions: vec![], time, reverse: false, outside: false };
    conflict::save(&data, "k", &c(".quiet/meta/web-1/0e.json", "", 1)).unwrap();
    conflict::save(&data, "k", &c("段落.xml", "web-1", 2)).unwrap();
    conflict::save(&data, "k", &c("段落.xml", "other", 3)).unwrap();
    let left: Vec<u64> = conflict::all(&data, "k").into_iter().map(|(_, c)| c.time).collect();
    assert_eq!(left, [3]);
}

/// The fake service behind a connection that loses answers to `/commit` (the commit landed, the
/// client hears 502), or sends one twice (the second refused: the head moved, to this commit).
struct Lossy { cloud: Arc<FakeCloud>, lose: std::sync::Mutex<usize>, twice: std::sync::Mutex<usize>, head_down: std::sync::Mutex<bool> }

impl crate::remote::Http for Lossy {
    fn send(&self, req: crate::remote::Request) -> crate::remote::Result<crate::remote::Response> {
        let commit = req.url.ends_with("/commit");
        if req.url.ends_with("/head") && req.method == "GET" && *self.head_down.lock().unwrap() { return Err(Error::Offline("no network".into())) }
        if commit && std::mem::take(&mut *self.twice.lock().unwrap()) > 0 { let _ = self.cloud.send(req.clone())?; }
        let r = self.cloud.send(req)?;
        let mut lose = self.lose.lock().unwrap();
        if commit && *lose > 0 && r.status == 200 {
            *lose -= 1;
            return Ok(crate::remote::Response { status: 502, headers: vec![], body: b"<html>502 Bad Gateway</html>".to_vec() });
        }
        Ok(r)
    }
}

/// The round-four bug: the commit landed, its answer was lost, the same paragraph edited again.
/// The client asks the head (it is the commit: done); when it can't (no network either), or the
/// resent request is refused with the head at this very commit, the push still counts. Never a
/// conflict with this device itself, nor with its own metadata.
#[test]
fn a_commit_whose_answer_was_lost_is_not_pulled_back_as_theirs() {
    for case in 0..3 {
        let (cloud, token, lib) = setup();
        let lossy = Arc::new(Lossy { cloud: cloud.clone(), lose: Default::default(), twice: Default::default(), head_down: Default::default() });
        let s = Session { base: "https://api.test".into(), token: token.clone(), device_id: "chrome".into(), device_name: "Chrome on macOS".into(), app: "0.0.0/test".into() };
        let a = Dev { root: temp("lossy"), state: temp("lossy-state"), remote: QuietCloud::new(lossy.clone(), s, &lib) };
        let found = std::cell::RefCell::new(vec![]);
        let sync = |big: bool| {
            if !a.state.join("github.json").exists() { State::new("", "main").save(&a.state).unwrap() }
            let copy = |p: &str| format!("{p}.conflict");
            let msg = |paths: &[String]| engine::titles(paths).join(", ");
            let record = |f: &engine::Found| { found.borrow_mut().push(f.path.to_string()); Ok(()) };
            let sent = |_: crate::remote::Sent| {};
            let mut o = Options::new(&copy, &msg);
            o.first = engine::First::Merge;
            o.record_conflict = Some(&record);
            o.own = Some("chrome");
            if big { o.on_sent = Some(&sent) }
            a.remote.prime_head(State::load(&a.state).unwrap().commit);
            engine::sync(&Dir(a.root.to_path_buf()), &a.remote, &a.state, &o)
        };
        let shard = ".quiet/meta/chrome/0e.json";
        a.write("段落.xml", &xml(&["一", "二"]));
        a.write(shard, "1");
        sync(false).unwrap();
        a.write("段落.xml", &xml(&["一 a1", "二"]));
        a.write(shard, "2");
        match case {
            0 => *lossy.lose.lock().unwrap() = 1,
            1 => { *lossy.lose.lock().unwrap() = 1; *lossy.head_down.lock().unwrap() = true }
            _ => *lossy.twice.lock().unwrap() = 1,
        }
        let first = sync(case == 2);
        if case == 1 { assert!(matches!(first, Err(Error::Offline(_))), "{first:?}") } else { first.unwrap(); }
        *lossy.head_down.lock().unwrap() = false;
        a.write("段落.xml", &xml(&["一 a1 a2", "二"]));
        a.write(shard, "3");
        let o = sync(false).unwrap();
        assert!(o.conflicts.is_empty() && found.borrow().is_empty(), "case {case}: {o:?} {found:?}");
        let b = Dev::new(&cloud, &token, &lib, "PC");
        b.sync().unwrap();
        assert_eq!(b.files(), a.files(), "case {case}");
        assert_eq!(b.files()["段落.xml"], xml(&["一 a1 a2", "二"]));
    }
}

/// The list of what is left to decide follows a file moved outside Quiet (one file of the same
/// name elsewhere in the folder), says `gone` when it can't be found, and `settle` handles both:
/// on a file it applies the pick, on a gone one Theirs brings their version back and Mine lets go.
#[test]
fn pending_records_follow_moved_files_and_settle_gone_ones() {
    let data = temp("pending-data");
    let root = temp("pending-root");
    vfs::create_dir_all(root.join("新")).unwrap();
    std::fs::write(root.join("新/周报.md"), "mine\n").unwrap();
    std::fs::write(root.join("留着.md"), "mine\n").unwrap();
    let c = |path: &str, time| conflict::Conflict { path: path.into(), theirs: b"theirs\n".to_vec(), theirs_device: "iPhone".into(), theirs_device_id: String::new(), regions: vec![], time, reverse: false, outside: false };
    conflict::save(&data, "k", &c("旧/周报.md", 1)).unwrap();
    conflict::save(&data, "k", &c("删掉的.md", 2)).unwrap();
    conflict::save(&data, "k", &c("删掉的2.md", 3)).unwrap();
    conflict::save(&data, "k", &c("留着.md", 4)).unwrap();
    let p = conflict::pending(&data, "k", &root);
    let seen: Vec<(&str, bool)> = p.iter().map(|p| (p.path.as_str(), p.gone)).collect();
    assert_eq!(seen, [("新/周报.md", false), ("删掉的.md", true), ("删掉的2.md", true), ("留着.md", false)]);
    assert_eq!(p[0].device, "iPhone");
    // the moved one's record now names where it is
    assert_eq!(conflict::load(&data, "k", "新/周报.md").len(), 1);
    assert!(conflict::load(&data, "k", "旧/周报.md").is_empty());
    conflict::settle(&root, &p[1].record, conflict::Pick::Theirs).unwrap();
    assert_eq!(std::fs::read_to_string(root.join("删掉的.md")).unwrap(), "theirs\n");
    conflict::settle(&root, &p[2].record, conflict::Pick::Mine).unwrap();
    assert!(!root.join("删掉的2.md").exists());
    conflict::settle(&root, &p[3].record, conflict::Pick::Theirs).unwrap();
    assert_eq!(std::fs::read_to_string(root.join("留着.md")).unwrap(), "theirs\n");
    let left: Vec<String> = conflict::pending(&data, "k", &root).into_iter().map(|p| p.path).collect();
    assert_eq!(left, ["新/周报.md"]);
}

// ------------------------------------------------------------ encrypted libraries (cloud-e2ee.md)

fn setup_sealed() -> (Arc<FakeCloud>, String, String) {
    let cloud = Arc::new(FakeCloud::new());
    let token = cloud.sign_in("a@example.com");
    let lib = cloud.create_encrypted_library(&token);
    (cloud, token, lib)
}

/// Two devices of one account: the library key both hold, each its own signing key, both on the list.
fn vaults(lib: &str) -> (Arc<e2ee::vault::Vault>, Arc<e2ee::vault::Vault>, ed25519_dalek::SigningKey, ed25519_dalek::SigningKey) {
    let key = *e2ee::keys::new_library_key();
    let (sa, sb) = (ed25519_dalek::SigningKey::from_bytes(&e2ee::random()), ed25519_dalek::SigningKey::from_bytes(&e2ee::random()));
    let hex = |k: &ed25519_dalek::SigningKey| k.verifying_key().as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let signers = [(hex(&sa), true), (hex(&sb), true)];
    let v = |s: &ed25519_dalek::SigningKey| Arc::new(e2ee::vault::Vault::new(lib, &[(1, key)], s.clone()).unwrap().with_signer_keys(&signers));
    (v(&sa), v(&sb), sa, sb)
}

impl Dev {
    fn sealed(cloud: &Arc<FakeCloud>, token: &str, lib: &str, name: &str, vault: &Arc<e2ee::vault::Vault>) -> Dev {
        Dev { root: temp(name), state: temp(&format!("{name}-state")), remote: device(cloud, token, lib, name).with_vault(vault.clone()) }
    }
}

#[test]
fn an_encrypted_library_syncs_like_a_plain_one() {
    let (cloud, token, lib) = setup_sealed();
    let (va, vb, _, _) = vaults(&lib);
    let (a, b) = (Dev::sealed(&cloud, &token, &lib, "Mac", &va), Dev::sealed(&cloud, &token, &lib, "PC", &vb));
    a.write("周报.md", "a1");
    a.write("项目/计划.md", "p1");
    // Past 1 MiB: chunked (§3.3).
    let big: String = (0..300_000).map(|i| format!("{:x}", i % 16)).collect::<String>().repeat(10);
    a.write("项目/大.md", &big);
    assert_eq!(a.sync().unwrap().uploaded, ["周报.md", "项目/大.md", "项目/计划.md"]);
    assert_eq!(b.sync().unwrap().downloaded, ["周报.md", "项目/大.md", "项目/计划.md"]);
    assert_eq!(a.files(), b.files());
    a.write("周报.md", "a2");
    b.write("新.md", "n");
    a.sync().unwrap();
    // The head asked with what changed, as the app does: the service can't say which files, the device compares.
    let out = b.sync_since().unwrap();
    assert_eq!(out.downloaded, ["周报.md"]);
    assert_eq!(out.uploaded, ["新.md"]);
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    // A plain device (no keys) can't read it.
    let plain = Dev::new(&cloud, &token, &lib, "Old");
    assert!(plain.sync().is_err());
}

#[test]
fn the_service_keeps_no_plaintext() {
    let (cloud, token, lib) = setup_sealed();
    let (va, vb, _, _) = vaults(&lib);
    let (a, b) = (Dev::sealed(&cloud, &token, &lib, "Sida-MacBook-秘", &va), Dev::sealed(&cloud, &token, &lib, "Office-PC-秘", &vb));
    let secrets = ["绝密内容-alpha-7c1f", "机密计划-文件名", "项目X-目录", "blockid-5f0e9a2d", "Sida-MacBook-秘", "Office-PC-秘", "beta-contents-9d2e"];
    a.write("项目X-目录/机密计划-文件名.md", "<title>绝密内容-alpha-7c1f</title>\n<p id=\"blockid-5f0e9a2d\">x</p>\n");
    a.write("big.md", &"beta-contents-9d2e ".repeat(80_000));
    a.sync().unwrap();
    b.sync().unwrap();
    b.write("项目X-目录/机密计划-文件名.md", "<title>绝密内容-alpha-7c1f</title>\n<p id=\"blockid-5f0e9a2d\">y</p>\n");
    b.sync().unwrap();
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    let stored = cloud.stored();
    use base64::Engine;
    for s in secrets {
        let utf16: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        for form in [s.as_bytes().to_vec(), utf16, base64::engine::general_purpose::STANDARD.encode(s).into_bytes()] {
            assert!(!stored.windows(form.len()).any(|w| w == form.as_slice()), "{s} is on the service");
        }
    }
    // Nor the files' git ids (a plaintext's fingerprint), nor any byte run of the contents.
    let sha = blob_sha("beta-contents-9d2e ".repeat(80_000).as_bytes());
    assert!(!stored.windows(40).any(|w| w == sha.as_bytes()));
    assert!(cloud.object_ids().iter().all(|(s, _)| !s.is_empty()));
}

#[test]
fn a_changed_object_or_an_old_head_is_refused() {
    let (cloud, token, lib) = setup_sealed();
    let (va, vb, _, _) = vaults(&lib);
    let (a, b) = (Dev::sealed(&cloud, &token, &lib, "Mac", &va), Dev::sealed(&cloud, &token, &lib, "PC", &vb));
    a.write("x.md", "1");
    a.sync().unwrap();
    let first = State::load(&a.state).unwrap().commit;
    a.write("x.md", "2");
    a.sync().unwrap();
    b.sync().unwrap();
    // The service serves the old head: both devices saw the newer one, both refuse.
    cloud.set_head(&lib, first.as_deref());
    let e = format!("{:?}", a.sync().unwrap_err());
    assert!(e.contains("older version"), "{e}");
    assert!(b.sync().is_err());
    assert_eq!(b.files()["x.md"], "2");
    // A new device has nothing to compare with: it takes the head, but every object is checked.
    let head = State::load(&a.state).unwrap().commit.unwrap();
    cloud.set_head(&lib, Some(&head));
    let c = Dev::sealed(&cloud, &token, &lib, "New", &va);
    c.sync().unwrap();
    assert_eq!(c.files()["x.md"], "2");
    for (blob, _) in cloud.object_ids().into_iter().filter(|(_, k)| *k == Kind::Blob) { cloud.tamper(&blob) }
    let d = Dev::sealed(&cloud, &token, &lib, "Newer", &va);
    assert!(d.sync().is_err(), "a changed object doesn't open");
}

#[test]
fn a_removed_device_moves_the_head_no_more() {
    let (cloud, token, lib) = setup_sealed();
    let (sa, sb) = (ed25519_dalek::SigningKey::from_bytes(&e2ee::random()), ed25519_dalek::SigningKey::from_bytes(&e2ee::random()));
    let hex = |k: &ed25519_dalek::SigningKey| k.verifying_key().as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
    // A's list says B was removed, and A has the key of the epoch since; B still writes in epoch 1
    // (it is given the newer key here only to read the tree it writes over: a real one names it blind).
    let removed = [(hex(&sa), true), (hex(&sb), false)];
    let va = Arc::new(e2ee::vault::Vault::new(&lib, &[(1, [7; 32]), (2, [8; 32])], sa.clone()).unwrap().with_signer_keys(&removed));
    let mut vb = e2ee::vault::Vault::new(&lib, &[(1, [7; 32]), (2, [8; 32])], sb.clone()).unwrap().with_signer_keys(&removed);
    vb.current = 1;
    let (a, b) = (Dev::sealed(&cloud, &token, &lib, "Mac", &va), Dev::sealed(&cloud, &token, &lib, "PC", &Arc::new(vb)));
    a.write("x.md", "1");
    a.sync().unwrap();
    // B pushes straight through its remote (its own sync would set the head aside too).
    let base = State::load(&a.state).unwrap().commit;
    let late = b.remote.commit("main", base.as_deref(), &[("y.md".into(), Some(b"from the removed device".to_vec()))], "x").unwrap();
    // A sets it aside: a commit of its own over it, with the tree from before it; nothing of B's comes in.
    a.write("z.md", "mine");
    a.sync().unwrap();
    assert!(!a.files().contains_key("y.md"));
    assert_eq!(a.files()["z.md"], "mine");
    let head = State::load(&a.state).unwrap().commit.unwrap();
    assert!(a.remote.descends(&head, &late, None).unwrap(), "the head only moved forward, over B's commit");
    // Another device on the list takes the set-aside head as it is.
    let c = Dev::sealed(&cloud, &token, &lib, "Phone", &va);
    c.sync().unwrap();
    assert!(!c.files().contains_key("y.md") && c.files()["z.md"] == "mine");
}

#[test]
fn a_removed_devices_last_commit_from_before_stays() {
    // B wrote, then was removed before anyone wrote again: its commit is in the epoch it had then
    // (no older than any under it), so it may be from before its removal, and is the head still.
    let (cloud, token, lib) = setup_sealed();
    let (sa, sb) = (ed25519_dalek::SigningKey::from_bytes(&e2ee::random()), ed25519_dalek::SigningKey::from_bytes(&e2ee::random()));
    let hex = |k: &ed25519_dalek::SigningKey| k.verifying_key().as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let both = [(hex(&sa), true), (hex(&sb), true)];
    let vb = Arc::new(e2ee::vault::Vault::new(&lib, &[(1, [7; 32])], sb.clone()).unwrap().with_signer_keys(&both));
    let a0 = Dev::sealed(&cloud, &token, &lib, "Mac", &Arc::new(e2ee::vault::Vault::new(&lib, &[(1, [7; 32])], sa.clone()).unwrap().with_signer_keys(&both)));
    a0.write("x.md", "1");
    a0.sync().unwrap();
    let b = Dev::sealed(&cloud, &token, &lib, "PC", &vb);
    b.sync().unwrap();
    b.write("y.md", "B, before it was removed");
    b.sync().unwrap();
    // Removed now: A has epoch 2 and B is off its list.
    let removed = [(hex(&sa), true), (hex(&sb), false)];
    let va = Arc::new(e2ee::vault::Vault::new(&lib, &[(1, [7; 32]), (2, [8; 32])], sa.clone()).unwrap().with_signer_keys(&removed));
    let a = Dev { root: vfs::TestDir::alias(a0.root.to_path_buf()), state: vfs::TestDir::alias(a0.state.to_path_buf()), remote: device(&cloud, &token, &lib, "Mac").with_vault(va) };
    a.sync().unwrap();
    assert_eq!(a.files()["y.md"], "B, before it was removed");
    a.write("x.md", "2");
    a.sync().unwrap();
    assert_eq!(a.files()["x.md"], "2");
}

/// An encrypted library as a device writes it, for the service's tests (cloud/test/e2ee.test.ts):
/// two commits under a known key, each with the objects it adds, and the strings none of them may
/// show. Encryption is random, so the file isn't compared byte for byte: every object in it must
/// open under the key it names (a known answer). `QUIET_WRITE_E2EE_VECTORS=1` writes it again.
#[test]
fn encrypted_vectors_open_and_hold_no_plaintext() {
    use base64::Engine;
    let path = format!("{SHARED}/e2ee-library.json");
    let b64 = base64::engine::general_purpose::STANDARD;
    let secrets = ["绝密内容-alpha-7c1f", "机密计划-文件名", "项目X-目录", "blockid-5f0e9a2d", "Sida-MacBook-秘", "commit-message-秘"];
    if std::env::var("QUIET_WRITE_E2EE_VECTORS").is_ok() {
        let (cloud, token, lib) = setup_sealed();
        let lib_name = "lib-e2ee-vectors";
        let vault = Arc::new(e2ee::vault::Vault::new(lib_name, &[(1, [0x42; 32])], ed25519_dalek::SigningKey::from_bytes(&[0x24; 32])).unwrap());
        let a = device(&cloud, &token, &lib, "Sida-MacBook-秘").with_vault(vault);
        let mut seen = std::collections::HashSet::new();
        let mut commits = vec![];
        let steps: [Vec<(String, Option<Vec<u8>>)>; 2] = [
            vec![change("项目X-目录/机密计划-文件名.md", Some("<title>绝密内容-alpha-7c1f</title>\n<p id=\"blockid-5f0e9a2d\">x</p>\n")), change("项目X-目录/第二.md", Some("beta 绝密内容-alpha-7c1f"))],
            vec![change("项目X-目录/机密计划-文件名.md", Some("<title>绝密内容-alpha-7c1f</title>\n<p id=\"blockid-5f0e9a2d\">y</p>\n"))],
        ];
        let mut parent: Option<String> = None;
        for ch in steps {
            let c = a.commit("main", parent.as_deref(), &ch, "commit-message-秘").unwrap();
            let id = a.stored_id(&c);
            let mut objects = vec![];
            for (s, k) in cloud.object_ids() { if seen.insert(s.clone()) { objects.push(serde_json::json!([s, k.name(), b64.encode(cloud.object(&s).unwrap().1)])) } }
            // The commit last: what a device sends with the head move.
            objects.sort_by_key(|o| o[1] == "commit");
            commits.push(serde_json::json!({ "commit": id, "parent": parent.as_ref().map(|p| a.stored_id(p)), "objects": objects }));
            parent = Some(c);
        }
        let out = serde_json::json!({ "library": lib_name, "epoch": 1, "key": e2ee::hex(&[0x42; 32]), "secrets": secrets, "commits": commits });
        std::fs::write(&path, serde_json::to_string_pretty(&out).unwrap() + "\n").unwrap();
    }
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let key: [u8; 32] = e2ee::unhex(v["key"].as_str().unwrap()).unwrap().try_into().unwrap();
    let lk = e2ee::keys::LibraryKey::derive(&key, v["library"].as_str().unwrap(), 1);
    let mut all = vec![];
    for c in v["commits"].as_array().unwrap() {
        for o in c["objects"].as_array().unwrap() {
            let bytes = b64.decode(o[2].as_str().unwrap()).unwrap();
            let opened = lk.open_object(o[0].as_str().unwrap(), &bytes).unwrap();
            assert_eq!(opened.kind.name(), o[1].as_str().unwrap());
            all.extend(bytes);
        }
    }
    for s in secrets { assert!(!all.windows(s.len()).any(|w| w == s.as_bytes()), "{s}") }
}

// ------------------------------------------------------------ the account's keys (cloud-e2ee.md §6)

fn key_api(cloud: &Arc<FakeCloud>, token: &str) -> local::Api { local::Api { http: cloud.clone(), base: "https://api.test".into(), token: Some(token.into()), app: "0.0.0/test".into() } }

struct Screen { shown: std::sync::Mutex<Option<String>>, digits: std::sync::Mutex<Option<String>>, agree: bool }
impl Screen {
    fn new(agree: bool) -> Arc<Screen> { Arc::new(Screen { shown: Default::default(), digits: Default::default(), agree }) }
    fn code(&self) -> String { loop { if let Some(c) = self.shown.lock().unwrap().clone() { return c } std::thread::sleep(std::time::Duration::from_millis(20)) } }
}
impl e2ee::account::PairUi for Screen {
    fn show(&self, code: &str) { *self.shown.lock().unwrap() = Some(code.into()) }
    fn confirm(&self, digits: &str) -> bool { *self.digits.lock().unwrap() = Some(digits.into()); self.agree }
}

/// Pairs a new device with `holder`'s keys over the mailbox, QR or typed: both run at once, as two devices do.
fn pair(cloud: &Arc<FakeCloud>, token: &str, holder: &mut e2ee::account::Unlocked, id: &str, qr: bool) -> e2ee::account::Unlocked {
    use e2ee::account::{DeviceKeys, Hold, Join, hold, join};
    let (sh, sn) = (Screen::new(true), Screen::new(true));
    // The new device signs in on its own session, as a real one does (the mailbox is bound to the two).
    let email = cloud.inner_email(token);
    let (c2, t2, sh2, sn2, id2) = (cloud.clone(), cloud.sign_in(&email), sh.clone(), sn.clone(), id.to_string());
    let newcomer = std::thread::spawn(move || {
        let code = sh2.code();
        join(&key_api(&c2, &t2), DeviceKeys::generate(&id2), "New device", if qr { Join::Qr(code) } else { Join::Code(code) }, &*sn2)
    });
    let added = hold(&key_api(cloud, token), holder, if qr { Hold::Qr } else { Hold::Code }, &*sh).unwrap();
    let joined = newcomer.join().unwrap().unwrap();
    assert_eq!(added, id);
    assert_eq!(sh.digits.lock().unwrap().clone(), sn.digits.lock().unwrap().clone(), "both screens show the same digits");
    joined
}

#[test]
fn keys_set_up_pair_recover_and_remove() {
    use e2ee::account::{DeviceKeys, recover, setup, unlock};
    let cloud = Arc::new(FakeCloud::new());
    let token = cloud.sign_in("keys@example.com");
    let api = key_api(&cloud, &token);
    let (mut a, rk) = setup(&api, DeviceKeys::generate("dev-Mac"), "Mac").unwrap();
    assert!(setup(&api, DeviceKeys::generate("dev-2"), "Again").is_err(), "once per account");
    assert_eq!(a.device_name("dev-Mac").as_deref(), Some("Mac"));
    // The keys come back on the same device from what it keeps (its own keys, the last entry seen).
    let kept = a.device.encode();
    let trusted = a.trusted();
    let again = unlock(&api, DeviceKeys::decode(&kept).unwrap(), &trusted).unwrap();
    assert_eq!(again.epoch(), 1);

    // A library made on A, its name sealed.
    let (lib, va) = api.create_encrypted(&a, "机密计划").unwrap();
    assert_eq!(lib.name, "");
    assert_eq!(a.open_name(&va, lib.meta.as_deref().unwrap()).unwrap(), "机密计划");
    let dev_a = Dev::sealed(&cloud, &token, &lib.id, "Mac", &Arc::new(va));
    dev_a.write("x.md", "from A");
    dev_a.sync().unwrap();

    // B pairs by QR, C by a typed code: both read it.
    let mut b = pair(&cloud, &token, &mut a, "dev-PC", true);
    let c = pair(&cloud, &token, &mut a, "dev-Phone", false);
    assert_eq!(b.device_name("dev-PC").as_deref(), Some("New device"));
    let dev_b = Dev::sealed(&cloud, &token, &lib.id, "PC", &Arc::new(b.vault(&api, &lib.id).unwrap()));
    assert_eq!(dev_b.sync().unwrap().downloaded, ["x.md"]);
    let dev_c = Dev::sealed(&cloud, &token, &lib.id, "Phone", &Arc::new(c.vault(&api, &lib.id).unwrap()));
    dev_c.sync().unwrap();
    assert_eq!(dev_c.files()["x.md"], "from A");

    // The recovery code on a fresh device, typed loosely (lower case, no dashes, O for 0, l for 1).
    let words = rk.code().unwrap().to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l");
    let d = recover(&api, &e2ee::recovery::RecoveryKey::parse(&words).unwrap(), DeviceKeys::generate("dev-Restored"), "Restored").unwrap();
    let dev_d = Dev::sealed(&cloud, &token, &lib.id, "Restored", &Arc::new(d.vault(&api, &lib.id).unwrap()));
    dev_d.sync().unwrap();
    assert_eq!(dev_d.files()["x.md"], "from A");
    assert!(recover(&api, &e2ee::recovery::RecoveryKey::generate(), DeviceKeys::generate("dev-X"), "X").is_err(), "another account's words");

    // C is removed (from A): the keys rotate past it.
    a.revoke(&api, "dev-Phone").unwrap();
    assert_eq!(a.epoch(), 2);
    // A writes with the new key; B (still on the list) catches up and reads it.
    let va2 = Arc::new(a.vault(&api, &lib.id).unwrap());
    assert_eq!(va2.current, 2);
    let dev_a = Dev { remote: device(&cloud, &token, &lib.id, "Mac").with_vault(va2), ..dev_a };
    dev_a.write("x.md", "after C left");
    dev_a.sync().unwrap();
    b.refresh(&api).unwrap();
    let dev_b = Dev { remote: device(&cloud, &token, &lib.id, "PC").with_vault(Arc::new(b.vault(&api, &lib.id).unwrap())), ..dev_b };
    dev_b.sync().unwrap();
    assert_eq!(dev_b.files()["x.md"], "after C left");
    // C can't: not on the list any more, no key for the new epoch; its old vault fails on the new objects.
    assert!(unlock(&api, DeviceKeys::decode(&c.device.encode()).unwrap(), &c.trusted()).is_err());
    assert!(c.vault(&api, &lib.id).is_err(), "it has no key for the new epoch");
    assert!(dev_c.sync().is_err(), "a removed device reads nothing written since");
    assert_eq!(dev_c.files()["x.md"], "from A");
    // Nor can it move the head: its commits aren't taken.
    let base = State::load(&dev_a.state).unwrap().commit;
    let _ = dev_c.remote.commit("main", base.as_deref(), &[("y.md".into(), Some(b"c".to_vec()))], "x");
    assert!(dev_b.sync().is_err() || !dev_b.files().contains_key("y.md"));
}

#[test]
fn a_root_key_the_service_sealed_itself_is_refused() {
    use e2ee::account::{DeviceKeys, setup, unlock};
    let cloud = Arc::new(FakeCloud::new());
    let token = cloud.sign_in("evil@example.com");
    let api = key_api(&cloud, &token);
    let dk = DeviceKeys::generate("dev-Mac");
    let pk = dk.public();
    let (a, _) = setup(&api, dk, "Mac").unwrap();
    // The service seals a key of its own to the device (it knows the device's public key).
    let mine = [9u8; 32];
    let forged = api::KeyBox { epoch: 1, recipient: pk.fingerprint(), sealed: e2ee::b64::enc(&e2ee::xwing::seal_to(&pk, "root 1", &mine)) };
    e2ee::account::KeyService::put_key_boxes(&api, &[forged], &[]).unwrap();
    let e = unlock(&api, DeviceKeys::decode(&a.device.encode()).unwrap(), &a.trusted()).err().unwrap();
    assert!(e.0.contains("isn't the one the device log names"), "{}", e.0);
}

#[test]
fn digits_that_differ_share_nothing() {
    use e2ee::account::{DeviceKeys, Hold, Join, hold, join, setup};
    let cloud = Arc::new(FakeCloud::new());
    let token = cloud.sign_in("mitm@example.com");
    let api = key_api(&cloud, &token);
    let (mut a, _) = setup(&api, DeviceKeys::generate("dev-Mac"), "Mac").unwrap();
    let (sh, sn) = (Screen::new(false), Screen::new(true));
    let (c2, t2, sh2, sn2) = (cloud.clone(), token.clone(), sh.clone(), sn.clone());
    let newcomer = std::thread::spawn(move || join(&key_api(&c2, &t2), DeviceKeys::generate("dev-X"), "X", Join::Code(sh2.code()), &*sn2));
    assert!(hold(&api, &mut a, Hold::Code, &*sh).is_err());
    assert!(newcomer.join().unwrap().is_err());
    assert_eq!(a.members.devices.len(), 1, "no one added");
}

/// The recovery password (cloud-e2ee.md §6.4, off by default): turned on from a device, it lets a
/// new one in with nothing else (its parameters read from the log, signed); a wrong one doesn't;
/// the others see how it came in; turned off, it lets in nothing.
#[test]
fn a_recovery_password_lets_a_new_device_in() {
    use e2ee::account::{DeviceKeys, recover_with_password, setup};
    let cloud = Arc::new(FakeCloud::new());
    let token = cloud.sign_in("pw@example.com");
    let api = key_api(&cloud, &token);
    let (mut a, _) = setup(&api, DeviceKeys::generate("dev-Mac"), "Mac").unwrap();
    assert!(!a.has_password());
    assert_eq!(a.members.devices["dev-Mac"].via, "device", "the first device: there from the start");
    assert!(recover_with_password(&api, "a long enough password", DeviceKeys::generate("dev-X"), "X").is_err(), "none set");
    assert!(a.set_password(&api, Some("short")).is_err());
    a.set_password(&api, Some("correct horse battery staple")).unwrap();
    assert!(a.has_password());
    assert!(recover_with_password(&api, "correct horse battery stapler", DeviceKeys::generate("dev-X"), "X").is_err(), "a wrong password");
    let b = recover_with_password(&api, "correct horse battery staple", DeviceKeys::generate("dev-PC"), "PC").unwrap();
    assert_eq!(b.epoch(), a.epoch());
    a.refresh(&api).unwrap();
    assert_eq!(a.members.devices["dev-PC"].via, "password");
    // Used again (unlike the escrow key, it isn't spent), then off.
    assert!(recover_with_password(&api, "correct horse battery staple", DeviceKeys::generate("dev-Phone"), "Phone").is_ok());
    a.refresh(&api).unwrap();
    a.set_password(&api, None).unwrap();
    assert!(!a.has_password());
    assert!(recover_with_password(&api, "correct horse battery staple", DeviceKeys::generate("dev-Y"), "Y").is_err(), "off");
}
