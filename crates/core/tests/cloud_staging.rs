//! Cloud sync end to end against a deployed service (staging), through the
//! system curl like the app. Ignored by default; run with
//!
//! ```sh
//! QUIET_CLOUD_BASE=https://staging.api.quiet.md \
//! QUIET_CLOUD_TEST_SECRET="$(cat ~/.config/quiet/staging-test-secret)" \
//!   cargo test --release -p fdl_core --test cloud_staging -- --ignored --test-threads 4
//! ```
//!
//! Every test signs in as a fresh `…@test.quiet.md` account (the service's
//! test sign-in, staging only) and syncs temporary folders.

use fdl_core::remote::cloud::api::{self, Library, NewLibrary, SignedIn};
use fdl_core::remote::cloud::{QuietCloud, Session};
use fdl_core::remote::engine::{self, Dir, Folder, KeepBoth, Options, State};
use fdl_core::remote::{Error, Http, Request, Response, Result, SyncRemote, UreqHttp, blob_sha};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn base() -> String { std::env::var("QUIET_CLOUD_BASE").expect("QUIET_CLOUD_BASE") }
fn secret() -> String { std::env::var("QUIET_CLOUD_TEST_SECRET").expect("QUIET_CLOUD_TEST_SECRET") }

fn curl() -> Arc<dyn Http + Send + Sync> { Arc::new(UreqHttp::new(None)) }

fn unique(what: &str) -> String { format!("{what}-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]) }

/// Calls the API directly (for what QuietCloud doesn't do: sign-in, libraries).
fn call(http: &dyn Http, token: Option<&str>, method: &str, path: &str, body: Option<serde_json::Value>) -> Response {
    let mut headers = vec![("Quiet-Protocol".into(), "1".into()), ("Content-Type".into(), "application/json".into())];
    if let Some(t) = token { headers.push(("Authorization".into(), format!("Bearer {t}"))) }
    http.send(Request { method: method.into(), url: format!("{}{path}", base()), headers, body: body.map(|b| b.to_string().into_bytes()) }).unwrap()
}

struct Account { token: String }

fn sign_in(email: &str) -> Account {
    let r = call(&*curl(), None, "POST", "/v1/auth/google", Some(serde_json::json!({
        "id_token": format!("test:{}:{email}", secret()), "device_id": "e2e", "device_name": "e2e", "platform": "cli",
    })));
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let s: SignedIn = serde_json::from_slice(&r.body).unwrap();
    Account { token: s.token }
}

impl Account {
    fn library(&self) -> String {
        let r = call(&*curl(), Some(&self.token), "POST", "/v1/libraries", Some(serde_json::to_value(NewLibrary { name: unique("e2e"), format: api::FORMAT, ..Default::default() }).unwrap()));
        assert_eq!(r.status, 201, "{}", String::from_utf8_lossy(&r.body));
        serde_json::from_slice::<Library>(&r.body).unwrap().id
    }
    fn remote(&self, lib: &str, device: &str, http: Arc<dyn Http + Send + Sync>) -> QuietCloud {
        let s = Session { base: base(), token: self.token.clone(), device_id: format!("dev-{device}"), device_name: device.into(), app: "0.0.0/e2e".into() };
        QuietCloud::new(http, s, lib)
    }
}

fn temp(what: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("quiet-cloud-e2e-{}", unique(what)));
    std::fs::create_dir_all(&p).unwrap();
    p
}

struct Dev { root: PathBuf, state: PathBuf, remote: QuietCloud }

impl Drop for Dev {
    fn drop(&mut self) { for d in [&self.root, &self.state] { let _ = std::fs::remove_dir_all(d); } }
}

impl Dev {
    fn new(acct: &Account, lib: &str, name: &str) -> Dev { Dev::with(acct, lib, name, curl()) }
    fn with(acct: &Account, lib: &str, name: &str, http: Arc<dyn Http + Send + Sync>) -> Dev {
        Dev { root: temp(name), state: temp(&format!("{name}-state")), remote: acct.remote(lib, name, http) }
    }
    fn write(&self, p: &str, s: &[u8]) { Dir(self.root.clone()).write(p, s).unwrap() }
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let f = Dir(self.root.clone());
        f.list().unwrap().into_iter().filter(|l| engine::marked_folder(&l.path).is_none()).map(|l| (l.path.clone(), f.read(&l.path).unwrap())).collect()
    }
    fn sync(&self) -> Result<engine::Outcome> { self.sync_first(engine::First::Merge) }
    fn sync_first(&self, first: engine::First) -> Result<engine::Outcome> {
        if !self.state.join("github.json").exists() { State::new("", "main").save(&self.state).unwrap() }
        let copy = |p: &str| format!("{p}.conflict");
        let msg = |paths: &[String]| engine::titles(paths).join(", ");
        let mut o = Options::new(&copy, &msg);
        o.merger = &KeepBoth;
        o.first = first;
        o.retries = 10;
        o.too_large = api::MAX_FILE_BYTES;
        engine::sync(&Dir(self.root.clone()), &self.remote, &self.state, &o)
    }
}

