//! The worker against [`FakeCloud`], beside a desktop syncing the same
//! library the desktop's way (`local::sync_folder`).

use super::*;
use fdl_core::remote::cloud::FakeCloud;
use fdl_core::remote::cloud::local::{sign_in, sync_folder, turn_on};
use fdl_core::remote::{Request, Response};

const BASE: &str = "https://app.fake.test";

/// Removed when it drops: bind it (`&temp(..)` in a call would go at the end of that statement).
fn temp(what: &str) -> vfs::TestDir { vfs::TestDir::new(&format!("quiet-web-sync-{what}")) }

/// The browser: the session cookie goes with every request (as a token, to the fake).
struct Cookie { cloud: Arc<FakeCloud>, token: String }
impl Http for Cookie {
    fn send(&self, mut req: Request) -> Result<Response> {
        assert!(!req.headers.iter().any(|(k, _)| k == "Authorization"), "the web client never sends a token");
        req.headers.push(("Authorization".into(), format!("Bearer {}", self.token)));
        self.cloud.send(req)
    }
}

fn doc(paras: &[&str]) -> String { format!("<title>Note</title>\n{}", paras.iter().map(|p| format!("<p>{p}</p>\n")).collect::<String>()) }

struct Setup { cloud: Arc<FakeCloud>, web: Worker, desk: Home, desk_root: vfs::TestDir, lib: Library, _dirs: [vfs::TestDir; 3] }

/// A desktop with a library of one note, and the browser with it open and synced.
fn setup() -> Setup {
    let cloud = Arc::new(FakeCloud::new());
    let desk_home = temp("desk-home");
    let desk = Home::at(&desk_home, BASE);
    sign_in(&desk, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let desk_root = temp("desk");
    Dir(desk_root.to_path_buf()).write("note.xml", doc(&["one", "two", "three"]).as_bytes()).unwrap();
    let link = turn_on(&desk, &desk.api(cloud.clone(), "macos"), "k", &desk_root, "Notes", None).unwrap();
    desk_sync(&cloud, &desk, &link);
    let token = cloud.sign_in("a@example.com");
    let (web_data, web_root) = (temp("web-data"), temp("web-root"));

    let mut web = Worker::new(&web_data, &web_root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token }), "Chrome on macOS").unwrap();
    let (_, _, libs) = web.boot().unwrap();
    let lib = libs.into_iter().find(|l| l.name == "Notes").unwrap();
    web.open(&lib).unwrap();
    let s = web.sync(&lib.id, false, None, &|_| {});
    assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}");
    Setup { cloud, web, desk, desk_root, lib, _dirs: [desk_home, web_data, web_root] }
}

fn desk_sync(cloud: &Arc<FakeCloud>, desk: &Home, link: &Link) {
    let c = desk.load();
    let run = Run { home: desk, http: cloud.clone(), token: desk.token().unwrap(), user: c.user.unwrap().id, device: Device { id: "mac".into(), name: "Mac".into() }, stop: None, app: local::app_header("test") };
    sync_folder(&run, link, &|| false, &|_, _, _, _| {}).unwrap();
}

impl Setup {
    fn path(&self) -> PathBuf { self.web.opened[0].path.join("note.xml") }
    fn web_note(&self) -> String { vfs::read_to_string(self.path()).unwrap() }
    fn desk_note(&self) -> String { vfs::read_to_string(self.desk_root.join("note.xml")).unwrap() }
    fn desk_write(&self, s: &str) { vfs::write(self.desk_root.join("note.xml"), s).unwrap(); self.desk_sync() }
    fn desk_sync(&self) { desk_sync(&self.cloud, &self.desk, &self.desk.load().link("k").cloned().unwrap()) }
    fn edit(&mut self, ver: u64, s: Option<&str>) { self.web.apply(vec![Edit { path: self.path(), ver, bytes: s.map(|s| s.as_bytes().to_vec()), dir: false }]).unwrap() }
}

/// Signing out that left copies behind but not whose they were (the account cleared, a library's
/// folder not yet): whoever signs in next starts without them.
#[test]
fn copies_of_nobody_known_go_when_someone_signs_in() {
    let cloud = Arc::new(FakeCloud::new());
    let (data, root) = (temp("web-data"), temp("web-root"));
    let web = |who: &str| Worker::new(&data, &root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token: cloud.sign_in(who) }), "Chrome on macOS").unwrap();
    let mut a = web("a@example.com");
    a.boot().unwrap();
    let lib = Library { id: "l_a".into(), name: "A's notes".into(), format: 6, head: None, created: 0, updated: 0, bytes: 0, files: 0 , ..Default::default() };
    let folder = a.open(&lib).unwrap().path;
    vfs::write(folder.join("note.xml"), doc(&["a's"])).unwrap();
    a.home.update(|c| c.user = None).unwrap();
    let mut b = web("b@example.com");
    b.boot().unwrap();
    assert!(b.opened.is_empty());
    assert!(!folder.fs_exists());
}

