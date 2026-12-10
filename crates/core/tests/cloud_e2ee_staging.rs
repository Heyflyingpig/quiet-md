//! End-to-end encryption against a deployed service (staging, `E2EE=opt-in`), through the app's own
//! path (`remote::cloud::local`): the keys set up with nothing asked, a second device restored with
//! the recovery words, a third let in by 允许, a removed device reading nothing written since, a
//! plaintext folder encrypted; then everything the service hands back for those libraries (every
//! stored object, the log, the library list) searched for the contents, names and device names.
//! Ignored by default; run with
//!
//! ```sh
//! QUIET_CLOUD_BASE=https://staging.api.quiet.md \
//! QUIET_CLOUD_TEST_SECRET="$(security find-generic-password -s quiet-cloud-test-secret -a staging -w)" \
//! QUIET_E2E_MARKERS=/tmp/markers.txt \
//!   cargo test --profile quick -p fdl_core --test cloud_e2ee_staging -- --ignored --nocapture
//! ```
//!
//! `QUIET_E2E_MARKERS` (optional) gets the secret strings written to it, one a line, for searching
//! the service's own storage afterwards (`wrangler d1 export`).

use fdl_core::remote::cloud::e2ee::account::{self as acc, DeviceKeys, PairUi};
use fdl_core::remote::cloud::e2ee::{keys::Header, recovery::RecoveryKey};
use fdl_core::remote::cloud::api;
use fdl_core::remote::cloud::local::{self, Home, Keys, Link, Run};
use fdl_core::remote::engine::{Dir, Folder};
use fdl_core::remote::{Error, Http, Request, UreqHttp};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn base() -> String { std::env::var("QUIET_CLOUD_BASE").expect("QUIET_CLOUD_BASE") }
fn secret() -> String { std::env::var("QUIET_CLOUD_TEST_SECRET").expect("QUIET_CLOUD_TEST_SECRET") }
fn curl() -> Arc<dyn Http + Send + Sync> { Arc::new(UreqHttp::new(None)) }
fn unique(what: &str) -> String { format!("{what}{}", &uuid::Uuid::new_v4().simple().to_string()[..10]) }

fn temp(what: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("quiet-e2ee-staging-{what}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// One device: its own home (its keys, its state), signed in to the shared test account.
struct Pc { home: Home, root: PathBuf }

impl Pc {
    fn new(email: &str, name: &str) -> Pc {
        let home = Home::at(&temp(&format!("{name}-home")), &base());
        local::sign_in(&home, curl(), &format!("test:{}:{email}", secret()), "cli").unwrap();
        Pc { home, root: temp(name) }
    }
    fn run(&self) -> Run<'_> {
        Run { home: &self.home, http: curl(), token: self.home.token().unwrap(), user: self.home.load().user.unwrap().id, device: self.home.device().unwrap(), stop: None, app: local::app_header("e2e") }
    }
    fn api(&self) -> local::Api { self.run().api() }
    fn on(&self, key: &str, lib: &str) -> Link { local::turn_on(&self.home, &self.api(), key, &self.root, "Notes", Some(&format!("+{lib}"))).unwrap() }
    fn sync(&self, key: &str) -> Result<(), Error> {
        let link = self.home.load().link(key).cloned().unwrap();
        local::sync_folder(&self.run(), &link, &|| false, &|_, _, _, _| {}).map(|_| ())
    }
    fn write(&self, p: &str, s: &str) { Dir(self.root.clone()).write(p, s.as_bytes()).unwrap() }
    fn files(&self) -> BTreeMap<String, String> {
        let f = Dir(self.root.clone());
        f.list().unwrap().into_iter().filter(|l| !l.path.starts_with(".quiet")).map(|l| (l.path.clone(), String::from_utf8_lossy(&f.read(&l.path).unwrap()).into_owned())).collect()
    }
}

struct Yes(Mutex<Option<String>>);
impl PairUi for Yes {
    fn show(&self, _: &str) {}
    fn confirm(&self, digits: &str) -> bool { *self.0.lock().unwrap() = Some(digits.into()); true }
}

/// Everything the service keeps of `lib` that it hands back: every object reachable from the log's
/// commits by the envelopes' refs, the log, the library list.
fn dump(pc: &Pc, lib: &str) -> Vec<u8> {
    let token = pc.home.token().unwrap();
    let get = |path: &str| {
        let headers = vec![("Quiet-Protocol".into(), api::PROTOCOL.to_string()), ("Authorization".into(), format!("Bearer {token}"))];
        let r = curl().send(Request { method: "GET".into(), url: format!("{}{path}", base()), headers, body: None }).unwrap();
        assert!((200..300).contains(&r.status), "{path}: {}", r.status);
        r.body
    };
    let mut out = get(&format!("/v1/libraries/{lib}/log?limit=1000"));
    out.extend(get("/v1/libraries"));
    let log = pc.api().log(lib, 1000).unwrap();
    let mut todo: Vec<String> = log.commits.iter().map(|c| c.commit.clone()).collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) { continue }
        let b = get(&format!("/v1/objects/{id}"));
        let h = Header::parse(&b).unwrap_or_else(|e| panic!("{id} is not sealed: {e:?}"));
        todo.extend(h.refs);
        out.extend(b);
    }
    eprintln!("dump of {lib}: {} objects, {} bytes", seen.len(), out.len());
    out
}