#[test]
#[ignore]
fn two_devices_sync() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("two")));
    let lib = acct.library();
    let (a, b) = (Dev::new(&acct, &lib, "Mac"), Dev::new(&acct, &lib, "PC"));
    a.write("周报.md", b"a1");
    a.write("项目/计划.md", b"p1");
    a.write(".assets/图.png", &[0, 1, 2, 255]);
    assert_eq!(a.sync().unwrap().uploaded.len(), 3);
    assert_eq!(b.sync().unwrap().downloaded.len(), 3);
    assert_eq!(a.files(), b.files());
    a.write("周报.md", b"a2");
    b.write("新.md", b"n");
    std::fs::remove_file(b.root.join("项目/计划.md")).unwrap();
    a.sync().unwrap();
    b.sync().unwrap();
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().keys().cloned().collect::<Vec<_>>(), [".assets/图.png", "周报.md", "新.md"]);
    // 项目, emptied on the PC, is a folder still, on both (engine::FOLDER_MARK).
    assert!(a.root.join("项目").is_dir() && b.root.join("项目").is_dir());
    // Both change one file: nothing is lost.
    a.write("周报.md", b"mine");
    b.write("周报.md", b"yours");
    a.sync().unwrap();
    assert_eq!(b.sync().unwrap().conflicts.len(), 1);
    a.sync().unwrap();
    assert_eq!(a.files()["周报.md"], b"yours");
    assert_eq!(b.files()["周报.md.conflict"], b"mine");
}

/// An Obsidian vault's attachments/ (pictures and PDFs outside .assets) and an empty folder
/// reach the other device through the real service; the folder removed goes there too; and the
/// device's 上次使用 moves on as it syncs (it was written at most once an hour).
#[test]
#[ignore]
fn attachments_and_empty_folders_come_along() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("vault")));
    let lib = acct.library();
    let (a, b) = (Dev::new(&acct, &lib, "Mac"), Dev::new(&acct, &lib, "CLI"));
    let png = [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 255];
    a.write("Notes/Page.md", b"![](../attachments/a%20b.png) ![[shot.png]]");
    a.write("attachments/a b.png", &png);
    a.write("attachments/shot.png", &png[2..]);
    a.write("attachments/paper.pdf", b"%PDF-1.4");
    a.write("node_modules/x/readme.md", b"no");
    std::fs::create_dir_all(a.root.join("空的")).unwrap();
    a.sync().unwrap();
    b.sync().unwrap();
    assert_eq!(b.files(), a.files().into_iter().filter(|(p, _)| !p.starts_with("node_modules/")).collect::<BTreeMap<_, _>>());
    assert_eq!(b.files()["attachments/a b.png"], png);
    assert!(b.root.join("空的").is_dir() && !b.root.join("node_modules").exists());
    std::fs::remove_dir(a.root.join("空的")).unwrap();
    a.sync().unwrap();
    b.sync().unwrap();
    assert!(!b.root.join("空的").exists());
    // 上次使用: the session's last_seen is recent (well within the hour the old throttle held it).
    let r = call(&*curl(), Some(&acct.token), "GET", "/v1/sessions", None);
    assert_eq!(r.status, 200);
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let seen = v["sessions"].as_array().unwrap().iter().filter_map(|s| s["last_seen"].as_i64()).max().unwrap();
    assert!(now - seen < 120_000, "last seen {} s ago", (now - seen) / 1000);
}