#[test]
fn a_library_opens_and_edits_go_both_ways() {
    let mut s = setup();
    assert_eq!(s.web_note(), doc(&["one", "two", "three"]));
    assert_eq!(s.web.ver(&s.path()), 1, "the first download is the worker's change");
    // The page edits; it goes up in one request, and the desktop takes it.
    s.edit(1, Some(&doc(&["one", "two", "three", "four"])));
    assert!(s.web.for_page(vec![s.path()]).is_empty(), "the page's own edit isn't sent back");
    let before = s.cloud.requests().len();
    assert!(matches!(s.web.sync(&s.lib.id, true, None, &|_| {}).state, SyncState::Synced { .. }));
    assert_eq!(s.cloud.requests()[before..].iter().filter(|(m, _)| m == "POST").count(), 1);
    s.desk_sync();
    assert_eq!(s.desk_note(), doc(&["one", "two", "three", "four"]));
    // The desktop edits; the worker takes it under a new generation, for the page.
    s.desk_write(&doc(&["zero", "one", "two", "three", "four"]));
    let r = s.web.sync(&s.lib.id, false, None, &|_| {});
    assert_eq!(r.changed, 1);
    assert_eq!(s.web_note(), doc(&["zero", "one", "two", "three", "four"]));
    assert_eq!(s.web.for_page(vec![s.path()]), vec![s.path()]);
    assert!(s.web.ver(&s.path()) > 1);
}

#[test]
fn an_edit_that_crossed_a_change_is_merged_with_it() {
    let mut s = setup();
    s.desk_write(&doc(&["one", "two", "THREE"]));
    s.web.sync(&s.lib.id, false, None, &|_| {});
    let g = s.web.ver(&s.path());
    // The page was still on generation 1 when it typed in the first paragraph.
    s.edit(1, Some(&doc(&["ONE", "two", "three"])));
    assert_eq!(s.web_note(), doc(&["ONE", "two", "THREE"]));
    assert_eq!(s.web.for_page(vec![s.path()]), vec![s.path()], "the merge goes back to the page");
    // On the generation it has, an edit is taken as it is.
    s.edit(g, Some(&doc(&["ONE", "2", "THREE"])));
    assert_eq!(s.web_note(), doc(&["ONE", "2", "THREE"]));
    assert!(s.web.for_page(vec![s.path()]).is_empty());
    // Once the page has it, older generations are forgotten.
    s.web.ack(g);
    assert!(s.web.replaced.is_empty());
}

#[test]
fn an_edit_that_crossed_a_change_of_the_same_paragraph_keeps_a_record() {
    let mut s = setup();
    s.desk_write(&doc(&["one", "two from the Mac", "three"]));
    s.web.sync(&s.lib.id, false, None, &|_| {});
    s.edit(1, Some(&doc(&["one", "two from the browser", "three"])));
    assert_eq!(s.web_note(), doc(&["one", "two from the browser", "three"]));
    let records = conflict::load(&s.web.home.data, &s.lib.id, "note.xml");
    assert_eq!(records.len(), 1);
    assert!(String::from_utf8_lossy(&records[0].1.theirs).contains("two from the Mac"));
    assert_eq!(records[0].1.theirs_device, "Mac");
    // The record and the file both go to the page.
    let page = s.web.for_page(vec![s.path(), records[0].0.clone()]);
    assert!(page.contains(&records[0].0) && page.contains(&s.path()));
}

#[test]
fn removing_a_file_the_other_device_just_changed_keeps_the_change() {
    let mut s = setup();
    s.desk_write(&doc(&["one", "two", "three", "more"]));
    s.web.sync(&s.lib.id, false, None, &|_| {});
    s.edit(1, None);
    assert_eq!(s.web_note(), doc(&["one", "two", "three", "more"]));
    assert_eq!(s.web.for_page(vec![]), vec![s.path()]);
    // Removed on the generation it has, it goes, and the desktop's goes too.
    let g = s.web.ver(&s.path());
    s.edit(g, None);
    assert!(!s.path().fs_exists());
    s.web.sync(&s.lib.id, true, None, &|_| {});
    s.desk_sync();
    assert!(!s.desk_root.join("note.xml").fs_exists());
}

#[test]
fn libraries_open_under_their_own_names_and_close() {
    let mut s = setup();
    let token = s.cloud.sign_in("a@example.com");
    let other = s.cloud.create_library(&token, "Notes");
    let libs = s.web.account().unwrap().1;
    let o = s.web.open(libs.iter().find(|l| l.id == other).unwrap()).unwrap();
    assert_eq!(o.path.file_name().unwrap(), "Notes (2)");
    assert!(s.web.private(&s.web.home.dir().join("web").join("opened.json")));
    assert!(!s.web.private(&o.path.join("a.xml")));
    s.web.close(&other).unwrap();
    assert!(!o.path.fs_exists());
    assert_eq!(s.web.opened.len(), 1);
    // A worker made again (the page reloaded) has what was open.
    let w = Worker::new(&s.web.home.data, &s.web.root, BASE, s.web.http.clone(), "Chrome").unwrap();
    assert_eq!(w.opened, s.web.opened);
    assert_eq!(w.device.id, s.web.device.id);
}

#[test]
fn a_session_that_ran_out_says_so() {
    let cloud = Arc::new(FakeCloud::new());
    let (lapsed_data, lapsed_root) = (temp("lapsed-data"), temp("lapsed-root"));

    let mut web = Worker::new(&lapsed_data, &lapsed_root, BASE, Arc::new(Cookie { cloud, token: "qs_gone".into() }), "Chrome").unwrap();
    assert!(matches!(web.boot(), Err(Error::Auth(_))));
}