fn holds(hay: &[u8], s: &str) -> bool {
    use base64::Engine;
    let utf16: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let b64 = base64::engine::general_purpose::STANDARD.encode(s.as_bytes());
    [s.as_bytes().to_vec(), utf16, b64.trim_end_matches('=').as_bytes().to_vec()].iter().any(|n| hay.windows(n.len()).any(|w| w == n.as_slice()))
}

#[test]
#[ignore]
fn encrypted_sync_end_to_end() {
    let email = format!("{}@test.quiet.md", unique("e2ee-"));
    let (secret_text, secret_name, secret_dir, folder_name) = (unique("绝密正文"), unique("秘密文件"), unique("计划"), unique("机密库"));
    let (later_text, plain_text) = (unique("撤销后写的"), unique("明文迁移"));
    // The device's name: in its sign-in session (shown for signing it out, cloud-e2ee.md §4), never in a library.
    let mac_name = fdl_core::store::device().label();
    if let Ok(p) = std::env::var("QUIET_E2E_MARKERS") {
        std::fs::write(p, [&secret_text, &secret_name, &secret_dir, &folder_name, &later_text, &plain_text].map(|s| s.as_str()).join("\n")).unwrap();
    }

    // A: the keys with nothing asked; an encrypted folder.
    let a = Pc::new(&email, "Mac");
    let dev = |p: &Pc| p.home.device().unwrap();
    assert_eq!(a.home.ensure_keys(&a.api(), &dev(&a)).unwrap(), Keys::Ready);
    let u = a.home.unlocked(&a.api()).unwrap().unwrap();
    let (lib, _) = a.api().create_encrypted(&u.lock().unwrap(), &folder_name).unwrap();
    a.write(&format!("{secret_dir}/{secret_name}.md"), &secret_text);
    a.write("b.md", "second");
    a.on("k", &lib.id);
    a.sync("k").unwrap();
    assert!(a.home.is_encrypted(&lib.id));

    // B: restored with the recovery words.
    let b = Pc::new(&email, "PC");
    assert_eq!(b.home.ensure_keys(&b.api(), &dev(&b)).unwrap(), Keys::NeedsDevice, "no escrow in a test: another device or the words");
    b.on("k", &lib.id);
    assert!(matches!(b.sync("k"), Err(Error::Locked(_))), "locked until it has the keys");
    // 导出恢复码 on A: a new code, shown once.
    let rk = RecoveryKey::parse(&a.home.new_recovery_words(&a.api(), false).unwrap()).unwrap();
    let ub = acc::recover(&b.api(), &rk, DeviceKeys::generate(&dev(&b).id), "PC").unwrap();
    b.home.keep_unlocked(ub);
    b.sync("k").unwrap();
    assert_eq!(a.files(), b.files(), "restored with the recovery key");
    eprintln!("recovery-key restore: ok");

    // C: let in by 允许 on A, the same four digits on both.
    let c = Pc::new(&email, "iPad");
    assert_eq!(c.home.ensure_keys(&c.api(), &dev(&c)).unwrap(), Keys::NeedsDevice);
    let (capi, cid) = (c.api(), dev(&c).id);
    let cui = Arc::new(Yes(Default::default()));
    let cui2 = cui.clone();
    let asking = std::thread::spawn(move || acc::request(&capi, DeviceKeys::generate(&cid), "iPad", &*cui2));
    let id = loop {
        if let Some(id) = a.home.join_requests(&a.api()).into_iter().next() { break id }
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    let aui = Yes(Default::default());
    acc::allow(&a.api(), &mut u.lock().unwrap(), &id, &aui).unwrap();
    a.home.note_trusted(&u.lock().unwrap());
    let uc = asking.join().unwrap().unwrap();
    assert_eq!(*aui.0.lock().unwrap(), *cui.0.lock().unwrap());
    let c_id = uc.device.id.clone();
    c.home.keep_unlocked(uc);
    c.on("k", &lib.id);
    c.sync("k").unwrap();
    assert_eq!(a.files(), c.files(), "paired by 允许");
    eprintln!("pairing: ok");

    // C removed from A: what A writes next, C can't read, neither with the keys it holds in memory nor after a restart.
    u.lock().unwrap().revoke(&a.api(), &c_id).unwrap();
    a.home.note_trusted(&u.lock().unwrap());
    a.write("after.md", &later_text);
    a.sync("k").unwrap();
    let r = c.sync("k");
    assert!(r.is_err(), "the removed device synced: {r:?}");
    assert!(!c.files().contains_key("after.md"));
    let c2 = Home::at(&c.home.data, &base());
    assert!(c2.unlocked(&c.api()).is_err(), "after a restart it can't unlock at all");
    b.sync("k").unwrap();
    assert_eq!(b.files()["after.md"], later_text, "the others carry on");
    eprintln!("removed device: ok ({r:?})");

    // A plaintext folder made on a device without keys (an older app, say), then joined from A:
    // A has the keys, so it encrypts the library, history and all, before anything of its own goes up.
    let q = Pc::new(&email, "Old");
    let plain = q.api().create("明文库").unwrap();
    q.write("p.md", &plain_text);
    local::turn_on(&q.home, &q.api(), "p", &q.root, "Plain", Some(&format!("+{}", plain.id))).unwrap();
    q.sync("p").unwrap();
    q.write("p.md", &format!("{plain_text} 2"));
    q.sync("p").unwrap();
    let before = q.api().log(&plain.id, 100).unwrap().commits.len();
    let p = Pc { home: Home::at(&a.home.data, &base()), root: temp("plain-on-a") };
    local::turn_on(&p.home, &p.api(), "p", &p.root, "Plain", Some(&format!("+{}", plain.id))).unwrap();
    p.sync("p").unwrap();
    assert!(p.home.is_encrypted(&plain.id), "encrypted before it synced");
    assert_eq!(p.api().log(&plain.id, 100).unwrap().commits.len(), before, "the history came along");
    assert_eq!(p.files()["p.md"], format!("{plain_text} 2"));
    p.write("p.md", &format!("{plain_text} 3"));
    p.sync("p").unwrap();
    assert!(q.sync("p").is_err(), "the device without keys can't write plaintext into it any more");
    eprintln!("migration: ok");

    // What the service hands back holds none of it.
    let mut all = dump(&a, &lib.id);
    all.extend(dump(&a, &plain.id));
    let commits: Vec<u8> = serde_json::to_vec(&a.api().log(&lib.id, 1000).unwrap().commits.iter().map(|c| (&c.device_name, &c.message)).collect::<Vec<_>>()).unwrap();
    assert!(!holds(&commits, &mac_name), "the log shows device names");
    for s in [&secret_text, &secret_name, &secret_dir, &folder_name, &mac_name, &later_text, &plain_text] {
        assert!(!holds(&all, s), "{s} is on the service");
    }
    eprintln!("no plaintext in what the service keeps: ok");
}