/// 0.2.3's web opened a computer's new library while its first upload was going and put
/// `.quiet/format.json` there first: the computer then found "files on both sides" and stopped
/// to ask, so the web and the phone showed the folder empty. Now it goes on, nothing sent again.
#[test]
#[ignore]
fn a_marker_put_there_first_doesnt_stop_the_first_upload() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("marker")));
    let lib = acct.library();
    let web = Dev::new(&acct, &lib, "Chrome on macOS");
    web.remote.commit("main", None, &[(".quiet/format.json".into(), Some(br#"{"format":6,"id":"web"}"#.to_vec()))], "").unwrap();
    let mac = Dev::new(&acct, &lib, "MacBook Pro");
    mac.write(".quiet/format.json", br#"{"format":6,"id":"mac"}"#);
    mac.write("周报.md", b"a1");
    mac.write("项目/计划.xml", b"p1");
    mac.write(".assets/图.png", &[0, 1, 2, 255]);
    let o = mac.sync_first(engine::First::Ask).unwrap();
    assert!(!o.needs_choice && o.commit.is_some(), "{o:?}");
    let phone = Dev::new(&acct, &lib, "iPhone");
    phone.sync().unwrap();
    assert_eq!(phone.files().keys().filter(|p| !p.starts_with(".quiet/")).cloned().collect::<Vec<_>>(), [".assets/图.png", "周报.md", "项目/计划.xml"]);
    // A device that only opened the library puts nothing there.
    let lib2 = acct.library();
    let web2 = Dev::new(&acct, &lib2, "Chrome on macOS");
    web2.write(".quiet/format.json", br#"{"format":6,"id":"web2"}"#);
    assert!(web2.sync().unwrap().commit.is_none());
    assert_eq!(web2.remote.head("main").unwrap(), None);
}

/// A slow, flaky link (the proxy at `QUIET_SLOW_PROXY`, e.g. 30 KB/s with connections cut at
/// random): a first upload and a first download of pictures still finish, each try going on
/// from where the last got to. Run with the proxy from the slow-link notes; takes minutes.
#[test]
#[ignore]
fn a_slow_flaky_link_still_gets_there() {
    let Ok(proxy) = std::env::var("QUIET_SLOW_PROXY") else { return };
    let acct = sign_in(&format!("{}@test.quiet.md", unique("slow")));
    let lib = acct.library();
    let slow = || Arc::new(UreqHttp::new(Some(&proxy))) as Arc<dyn Http + Send + Sync>;
    let (a, b) = (Dev::with(&acct, &lib, "Mac", slow()), Dev::with(&acct, &lib, "iPhone", slow()));
    let pic = |i: usize| -> Vec<u8> { (0..150 * 1024).map(|j| ((i * 7919 + j * 31) % 251) as u8).collect() };
    for i in 0..40 { a.write(&format!(".assets/p{i:02}.png"), &pic(i)) }
    for i in 0..20 { a.write(&format!("文档{i:02}.md"), format!("第 {i} 篇").as_bytes()) }
    let until = |d: &Dev, what: &str| {
        let t = std::time::Instant::now();
        for n in 1..=40 {
            match d.sync() {
                Ok(_) => { eprintln!("{what}: done after {n} tries, {} s", t.elapsed().as_secs()); return }
                Err(e) => { eprintln!("{what}: try {n} failed after {} s: {e}", t.elapsed().as_secs()); std::thread::sleep(std::time::Duration::from_secs(2)) }
            }
        }
        panic!("{what} never finished");
    };
    until(&a, "upload");
    until(&b, "download");
    assert_eq!(a.files().into_iter().filter(|(p, _)| !p.starts_with(".quiet/")).collect::<BTreeMap<_, _>>(), b.files().into_iter().filter(|(p, _)| !p.starts_with(".quiet/")).collect::<BTreeMap<_, _>>());
}

/// On that slow link, a pause pressed in the middle of a first upload stops it within a second
/// (0.2.3 went on to the end), and the next try sends only what didn't get there.
#[test]
#[ignore]
fn a_pause_on_a_slow_link_takes_hold_within_a_second() {
    let Ok(proxy) = std::env::var("QUIET_SLOW_PROXY") else { return };
    let acct = sign_in(&format!("{}@test.quiet.md", unique("pause")));
    let lib = acct.library();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut a = Dev::with(&acct, &lib, "Windows", Arc::new(UreqHttp::new(Some(&proxy))));
    a.remote = acct.remote(&lib, "Windows", Arc::new(UreqHttp::new(Some(&proxy)))).with_stop(Some(stop.clone()));
    for i in 0..20 { a.write(&format!(".assets/p{i:02}.png"), &(0..150 * 1024).map(|j| ((i * 131 + j * 7) % 251) as u8).collect::<Vec<u8>>()) }
    let pressed = Arc::new(Mutex::new(None));
    let (s, p) = (stop.clone(), pressed.clone());
    std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(20)); *p.lock().unwrap() = Some(std::time::Instant::now()); s.store(true, Ordering::SeqCst) });
    let r = a.sync();
    let after = pressed.lock().unwrap().expect("still uploading after 20 s").elapsed();
    eprintln!("paused after {} ms: {r:?}", after.as_millis());
    assert!(r.is_err() && after < std::time::Duration::from_secs(1), "{} ms", after.as_millis());
    stop.store(false, Ordering::SeqCst);
    assert!((0..20).any(|_| a.sync().is_ok()), "never finished after the pause");
}

#[test]
#[ignore]
fn concurrent_devices_converge() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("race")));
    let lib = acct.library();
    let devs: Vec<Dev> = (0..3).map(|i| Dev::new(&acct, &lib, &format!("d{i}"))).collect();
    std::thread::scope(|s| {
        for (i, d) in devs.iter().enumerate() {
            s.spawn(move || for round in 0..4 {
                d.write(&format!("d{i}/r{round}.md"), format!("{i}-{round}").as_bytes());
                d.write("shared.md", format!("{i}-{round}").as_bytes());
                loop {
                    match d.sync() {
                        Ok(_) => break,
                        Err(Error::RateLimited { .. }) => std::thread::sleep(std::time::Duration::from_secs(2)),
                        Err(e) => panic!("{e}"),
                    }
                }
            });
        }
    });
    for d in &devs { d.sync().unwrap(); }
    for d in &devs { d.sync().unwrap(); }
    // Conflict copies stay on the device that found them; everything else is the same everywhere.
    let synced = |d: &Dev| -> BTreeMap<String, Vec<u8>> { d.files().into_iter().filter(|(p, _)| !p.ends_with(".conflict")).collect() };
    let f0 = synced(&devs[0]);
    for d in &devs[1..] { assert_eq!(synced(d), f0) }
    // No write was lost: every device's last version of shared.md is somewhere.
    let all: Vec<Vec<u8>> = devs.iter().flat_map(|d| d.files().into_iter().filter(|(p, _)| p.starts_with("shared.md")).map(|(_, b)| b)).collect();
    for i in 0..3 { assert!(all.contains(&format!("{i}-3").into_bytes()), "device {i}'s last write") }
    for i in 0..3 { for r in 0..4 { assert!(f0.contains_key(&format!("d{i}/r{r}.md")), "d{i}/r{r}") } }
}