/// The session ended (cloud-security-review.md D1): before the copies go, the worker can say
/// which files haven't reached the cloud, without the service, and zip them to download.
#[test]
fn what_would_be_lost_is_known_offline_and_zipped() {
    let mut s = setup();
    let local = temp("local");
    assert!(s.web.unsynced_in(&local).is_empty(), "all synced");
    s.edit(1, Some(&doc(&["one", "two", "three", "mine"])));
    let new = s.web.opened[0].path.join("new.md");
    s.web.apply(vec![Edit { path: new.clone(), ver: 0, bytes: Some(b"# new".to_vec()), dir: false }]).unwrap();
    // The browser's own folders count, the guides don't.
    Dir(local.join("Drafts")).write("a.md", b"draft").unwrap();
    Dir(local.join(fdl_core::guides::folder_name(false))).write("Welcome.xml", b"guide").unwrap();
    // A library's own records aren't the person's files: neither listed nor zipped.
    Dir(local.join("Drafts")).write(".quiet/meta/abc/device.json", b"{}").unwrap();
    s.web.apply(vec![Edit { path: s.web.opened[0].path.join(".quiet/meta/abc/device.json"), ver: 0, bytes: Some(b"{}".to_vec()), dir: false }]).unwrap();
    // Signed out elsewhere: the service says no, the list is the same.
    s.web.http = Arc::new(Cookie { cloud: s.cloud.clone(), token: "qs_revoked".into() });
    assert!(s.web.sync(&s.lib.id, true, None, &|_| {}).signed_out);
    let left = s.web.unsynced_in(&local);
    let mut want = vec![s.path(), new, local.join("Drafts").join("a.md")];
    want.sort();
    assert_eq!(left, want);
    let z = s.web.zip_of(&left);
    assert_eq!(&z[..4], b"PK\x03\x04");
    // Named from their folders, not where this browser keeps them; dated.
    let names: Vec<String> = left.iter().filter_map(|p| p.strip_prefix(&s.web.root).ok()).map(|p| p.to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(names.len(), 2);
    for n in &names { assert!(n.starts_with("Notes/") && z.windows(n.len()).any(|w| w == n.as_bytes()), "{n}"); }
    let root = s.web.root.to_string_lossy().trim_start_matches('/').to_string();
    assert!(!z.windows(root.len()).any(|w| w == root.as_bytes()));
    assert_ne!(u16::from_le_bytes([z[12], z[13]]), 0, "a date");
    assert_eq!(u16::from_le_bytes([z[z.len() - 12], z[z.len() - 11]]), 3, "three entries");
    // Synced again (signed in again), nothing is left.
    let token = s.cloud.sign_in("a@example.com");
    s.web.http = Arc::new(Cookie { cloud: s.cloud.clone(), token });
    assert!(!s.web.sync(&s.lib.id, false, None, &|_| {}).signed_out);
    assert_eq!(s.web.unsynced_in(Path::new("/nowhere")), Vec::<PathBuf>::new());
}

#[test]
fn a_stored_zip_has_the_names_and_checksums() {
    // 2026-12-05 07:46:30 here.
    let t = fdl_core::time::local_to_unix(2026, 12, 5, 7, 46) as u64 + 30;
    let z = zip_stored(&[ZipFile { name: "笔记/a.md".into(), bytes: b"123456789".to_vec(), time: t }, ZipFile { name: "b.md".into(), bytes: vec![], time: 0 }]);
    // The first entry's CRC-32 of "123456789" is the standard check value.
    assert_eq!(u32::from_le_bytes(z[14..18].try_into().unwrap()), 0xCBF4_3926);
    assert_eq!(&z[30..30 + "笔记/a.md".len()], "笔记/a.md".as_bytes());
    // Its time, local, as MS-DOS has it: 07:46:30 on 2026-12-05.
    let (time, date) = (u16::from_le_bytes([z[10], z[11]]), u16::from_le_bytes([z[12], z[13]]));
    assert_eq!((time >> 11, (time >> 5) & 63, (time & 31) * 2), (7, 46, 30));
    assert_eq!(((date >> 9) + 1980, (date >> 5) & 15, date & 31), (2026, 12, 5));
    if let Ok(dir) = std::env::var("QUIET_ZIP_OUT") { std::fs::write(format!("{dir}/t.zip"), &z).unwrap() }
}

#[test]
fn a_first_download_comes_in_steps_and_a_reload_goes_on_from_there() {
    let cloud = Arc::new(FakeCloud::new());
    let desk_home = temp("desk-home");
    let desk = Home::at(&desk_home, BASE);
    sign_in(&desk, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let desk_root = temp("desk");
    // 450 pictures of 64 KB: three batches of the first download (200 files a batch).
    for i in 0..450 { Dir(desk_root.to_path_buf()).write(&format!(".assets/p{i:03}.png"), &vec![i as u8; 64 << 10]).unwrap(); }
    Dir(desk_root.to_path_buf()).write("note.xml", doc(&["one"]).as_bytes()).unwrap();
    let link = turn_on(&desk, &desk.api(cloud.clone(), "macos"), "k", &desk_root, "Pictures", None).unwrap();
    desk_sync(&cloud, &desk, &link);
    let (data, root) = (temp("web-data"), temp("web-root"));
    let browser = || Worker::new(&data, &root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token: cloud.sign_in("a@example.com") }), "Chrome on macOS").unwrap();
    let mut web = browser();
    let (_, _, libs) = web.boot().unwrap();
    let lib = libs.into_iter().find(|l| l.name == "Pictures").unwrap();
    let path = web.open(&lib).unwrap().path;
    let count = || files_under(&path).len();
    // Out of time at once: one batch a step, its progress heard, then the script's turn.
    let heard = RefCell::new(vec![]);
    let s = web.sync(&lib.id, false, Some(0), &|s| heard.borrow_mut().push(s.clone()));
    assert!(s.more, "{s:?}");
    assert!(matches!(s.state, SyncState::Syncing { phase: Phase::FirstDownload, total: 451, .. }), "{:?}", s.state);
    let first = count();
    assert!(first > 0 && first < 451, "{first}");
    assert!(heard.borrow().iter().any(|s| matches!(s, SyncState::Syncing { bytes: Some((b, all)), .. } if *b > 0 && *b < *all)), "byte progress: {:?}", heard.borrow().last());
    // The tab reloads: a new worker on what was kept goes on, fetching nothing twice.
    drop(web);
    let mut web = browser();
    web.boot().unwrap();
    let asked = cloud.requests().len();
    let mut steps = 0;
    loop {
        let s = web.sync(&lib.id, false, Some(0), &|_| {});
        steps += 1;
        if !s.more { assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}"); break }
        assert!(steps < 10);
    }
    assert!(steps >= 2, "more than one step after the reload");
    assert_eq!(count(), 451);
    for i in 0..450 { assert_eq!(vfs::read(path.join(format!(".assets/p{i:03}.png"))).unwrap(), vec![i as u8; 64 << 10]); }
    let fetched: usize = cloud.requests()[asked..].iter().filter(|r| r.1.contains("/objects/batch")).count();
    // The page came first, in a batch of its own: two of pictures left (256 files a batch here,
    // natively), each up to eight requests side by side (one at a time in a browser, where the
    // script fetches ahead instead): 16. A request that times out on a slow machine is asked again
    // as two halves (17 seen on Linux CI); a batch fetched again would add eight.
    assert!(fetched <= 20, "only what hadn't come: {fetched} batch requests");
    // Up to date: nothing went up, nothing is left over.
    assert!(!web.sync(&lib.id, false, Some(0), &|_| {}).more);
}