/// Curl that drops the connection after `left` more requests, until healed.
struct Flaky { inner: UreqHttp, left: AtomicUsize, puts: AtomicUsize }
impl Http for Flaky {
    fn send(&self, req: Request) -> Result<Response> {
        if self.left.load(Ordering::SeqCst) == 0 { return Err(Error::Offline("unplugged".into())) }
        self.left.fetch_sub(1, Ordering::SeqCst);
        // An upload, or the last part going up with the head move.
        if req.url.ends_with("/objects/upload") || req.url.ends_with("/commit") { self.puts.fetch_add(1, Ordering::SeqCst); }
        if std::env::var_os("E2E_TRACE").is_some() { eprintln!("{} {}", req.method, req.url) }
        self.inner.send(req)
    }
}

#[test]
#[ignore]
fn an_interrupted_upload_resumes_without_starting_over() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("resume")));
    let lib = acct.library();
    let flaky = Arc::new(Flaky { inner: UreqHttp::new(None), left: AtomicUsize::new(usize::MAX), puts: AtomicUsize::new(0) });
    let a = Dev::with(&acct, &lib, "Mac", flaky.clone());
    for i in 0..100 { a.write(&format!("f{i:03}.md"), format!("file {i}").as_bytes()); }
    // 100 blobs, a tree and a commit go up 40 to a request: three uploads.
    // The network goes after the head, the missing check and the first upload.
    flaky.left.store(3, Ordering::SeqCst);
    assert!(matches!(a.sync(), Err(Error::Offline(_))));
    assert_eq!(flaky.puts.load(Ordering::SeqCst), 1);
    flaky.left.store(usize::MAX, Ordering::SeqCst);
    a.sync().unwrap();
    // The 40 that went up aren't sent again: two more requests with objects (the last one moves the head), not three.
    assert_eq!(flaky.puts.load(Ordering::SeqCst), 3, "uploaded again what was there");
    let b = Dev::new(&acct, &lib, "PC");
    b.sync().unwrap();
    assert_eq!(a.files(), b.files());
}