/// A library is listed for the page once its marker has come (not as an empty folder the app
/// would give a marker of its own), and a page that wrote one meanwhile changes nothing there.
#[test]
fn a_library_is_listed_once_its_marker_is_here() {
    let cloud = Arc::new(FakeCloud::new());
    let desk_home = temp("desk-home");
    let desk = Home::at(&desk_home, BASE);
    sign_in(&desk, cloud.clone(), "fake:m@example.com", "macos").unwrap();
    let desk_root = temp("desk");
    Dir(desk_root.to_path_buf()).write(".quiet/format.json", b"{\"format\":6,\"id\":\"the-library\"}").unwrap();
    Dir(desk_root.to_path_buf()).write("note.xml", doc(&["one"]).as_bytes()).unwrap();
    let link = turn_on(&desk, &desk.api(cloud.clone(), "macos"), "k", &desk_root, "Notes", None).unwrap();
    desk_sync(&cloud, &desk, &link);
    let token = cloud.sign_in("m@example.com");
    let (web_data, web_root) = (temp("web-data"), temp("web-root"));

    let mut web = Worker::new(&web_data, &web_root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token }), "Chrome on macOS").unwrap();
    let (_, _, libs) = web.boot().unwrap();
    let lib = libs.into_iter().find(|l| l.name == "Notes").unwrap();
    let o = web.open(&lib).unwrap();
    assert!(web.listed().is_empty(), "not before the marker");
    // An older page opened it anyway and wrote a marker of its own.
    web.apply(vec![Edit { path: o.path.join(".quiet/format.json"), ver: 0, bytes: Some(b"{\"format\":6,\"id\":\"made-here\"}".to_vec()), dir: false }]).unwrap();
    let s = web.sync(&lib.id, false, None, &|_| {});
    assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}");
    assert_eq!(web.listed(), std::slice::from_ref(&lib.id));
    assert_eq!(vfs::read_to_string(o.path.join(".quiet/format.json")).unwrap(), "{\"format\":6,\"id\":\"the-library\"}");
    assert_eq!(conflict::count(&web.home.data, &lib.id), 0);
    desk_sync(&cloud, &desk, &link);
    assert_eq!(vfs::read_to_string(desk_root.join(".quiet/format.json")).unwrap(), "{\"format\":6,\"id\":\"the-library\"}");
}