#[test]
#[ignore]
fn big_files_go_in_chunks() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("big")));
    let lib = acct.library();
    let a = Dev::new(&acct, &lib, "Mac");
    let big: Vec<u8> = (0..40u32 * 1024 * 1024 + 7).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
    a.write(".assets/视频.mov", &big);
    a.sync().unwrap();
    let b = Dev::new(&acct, &lib, "PC");
    b.sync().unwrap();
    let got = &b.files()[".assets/视频.mov"];
    assert_eq!(got.len(), big.len());
    assert_eq!(blob_sha(got), blob_sha(&big));
}

#[test]
#[ignore]
fn a_full_account_says_so() {
    let acct = sign_in(&format!("quota-2000+{}@test.quiet.md", unique("q")));
    let lib = acct.library();
    let a = Dev::new(&acct, &lib, "Mac");
    a.write("small.md", b"fits");
    a.sync().unwrap();
    a.write("large.md", &vec![b'x'; 5000]);
    let r = a.sync();
    assert!(matches!(r, Err(Error::Quota(_))), "expected quota, got {r:?}");
    // What did go up is intact.
    let b = Dev::new(&acct, &lib, "PC");
    b.sync().unwrap();
    assert_eq!(b.files().keys().collect::<Vec<_>>(), ["small.md"]);
}

#[test]
#[ignore]
fn accounts_are_apart() {
    let a = sign_in(&format!("{}@test.quiet.md", unique("alice")));
    let e = sign_in(&format!("{}@test.quiet.md", unique("eve")));
    let lib = a.library();
    let d = Dev::new(&a, &lib, "Mac");
    d.write("secret.md", b"only alice");
    d.sync().unwrap();
    let eve = e.remote(&lib, "Eve", curl());
    assert!(matches!(eve.head("main"), Err(Error::NotFound(_))));
    assert!(matches!(eve.blob(&blob_sha(b"only alice")), Err(Error::NotFound(_))));
    let r = call(&*curl(), Some(&e.token), "GET", "/v1/libraries", None);
    assert!(!String::from_utf8_lossy(&r.body).contains(&lib));
    // A made-up token, a signed-out one.
    assert_eq!(call(&*curl(), Some("qs_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), "GET", "/v1/me", None).status, 401);
    assert_eq!(call(&*curl(), Some(&e.token), "POST", "/v1/auth/logout", None).status, 200);
    assert_eq!(call(&*curl(), Some(&e.token), "GET", "/v1/me", None).status, 401);
}

/// The service's latency, for the report.
#[test]
#[ignore]
fn timings() {
    let acct = sign_in(&format!("{}@test.quiet.md", unique("time")));
    let lib = acct.library();
    let a = Dev::new(&acct, &lib, "Mac");
    let times = Mutex::new(vec![]);
    for i in 0..5 {
        a.write("x.md", format!("{i}").as_bytes());
        let t = std::time::Instant::now();
        a.sync().unwrap();
        times.lock().unwrap().push(t.elapsed().as_millis());
    }
    let t = std::time::Instant::now();
    a.sync().unwrap();
    eprintln!("edit-and-sync ms: {:?}; nothing-to-do sync: {} ms", times.lock().unwrap(), t.elapsed().as_millis());
}