/// Removed from the cloud on the web (F7): what the page still writes into the folder before it
/// leaves the sidebar isn't kept, and the library found again opens under its own name.
#[test]
fn a_library_removed_from_the_cloud_leaves_nothing_here() {
    let mut s = setup();
    let path = s.web.opened[0].path.clone();
    s.web.remove(&s.lib.id).unwrap();
    assert!(!path.fs_exists());
    s.web.apply(vec![Edit { path: path.clone(), ver: 0, bytes: Some(vec![]), dir: true }, Edit { path: path.join(".quiet/format.json"), ver: 0, bytes: Some(b"{}".to_vec()), dir: false }]).unwrap();
    assert!(!path.fs_exists(), "the page's late writes aren't kept");
    // One left by an older build goes at start.
    vfs::create_dir_all(&path).unwrap(); vfs::write(path.join("note.xml"), b"left").unwrap();
    s.web.tidy();
    assert!(!path.fs_exists());
    let o = s.web.open(&s.lib).unwrap();
    assert_eq!(o.path, path, "under its own name");
}

/// A folder emptied on the page (its last document to the trash) stays a folder: the page starts
/// with it after a reload, so the trash still knows where its documents were, and puts them back there.
#[test]
fn an_emptied_folder_is_still_there_after_a_reload() {
    let mut s = setup();
    let lib = s.web.opened[0].path.clone();
    let sub = lib.join("子文件夹");
    s.web.apply(vec![Edit { path: sub.join("子文档.xml"), ver: 0, bytes: Some(doc(&["x"]).into_bytes()), dir: false }]).unwrap();
    s.web.sync(&s.lib.id, true, None, &|_| {});
    s.web.apply(vec![Edit { path: sub.join("子文档.xml"), ver: 0, bytes: None, dir: false }]).unwrap();
    s.web.sync(&s.lib.id, true, None, &|_| {});
    assert!(sub.fs_is_dir() && files_under(&sub).is_empty());
    let dirs = s.web.page_dirs();
    assert!(dirs.contains(&lib) && dirs.contains(&sub), "{dirs:?}");
    // Not a folder with something in it (its files bring it), nor the worker's own.
    assert!(!dirs.iter().any(|d| d.starts_with(&s.web.home.data)) && dirs.len() == 2, "{dirs:?}");
}

/// A server of one's own (cloud-self-host.md §1.3): the browser pairs with a connection link, keeps the
/// session beside its copies and sends it as a bearer token, syncs a folder a desktop paired with the
/// same server then has, and forgets the session with the copies.
#[test]
fn a_server_of_ones_own_pairs_and_syncs_with_a_token() {
    const KEY: &str = "qk_test_key_for_the_web_client_0000";
    const OWN: &str = "https://quiet-sync.alice.workers.dev";
    /// Across origins: no cookie, the token in `Authorization` (pairing aside).
    struct Bearer(Arc<FakeCloud>);
    impl Http for Bearer {
        fn send(&self, req: Request) -> Result<Response> {
            assert!(req.url.starts_with(OWN), "{}", req.url);
            let pairing = req.url.ends_with("/v1/auth/pair") || req.url.ends_with("/v1/status");
            assert!(pairing || req.headers.iter().any(|(k, v)| k == "Authorization" && v.starts_with("Bearer ")), "{} {}", req.method, req.url);
            self.0.send(req)
        }
    }
    let cloud = Arc::new(FakeCloud::self_hosted(KEY));
    let http: Arc<dyn Http + Send + Sync> = Arc::new(Bearer(cloud.clone()));
    let data = temp("own-data");
    assert_eq!(server_base(&data, BASE), BASE, "Quiet's service through the page's origin until one is connected");
    assert!(connect(&data, http.clone(), &format!("{OWN}/pair#not-the-key-0000000000")).is_err());
    assert_eq!(connect(&data, http.clone(), &format!("{OWN}/pair#{KEY}")).unwrap(), OWN);
    assert_eq!(server_base(&data, BASE), OWN);
    let own_root = temp("own-root");
    let mut web = Worker::new(&data, &own_root, OWN, http.clone(), "Chrome on macOS").unwrap();
    assert!(web.home.token().is_some(), "kept beside the copies");
    web.boot().unwrap();
    let lib = web.api().create("Notes").unwrap();
    let o = web.open(&lib).unwrap();
    web.apply(vec![Edit { path: o.path.join("note.xml"), ver: 0, bytes: Some(doc(&["from the browser"]).into_bytes()), dir: false }]).unwrap();
    let s = web.sync(&lib.id, true, None, &|_| {});
    assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}");
    // A computer connected with the same key sees it.
    let desk_dir = temp("own-desk");
    let desk = Home::at(&desk_dir, OWN);
    local::connect_in(&desk, cloud.clone(), &local::Connection::parse(&format!("{OWN}/pair#{KEY}")).unwrap(), "macos").unwrap();
    let run = Run { home: &desk, http: cloud.clone(), token: desk.token().unwrap(), user: desk.load().user.unwrap().id, device: Device { id: "mac".into(), name: "Mac".into() }, stop: None, app: local::app_header("test") };
    let dest = temp("own-desk-files");
    local::download_to(&run, &lib.id, None, &dest).unwrap();
    assert!(vfs::read_to_string(dest.join("note.xml")).unwrap().contains("from the browser"));
    web.forget_all().unwrap();
    assert!(web.home.token().is_none(), "the session goes with the copies");
}

/// A first download fetched ahead (the script's requests side by side, `Worker::ahead`): each step
/// takes what came and asks the service for none of it itself; requests of at most 32 files and
/// about 4 MB, no more ahead than the room given; once synced, nothing to fetch ahead.
#[test]
fn a_first_download_fetched_ahead_takes_it_and_asks_for_none_itself() {
    let cloud = Arc::new(FakeCloud::new());
    let desk_home = temp("desk-home");
    let desk = Home::at(&desk_home, BASE);
    sign_in(&desk, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let desk_root = temp("desk");
    let pic = |i: usize| { let mut v = vec![i as u8; 64 << 10]; v[1] = (i >> 8) as u8; v };
    for i in 0..400 { Dir(desk_root.to_path_buf()).write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap(); }
    Dir(desk_root.to_path_buf()).write("note.xml", doc(&["one"]).as_bytes()).unwrap();
    let link = turn_on(&desk, &desk.api(cloud.clone(), "macos"), "k", &desk_root, "Pictures", None).unwrap();
    desk_sync(&cloud, &desk, &link);
    let browser = Cookie { cloud: cloud.clone(), token: cloud.sign_in("a@example.com") };
    let (web_data, web_root) = (temp("web-data"), temp("web-root"));

    let mut web = Worker::new(&web_data, &web_root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token: cloud.sign_in("a@example.com") }), "Chrome on macOS").unwrap();
    let (_, _, libs) = web.boot().unwrap();
    let lib = libs.into_iter().find(|l| l.name == "Pictures").unwrap();
    let path = web.open(&lib).unwrap().path;
    // Room for one batch of pictures (256 files of 64 KB here, natively), not two.
    let room = 20 << 20;
    let mut steps = 0;
    loop {
        let a = web.ahead(&lib.id, room).unwrap();
        // As the script does: each group a request of its own, its answer kept.
        let mut size = 0;
        for g in &a.groups {
            assert!(g.len() <= 32, "{} files in a request", g.len());
            let body = serde_json::to_vec(&serde_json::json!({ "shas": g })).unwrap();
            let r = browser.send(Request { method: "POST".into(), url: a.url.clone(), headers: a.headers.clone(), body: Some(body) }).unwrap();
            assert_eq!(r.status, 200);
            let got = fdl_core::remote::cloud::api::decode_batch(&r.body).unwrap();
            let bytes: usize = got.iter().map(|(_, _, b)| b.len()).sum();
            assert!(bytes <= (4 << 20) + (64 << 10), "{bytes} bytes in a request");
            size += bytes;
            assert_eq!(web.home.ahead.keep(&r.body).unwrap(), g.len());
        }
        assert!(size as u64 <= room + (64 << 10), "{size} bytes ahead");
        let asked = cloud.requests().len();
        let s = web.sync(&lib.id, false, Some(60_000), &|_| {});
        let own = cloud.requests()[asked..].iter().filter(|r| r.1.contains("/objects/batch") || r.1.contains("/objects/") && !r.1.contains("/objects/missing")).count();
        if !a.groups.is_empty() { assert_eq!(own, 0, "the step asked for {own} itself") }
        steps += 1;
        if !s.more { assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}"); break }
        assert!(steps < 20);
    }
    assert!(steps >= 2, "{steps} steps: the room is one batch's worth");
    assert_eq!(files_under(&path).len(), 401);
    for i in 0..400 { assert_eq!(vfs::read(path.join(format!(".assets/p{i:03}.png"))).unwrap(), pic(i)); }
    assert!(web.ahead(&lib.id, room).unwrap().groups.is_empty());
    assert_eq!(web.home.ahead.bytes(), 0);
}

/// A library's folder renamed in the browser: the service has the name (a computer's
/// 「云端的其他文件夹」 and another browser show it), what the page still wrote for the old
/// place goes to the new one, and it syncs on from there both ways. Renamed elsewhere (the
/// account's list says another name), the folder here follows; a name not taken yet (offline)
/// isn't undone by the list still saying the old one.
#[test]
fn a_folder_renamed_here_or_elsewhere_syncs_on_under_its_new_name() {
    let mut s = setup();
    let id = s.lib.id.clone();
    let from = s.web.opened[0].path.clone();
    let to = from.with_file_name("工作");
    // The page renamed it, and wrote one more paragraph just before (its edit names the old place).
    let (a, b) = s.web.rename(&id, Some(to.clone()), "工作").unwrap();
    assert_eq!((a, b), (from.clone(), to.clone()));
    s.web.tell_name(&id, "工作").unwrap();
    assert!(!from.fs_exists() && to.join("note.xml").fs_is_file());
    s.web.apply(vec![Edit { path: from.join("note.xml"), ver: 0, bytes: Some(doc(&["one", "two", "three", "web"]).into_bytes()), dir: false }]).unwrap();
    assert!(!from.fs_exists(), "nothing comes back at the old place");
    let r = s.web.sync(&id, true, None, &|_| {});
    assert!(matches!(r.state, SyncState::Synced { .. }), "{r:?}");
    assert_eq!(s.web.home.load().link(&id).unwrap().path, to);
    // The service has the name; the computer gets the paragraph.
    let api = s.desk.api(s.cloud.clone(), "macos");
    assert_eq!(api.libraries().unwrap().iter().find(|l| l.id == id).unwrap().name, "工作");
    let link = s.desk.load().link("k").unwrap().clone();
    desk_sync(&s.cloud, &s.desk, &link);
    assert!(vfs::read_to_string(s.desk_root.join("note.xml")).unwrap().contains("<p>web</p>"));
    // And back: the computer's edit reaches the folder at its new place.
    Dir(s.desk_root.to_path_buf()).write("note.xml", doc(&["one", "two", "three", "web", "mac"]).as_bytes()).unwrap();
    desk_sync(&s.cloud, &s.desk, &link);
    s.web.sync(&id, false, None, &|_| {});
    assert!(vfs::read_to_string(to.join("note.xml")).unwrap().contains("<p>mac</p>"));
    // Renamed elsewhere: followed here.
    api.rename(&id, "Work").unwrap();
    let moves = s.web.follow_names(&api.libraries().unwrap());
    let work = from.with_file_name("Work");
    assert_eq!(moves, [(id.clone(), to.clone(), work.clone())]);
    assert!(work.join("note.xml").fs_is_file() && !to.fs_exists());
    assert_eq!(s.web.opened[0].name, "Work");
    let r = s.web.sync(&id, false, None, &|_| {});
    assert!(matches!(r.state, SyncState::Synced { .. }), "{r:?}");
    // A name the service hasn't taken (asked again later) stays, the list's old one aside.
    let stale = api.libraries().unwrap();
    s.web.rename(&id, Some(from.with_file_name("Later")), "Later").unwrap();
    s.web.naming.insert(id.clone(), "Later".into());
    let moves = s.web.follow_names(&stale);
    assert!(moves.is_empty());
    assert_eq!(api.libraries().unwrap().iter().find(|l| l.id == id).unwrap().name, "Later");
}

/// Under `opt-in`, an account with no device on its list has nothing encrypted: the browser says nothing.
#[test]
fn opt_in_with_no_keys_anywhere_says_nothing() {
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("opt-in");
    let token = cloud.sign_in("o@example.com");
    let (optin_data, optin_root) = (temp("optin-data"), temp("optin-root"));

    let mut web = Worker::new(&optin_data, &optin_root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token }), "Chrome on macOS").unwrap();
    web.boot().unwrap();
    assert_eq!(web.keys().unwrap(), Unlock::Off);
}

/// End-to-end encrypted libraries in a browser (cloud-e2ee.md §6.3): not opened, their names
/// unknown, until a device with the keys lets the browser in (允许, the four digits compared
/// there); then named and synced like any other. Signing out takes the browser's keys too.
#[test]
fn a_browser_lets_itself_in_with_the_recovery_code() {
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    let desk_dir = temp("rk-desk-home");
    let desk = Home::at(&desk_dir, BASE);
    sign_in(&desk, cloud.clone(), "fake:r@example.com", "macos").unwrap();
    let dapi = desk.api(cloud.clone(), "macos");
    assert_eq!(desk.ensure_keys(&dapi, &Device { id: "mac".into(), name: "Mac".into() }).unwrap(), Keys::Ready);
    let words = desk.new_recovery_code(&dapi).unwrap();
    let token = cloud.sign_in("r@example.com");
    let (rk_data, rk_root) = (temp("rk-web-data"), temp("rk-web-root"));
    let mut web = Worker::new(&rk_data, &rk_root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token }), "Chrome on macOS").unwrap();
    web.boot().unwrap();
    assert!(matches!(web.keys().unwrap(), Unlock::Asking { .. }));
    // Words of another key: said as the apps say it, still asking.
    let other = fdl_core::remote::cloud::e2ee::recovery::RecoveryKey::from_bytes([9; 32]).words(false).join(" ");
    let Err(Error::Locked(m)) = web.recover(&other, false) else { panic!("refused") };
    assert!(m.starts_with("recovery: "), "{m}");
    assert!(web.home.device_keys().is_none());
    assert_eq!(web.recover(&words, false).unwrap(), Unlock::Ready);
    assert!(web.home.device_keys().is_some());
    assert_eq!(web.keys().unwrap(), Unlock::Ready, "kept, and the request it had open went");
}

#[test]
fn a_browser_let_in_opens_the_encrypted_folders() {
    use fdl_core::remote::cloud::e2ee::account::{self as acc, PairUi};
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    let desk_home = temp("desk-home");
    let desk = Home::at(&desk_home, BASE);
    sign_in(&desk, cloud.clone(), "fake:e@example.com", "macos").unwrap();
    let dapi = desk.api(cloud.clone(), "macos");
    let token = cloud.sign_in("e@example.com");
    let (web_data, web_root) = (temp("web-data"), temp("web-root"));

    let mut web = Worker::new(&web_data, &web_root, BASE, Arc::new(Cookie { cloud: cloud.clone(), token }), "Chrome on macOS").unwrap();
    web.boot().unwrap();
    assert_eq!(web.keys().unwrap(), Unlock::NeedsApp, "a browser is never the account's first device with keys");
    assert!(web.home.device_keys().is_none());
    assert_eq!(desk.ensure_keys(&dapi, &Device { id: "mac".into(), name: "Mac".into() }).unwrap(), Keys::Ready);
    let desk_root = temp("desk");
    Dir(desk_root.to_path_buf()).write("note.xml", doc(&["只在这里-77d1"]).as_bytes()).unwrap();
    let link = turn_on(&desk, &dapi, "k", &desk_root, "机密", None).unwrap();
    desk_sync(&cloud, &desk, &link);
    assert!(desk.is_encrypted(&link.library));

    let (_, _, libs) = web.boot().unwrap();
    let lib = libs.into_iter().find(|l| l.id == link.library).unwrap();
    assert_eq!(lib.name, "", "no keys here: the name stays sealed");
    assert!(matches!(web.open(&lib), Err(Error::Locked(_))), "not opened before the browser is let in");
    let Unlock::Asking { pairing, digits: None } = web.keys().unwrap() else { panic!("asks") };

    struct Yes(std::sync::Mutex<Option<String>>);
    impl PairUi for Yes { fn show(&self, _: &str) {} fn confirm(&self, d: &str) -> bool { *self.0.lock().unwrap() = Some(d.into()); true } }
    let (dh, dapi2, p2) = (Home::at(&desk.data, BASE), desk.api(cloud.clone(), "macos"), pairing.clone());
    let holder = std::thread::spawn(move || {
        while !dh.join_requests(&dapi2).contains(&p2) { std::thread::sleep(std::time::Duration::from_millis(20)) }
        let ui = Yes(Default::default());
        let u = dh.unlocked(&dapi2).unwrap().unwrap();
        acc::allow(&dapi2, &mut u.lock().unwrap(), &p2, &ui).unwrap();
        ui.0.into_inner().unwrap()
    });
    let mut shown = None;
    loop {
        match web.ask_step().unwrap() {
            Unlock::Ready => break,
            Unlock::Asking { digits, .. } => { if digits.is_some() { shown = digits } std::thread::sleep(std::time::Duration::from_millis(20)) }
            Unlock::Off | Unlock::NeedsApp => panic!("{:?}", "not asking"),
        }
    }
    assert_eq!(shown, holder.join().unwrap(), "the page showed the digits the Mac asked about");
    assert_eq!(web.keys().unwrap(), Unlock::Ready, "kept");
    let (_, libs) = web.account().unwrap();
    assert_eq!(libs.iter().find(|l| l.id == link.library).unwrap().name, "机密");
    let o = web.open_waiting(&libs).pop().expect("the one asked for before opens now");
    let lib = libs.into_iter().find(|l| l.id == link.library).unwrap();
    assert!(web.waiting().is_empty());
    assert!(o.path.ends_with("机密"));
    let s = web.sync(&lib.id, false, None, &|_| {});
    assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}");
    assert!(vfs::read_to_string(o.path.join("note.xml")).unwrap().contains("只在这里-77d1"));

    // Removed on the Mac: what is written after can't be read here, the keys go, and it asks again.
    desk.refresh_keys(&dapi).unwrap();
    { let u = desk.unlocked(&dapi).unwrap().unwrap(); let mut u = u.lock().unwrap(); let id = u.members.devices.keys().find(|d| *d != "mac").unwrap().clone(); u.revoke(&dapi, &id).unwrap(); desk.note_trusted(&u); }
    Dir(desk_root.to_path_buf()).write("after.xml", doc(&["移除之后-5c2e"]).as_bytes()).unwrap();
    desk_sync(&cloud, &desk, &link);
    let s = web.sync(&lib.id, false, None, &|_| {});
    assert!(!matches!(s.state, SyncState::Synced { .. }), "{s:?}");
    assert!(!o.path.join("after.xml").exists(), "nothing written after the removal opens here");
    assert!(cloud.requests().iter().any(|(m, p)| m == "DELETE" && p.starts_with("/v1/sessions?device=")), "removing it signs it out too (§6.6 step 1)");
    assert!(web.home.device_keys().is_none(), "a removed browser lets its keys go: {s:?}");
    let Unlock::Asking { pairing, .. } = web.keys().unwrap() else { panic!("and asks to be let in again") };
    // Let in again: under a new id (the old one stays on the log, revoked), and what was written meanwhile opens.
    let (dh, dapi2) = (Home::at(&desk.data, BASE), desk.api(cloud.clone(), "macos"));
    let holder = std::thread::spawn(move || {
        while !dh.join_requests(&dapi2).contains(&pairing) { std::thread::sleep(std::time::Duration::from_millis(20)) }
        let u = dh.unlocked(&dapi2).unwrap().unwrap();
        acc::allow(&dapi2, &mut u.lock().unwrap(), &pairing, &Yes(Default::default())).unwrap();
    });
    while web.ask_step().unwrap() != Unlock::Ready { std::thread::sleep(std::time::Duration::from_millis(20)) }
    holder.join().unwrap();
    let s = web.sync(&lib.id, false, None, &|_| {});
    assert!(matches!(s.state, SyncState::Synced { .. }), "{s:?}");
    assert!(vfs::read_to_string(o.path.join("after.xml")).unwrap().contains("移除之后-5c2e"));

    web.forget_all().unwrap();
    assert!(web.home.device_keys().is_none(), "signing out takes this browser's keys");
}
