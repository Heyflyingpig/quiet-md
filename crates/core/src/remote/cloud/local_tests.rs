//! The runtime's shared part against [`FakeCloud`]: two devices, each with
//! its own home (as two computers), syncing temporary folders.

use super::*;
use crate::remote::cloud::FakeCloud;
use crate::remote::cloud::status::{Phase, Reason, SyncState};
use crate::vfs;
use std::cell::RefCell;
use std::collections::BTreeMap;

const BASE: &str = "https://api.fake.test";

/// Removed when it drops: bind it (`&temp(..)` in a call would go at the end of that statement).
fn temp(what: &str) -> vfs::TestDir { vfs::TestDir::new(&format!("quiet-cloud-local-{what}")) }

/// One computer: its home, its folder, signed in to the fake service.
struct Pc { home: Home, cloud: Arc<FakeCloud>, root: vfs::TestDir, name: String, id: String, _home: vfs::TestDir }

impl Pc {
    fn new(cloud: &Arc<FakeCloud>, name: &str) -> Pc {
        Pc::with_id(cloud, name, &format!("id-{name}"))
    }
    /// Another app on the same computer (its name, a device id of its own: a preview beside the installed app).
    fn with_id(cloud: &Arc<FakeCloud>, name: &str, id: &str) -> Pc {
        let hd = temp(&format!("{name}-home"));
        let pc = Pc { home: Home::at(&hd, BASE), _home: hd, cloud: cloud.clone(), root: temp(name), name: name.into(), id: id.into() };
        sign_in(&pc.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
        pc
    }
    /// The file as last changed `secs` ago.
    fn age(&self, p: &str, secs: u64) {
        let f = std::fs::File::options().write(true).open(self.root.join(p)).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
    }
    fn run(&self) -> Run<'_> {
        let c = self.home.load();
        Run { home: &self.home, http: self.cloud.clone(), token: self.home.token().unwrap(), user: c.user.unwrap().id, device: Device { id: self.id.clone(), name: self.name.clone() }, stop: None, app: app_header("test") }
    }
    fn api(&self) -> Api { self.home.api(self.cloud.clone(), "macos") }
    fn link(&self) -> Link { self.home.load().link("k").cloned().unwrap() }
    fn on(&self, join: Option<&str>) -> Link { turn_on(&self.home, &self.api(), "k", &self.root, "Notes", join).unwrap() }
    fn sync(&self) -> Result<(Done, Outcome)> { sync_folder(&self.run(), &self.link(), &|| false, &|_, _, _, _| {}) }
    fn edit(&self) -> Result<(Done, Outcome)> { sync_edit(&self.run(), &self.link(), &|| false, &|_, _, _, _| {}) }
    fn state(&self) -> SyncState { folder_state(&SyncState::Off, &self.sync()) }
    fn write(&self, p: &str, s: &str) { Dir(self.root.to_path_buf()).write(p, s.as_bytes()).unwrap() }
    fn files_raw(&self) -> BTreeMap<String, Vec<u8>> {
        let f = Dir(self.root.to_path_buf());
        f.list().unwrap().into_iter().filter(|l| engine::marked_folder(&l.path).is_none()).map(|l| (l.path.clone(), f.read(&l.path).unwrap())).collect()
    }
    fn files(&self) -> BTreeMap<String, String> {
        let f = Dir(self.root.to_path_buf());
        f.list().unwrap().into_iter().filter(|l| engine::marked_folder(&l.path).is_none()).map(|l| (l.path.clone(), String::from_utf8(f.read(&l.path).unwrap()).unwrap())).collect()
    }
}

fn synced(s: &SyncState) -> bool { matches!(s, SyncState::Synced { .. }) }

#[test]
fn signing_in_and_out_keeps_the_session_here() {
    let cloud = Arc::new(FakeCloud::new());
    let pc = Pc::new(&cloud, "Mac");
    let c = pc.home.load();
    assert_eq!(c.user.as_ref().unwrap().email, "a@example.com");
    assert!(!c.device_id.is_empty() && pc.home.token().is_some());
    assert_eq!(pc.api().me().unwrap().user.email, "a@example.com");
    pc.on(None);
    let token = pc.home.token().unwrap();
    sign_out(&pc.home, cloud.clone(), "macos").unwrap();
    assert!(pc.home.token().is_none() && pc.home.load().user.is_none() && pc.home.load().folders.is_empty());
    // The session ended at the service too.
    let gone = Api { http: cloud.clone(), base: BASE.into(), token: Some(token), app: "x".into() };
    assert!(matches!(gone.me(), Err(Error::Auth(_))));
}

/// Sign in with Apple: the same account as Google's for the same email; a sheet's answer missing the nonce is refused.
#[test]
fn signing_in_with_apple_keeps_the_session_here() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("apple-home");
    let home = Home::at(&home_dir, BASE);
    let a = Apple { identity_token: "fake:a@example.com".into(), authorization_code: "c".into(), nonce: String::new(), name: Some("A".into()) };
    assert!(sign_in_apple(&home, cloud.clone(), &a, "ios").is_err());
    assert!(home.token().is_none());
    let u = sign_in_apple(&home, cloud.clone(), &Apple { nonce: "n".into(), ..a }, "ios").unwrap();
    assert_eq!(u.email, "a@example.com");
    assert_eq!(home.load().user.unwrap().email, "a@example.com");
    assert_eq!(home.api(cloud.clone(), "ios").me().unwrap().user.email, "a@example.com");
}

#[test]
fn two_devices_offline_and_back() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.md", "a1");
    a.write(".assets/图.png", "png");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(a.files(), b.files());
    // B edits offline: the folder says so, the edit waits on disk.
    b.write("新.md", "n");
    cloud.set_offline(true);
    let r = b.sync();
    assert_eq!(folder_state(&SyncState::Synced { at: 1 }, &r), SyncState::Offline);
    assert!(retry_at(&r.unwrap_err(), 0).is_some());
    cloud.set_offline(false);
    assert!(synced(&b.state()));
    assert!(synced(&a.state()));
    assert_eq!(a.files()["新.md"], "n");
    // Turning sync off keeps the files and forgets the library here.
    let l = turn_off(&b.home, "k").unwrap().unwrap();
    assert_eq!(l.library, lib);
    assert!(b.home.load().link("k").is_none() && !b.home.state_dir("k").exists() && b.root.join("新.md").exists());
}

#[test]
fn an_empty_folder_turned_on_joins_the_cloud_folder_of_its_name() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.md", "a1");
    let lib = turn_on(&a.home, &a.api(), "k", &a.root, "Notes", None).unwrap().library;
    assert!(synced(&a.state()));
    // B has only Quiet's own `.quiet/` in an empty folder of that name: on joins A's, and brings its files.
    b.write(".quiet/format.json", "{}");
    let l = turn_on(&b.home, &b.api(), "k", &b.root, "Notes", None).unwrap();
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&b.state()), "{:?}", b.state());
    assert_eq!(b.files()["周报.md"], "a1");
    assert_eq!(b.api().libraries().unwrap().len(), 1);
    // A folder with files of its own is uploaded as a folder of its own, even with the same name.
    let c = Pc::new(&cloud, "Air");
    c.write("别的.md", "c");
    assert_ne!(turn_on(&c.home, &c.api(), "k", &c.root, "Notes", None).unwrap().library, lib);
}

#[test]
fn turning_sync_off_and_on_again_joins_the_same_library() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write("周报.md", "a1");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    turn_off(&a.home, "k").unwrap();
    // Edited while off: on again, the folder goes back into its library, put together, no second one.
    a.write("周报.md", "a2");
    a.write("新.md", "n");
    let l = a.on(None);
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&a.state()), "{:?}", a.state());
    assert_eq!(a.api().libraries().unwrap().len(), 1);
    assert_eq!(a.files()["周报.md"], "a2");
    // Once that library is gone from the cloud, on again makes a new one.
    turn_off(&a.home, "k").unwrap();
    a.api().remove(&lib).unwrap();
    assert_ne!(a.on(None).library, lib);
    // Signing out forgets what this device linked.
    turn_off(&a.home, "k").unwrap();
    assert!(!a.home.load().former.is_empty());
    sign_out(&a.home, cloud.clone(), "macos").unwrap();
    assert!(a.home.load().former.is_empty());
}

fn xml(ps: &[&str]) -> String { format!("<title>t</title>\n{}", ps.iter().map(|p| format!("<p>{p}</p>\n")).collect::<String>()) }

/// Made apart, offline (B's edits waited ten minutes), each side changing three paragraphs: the
/// person's to settle — a record for the bar, not a copy in the folder.
#[test]
fn both_changing_much_offline_leaves_a_record_not_a_copy() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.xml", &xml(&["one", "two", "three", "four"]));
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.on(Some(&lib));
    b.sync().unwrap();
    a.write("周报.xml", &xml(&["one", "two (Mac)", "three (Mac)", "four (Mac)"]));
    b.write("周报.xml", &xml(&["one", "two (PC)", "three (PC)", "four (PC)"]));
    b.age("周报.xml", 600);
    a.sync().unwrap();
    let (_, out) = b.sync().unwrap();
    assert_eq!(out.conflicts.len(), 1);
    assert_eq!(b.files().len(), 1, "no copy in the folder");
    assert_eq!(b.home.conflicts("k"), 1);
    let recs = conflict::load(&b.home.data, "k", "周报.xml");
    assert_eq!(recs[0].1.theirs_device, "Mac");
    assert!(b.files()["周报.xml"].contains("two (PC)"));
    // A takes B's version and is told its paragraph lost: a reversed record, by PC.
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.home.conflicts("k"), 1);
    let recs = conflict::load(&a.home.data, "k", "周报.xml");
    assert!(recs[0].1.reverse && recs[0].1.theirs_device == "PC", "{:?}", recs[0].1);
    // B picks 都保留: both paragraphs are in the file, B's record goes; A's reversed one, saying its
    // paragraph lost, has nothing left to say once A has the file with it, and goes too.
    let (f, c) = conflict::load(&b.home.data, "k", "周报.xml").remove(0);
    let both = conflict::apply(b.files()["周报.xml"].as_bytes(), &c, conflict::Pick::Both).unwrap();
    Dir(b.root.to_path_buf()).write("周报.xml", &both).unwrap();
    conflict::resolve(&f).unwrap();
    b.sync().unwrap();
    a.sync().unwrap();
    assert!(a.files()["周报.xml"].contains("two (Mac)") && a.files()["周报.xml"].contains("two (PC)"));
    assert_eq!((a.home.conflicts("k"), b.home.conflicts("k")), (0, 0));
    // 知道了 (B keeps its own): A's paragraph stays lost, and A is still told.
    a.write("周报.xml", &xml(&["one", "2 (Mac)", "3 (Mac)", "4 (Mac)"]));
    b.write("周报.xml", &xml(&["one", "2 (PC)", "3 (PC)", "4 (PC)"]));
    b.age("周报.xml", 600);
    a.sync().unwrap();
    b.sync().unwrap();
    let (f, _) = conflict::load(&b.home.data, "k", "周报.xml").remove(0);
    conflict::resolve(&f).unwrap();
    a.sync().unwrap();
    b.sync().unwrap();
    let recs = conflict::load(&a.home.data, "k", "周报.xml");
    assert!(recs.len() == 1 && recs[0].1.reverse, "{recs:?}");
}

/// The file's versions in the folder's history, as text.
fn history(root: &Path, path: &str) -> Vec<String> {
    let d = crate::store::device();
    let o = crate::objects::Objects::at(root, &root.join(crate::store::INTERNAL), &d.id, &d.label());
    o.versions_of(path).into_iter().filter_map(|v| o.blob(v.sha.as_deref()?, Some(path))).map(|b| String::from_utf8_lossy(&b).into_owned()).collect()
}

/// Both changed the same paragraph while online (B's edit a minute old): no one is asked, the later
/// write's paragraph is everywhere, and the one it replaced is in the history to take back. A small
/// clash made offline goes the same way.
#[test]
fn a_clash_made_online_goes_to_the_later_write() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("周报.xml", &xml(&["one", "two"]));
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.on(Some(&lib));
    b.sync().unwrap();
    crate::objects::enable(&b.root, Some(crate::objects::Setup { limit: 50, pages: Default::default() }));
    // B wrote first, A's push came later: A's.
    b.write("周报.xml", &xml(&["one", "two (PC)"]));
    b.age("周报.xml", 60);
    a.write("周报.xml", &xml(&["one", "two (Mac)"]));
    a.sync().unwrap();
    let (_, out) = b.sync().unwrap();
    assert!(out.conflicts.is_empty() && b.home.conflicts("k") == 0, "{out:?}");
    assert!(b.files()["周报.xml"].contains("two (Mac)") && !b.files()["周报.xml"].contains("two (PC)"));
    assert!(history(&b.root, "周报.xml").iter().any(|t| t.contains("two (PC)")), "B's own paragraph is a version");
    a.sync().unwrap();
    assert_eq!((a.files(), a.home.conflicts("k")), (b.files(), 0));
    // B writes after A's push, on the version before it: B's, and A isn't told it lost.
    a.write("周报.xml", &xml(&["one", "two (Mac 2)"]));
    a.sync().unwrap();
    b.write("周报.xml", &xml(&["one", "two (PC 2)"]));
    let (_, out) = b.sync().unwrap();
    assert!(out.conflicts.is_empty() && b.home.conflicts("k") == 0);
    assert!(history(&b.root, "周报.xml").iter().any(|t| t.contains("two (Mac 2)")), "A's paragraph that lost is a version here");
    a.sync().unwrap();
    assert_eq!((a.files(), a.home.conflicts("k")), (b.files(), 0));
    assert!(a.files()["周报.xml"].contains("two (PC 2)"));
    // Offline ten minutes, one paragraph each: still the later write's.
    a.write("周报.xml", &xml(&["one", "two (Mac 3)"]));
    b.write("周报.xml", &xml(&["one", "two (PC 3)"]));
    b.age("周报.xml", 600);
    a.sync().unwrap();
    let (_, out) = b.sync().unwrap();
    assert!(out.conflicts.is_empty() && b.home.conflicts("k") == 0);
    assert!(b.files()["周报.xml"].contains("two (Mac 3)"));
}

/// Two apps on one computer (the installed one and a preview: the same name, ids of their own) are
/// one person's edits one after the other: never a record, even apart for long and changing much.
#[test]
fn two_apps_on_one_computer_never_ask() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::with_id(&cloud, "sida-m5-pro", "app"), Pc::with_id(&cloud, "sida-m5-pro", "preview"));
    a.write("周报.xml", &xml(&["one", "two", "three", "four"]));
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.on(Some(&lib));
    b.sync().unwrap();
    b.write("周报.xml", &xml(&["one", "two (b)", "three (b)", "four (b)"]));
    b.age("周报.xml", 600);
    a.write("周报.xml", &xml(&["one", "two (a)", "three (a)", "four (a)"]));
    a.sync().unwrap();
    let (_, out) = b.sync().unwrap();
    assert!(out.conflicts.is_empty() && b.home.conflicts("k") == 0, "{out:?}");
    assert!(b.files()["周报.xml"].contains("two (a)"));
    a.sync().unwrap();
    assert_eq!((a.files(), a.home.conflicts("k")), (b.files(), 0));
}

#[test]
fn a_first_sync_with_files_on_both_sides_asks() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("a.md", "from a");
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.write("b.md", "from b");
    b.on(Some(&lib));
    let r = b.sync();
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Attention(Reason::FirstChoice));
    assert_eq!(b.files().len(), 1, "nothing done before the person picks");
    b.home.update(|c| c.link_mut("k").unwrap().merge = true).unwrap();
    assert!(synced(&b.state()));
    a.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().len(), 2);
}

#[test]
fn two_folders_of_one_name_merged_keep_everything_and_can_be_undone() {
    // Each computer's own 「Notes」, made apart, went up as two cloud folders; the PC's is merged into the Mac's.
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("a.md", "from a");
    a.write("same.md", "alike");
    a.write("both.md", "the Mac's");
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.write("b.md", "from b");
    b.write("same.md", "alike");
    b.write("both.md", "the PC's");
    let apart = b.on(None).library;
    assert_ne!(apart, lib, "a folder with files of its own isn't taken for the cloud's");
    b.sync().unwrap();
    let before = b.files();
    let (link, shot) = merge_into(&b.home, &b.api(), "k", &b.root, "Notes", &lib).unwrap();
    assert_eq!((link.library.as_str(), link.merge), (lib.as_str(), true));
    assert!(synced(&b.state()));
    a.sync().unwrap();
    // Nothing lost: a file both had differently is there twice, the cloud's in its place, the PC's beside it.
    let want: BTreeMap<String, String> = [("a.md", "from a"), ("b.md", "from b"), ("same.md", "alike"), ("both.md", "the Mac's"), ("both (PC).md", "the PC's")]
        .into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    assert_eq!(b.files(), want);
    assert_eq!(a.files(), want);
    // 撤销: the PC's folder as it was, not syncing; what it held after the merge put aside.
    let aside = temp("aside");
    undo_merge(&b.home, "k", &b.root, &shot, |p| std::fs::rename(p, aside.join("Notes"))).unwrap();
    assert!(b.home.load().link("k").is_none());
    assert_eq!(b.files(), before);
    assert!(aside.join("Notes/both (PC).md").exists());
}

#[test]
fn a_full_account_and_a_lapsed_sign_in_say_so() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.on(None);
    a.write("small.md", "fits");
    assert!(synced(&a.state()));
    cloud.set_quota(cloud.used(&a.home.token().unwrap()) + 10);
    a.write("large.md", &"x".repeat(5000));
    assert_eq!(a.state(), SyncState::Attention(Reason::QuotaFull));
    cloud.set_quota(api::QUOTA_BYTES);
    cloud.fail_next("unauthorized");
    let r = a.sync();
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Attention(Reason::SignIn));
    assert_eq!(retry_at(&r.unwrap_err(), 0), None);
    assert!(synced(&a.state()));
    // Rate limited: tried again when the service says, the folder's state kept meanwhile.
    cloud.fail_next("rate_limited");
    let r = a.sync();
    let prev = SyncState::Synced { at: 5 };
    assert_eq!(folder_state(&prev, &r), prev);
    assert!(retry_at(&r.unwrap_err(), 0).unwrap() > now());
}

#[test]
fn a_small_first_upload_moves_file_by_file() {
    // Ten notes go up in one request; the progress still moves as its body goes out, files counted, bytes too.
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    for i in 0..10 { a.write(&format!("n{i}.md"), &"x".repeat(1000 + i)); }
    a.on(None);
    let seen = RefCell::new(vec![]);
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|p, d, t, b| if p == Phase::FirstUpload { seen.borrow_mut().push((d, t, b)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)));
    let s = seen.borrow();
    assert_eq!(s.first().map(|x| (x.0, x.1)), Some((0, 10)));
    assert_eq!(s.last().map(|x| x.0), Some(10));
    assert!(s.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].2.unwrap().0 <= w[1].2.unwrap().0), "{s:?}");
    assert!(s.iter().filter(|x| x.0 > 0 && x.0 < 10).count() >= 3, "{s:?}");
}

#[test]
fn a_big_first_upload_goes_in_batches_and_pauses() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    for i in 0..120 { a.write(&format!("d{}/f{i:04}.md", i / 10), &format!("{i}")); }
    let lib = a.on(None).library;
    let seen = RefCell::new(vec![]);
    let stop = std::cell::Cell::new(false);
    let r = sync_folder(&a.run(), &a.link(), &|| stop.get(), &|p, d, t, _| { if p == Phase::FirstUpload { seen.borrow_mut().push((d, t)); if d >= 50 { stop.set(true) } } });
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Paused { done: 50, total: 120 });
    // Steady, and moving within a batch too (its bytes going up), not only from one to the next.
    let steady = |s: &[(u64, u64)], total: u64| s.first() == Some(&(0, total)) && s.windows(2).all(|w| w[0].0 <= w[1].0) && s.iter().all(|x| x.1 == total) && s.iter().any(|x| x.0 > 0 && x.0 < 50);
    assert!(steady(&seen.borrow(), 120) && seen.borrow().contains(&(50, 120)), "{:?}", seen.borrow());
    // Resumed later: only what is left goes up, in batches.
    seen.borrow_mut().clear();
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|p, d, t, _| if p == Phase::FirstUpload { seen.borrow_mut().push((d, t)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)));
    assert!(steady(&seen.borrow(), 70) && seen.borrow().contains(&(50, 70)) && seen.borrow().last() == Some(&(70, 70)), "{:?}", seen.borrow());
    b.on(Some(&lib));
    b.sync().unwrap();
    assert_eq!(b.files().len(), 120);
}

#[test]
fn github_and_cloud_sync_do_not_mix() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    vfs::create_dir_all(a.home.data.join("sync/k")).unwrap();
    vfs::write(a.home.data.join("sync/k/github.json"), b"{}").unwrap();
    assert!(a.home.other_sync("k"));
    assert!(matches!(turn_on(&a.home, &a.api(), "k", &a.root, "Notes", None), Err(Error::Local(_))));
}

#[test]
fn names_and_addresses() {
    assert_eq!(host("https://staging.api.quiet.md"), "staging.api.quiet.md");
    assert_eq!(host("http://127.0.0.1:8787/"), "127.0.0.1_8787");
    assert_eq!(web_base("https://api.quiet.md"), "https://app.quiet.md");
    assert_eq!(web_base("https://staging.api.quiet.md"), "https://staging.app.quiet.md");
    assert_eq!(query("周 a/b?c"), "%E5%91%A8%20a/b%3Fc");
}

/// After an edit the head is taken to be where it was: one request when it
/// is, and nothing missed when it isn't (pushed or not).
#[test]
fn an_edit_assumes_the_head_and_is_corrected() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("x.md", "1");
    let lib = a.on(None).library;
    a.sync().unwrap();
    b.on(Some(&lib));
    b.sync().unwrap();
    a.write("x.md", "2");
    let n = cloud.requests().len();
    a.edit().unwrap();
    assert_eq!(cloud.requests()[n..].iter().map(|(_, p)| p.as_str()).collect::<Vec<_>>(), [format!("/v1/libraries/{lib}/commit")]);
    // B moved meanwhile, A has nothing to push: A still takes B's edit.
    b.sync().unwrap();
    b.write("y.md", "from b");
    b.edit().unwrap();
    assert_eq!(a.edit().unwrap().1.downloaded, ["y.md"]);
    // B moved, A pushes: refused, merged, pushed.
    b.write("z.md", "from b");
    b.edit().unwrap();
    a.write("w.md", "from a");
    let out = a.edit().unwrap().1;
    assert_eq!((out.downloaded, out.uploaded), (vec!["z.md".to_string()], vec!["w.md".to_string()]));
    b.sync().unwrap();
    assert_eq!(a.files(), b.files());
    assert_eq!(a.files().len(), 4);
}

/// The fake service seen through a network that drops on any request for one of `cut`, and
/// times out on a batch request asking for more than `slow` blobs (a slow link), noting which
/// blobs each batch request that went through asked for.
struct Flaky { cloud: Arc<FakeCloud>, cut: HashSet<String>, asked: std::sync::Mutex<Vec<Vec<String>>>, slow: usize }

impl Http for Flaky {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        if req.url.ends_with("/v1/objects/batch") {
            let shas: api::Shas = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
            if shas.shas.iter().any(|s| self.cut.contains(s)) { return Err(Error::Offline("cut".into())) }
            if shas.shas.len() > self.slow { return Err(Error::Offline("timed out".into())) }
            self.asked.lock().unwrap().push(shas.shas);
        } else if self.cut.iter().any(|s| req.url.ends_with(&format!("/v1/objects/{s}"))) { return Err(Error::Offline("cut".into())) }
        self.cloud.send(req)
    }
}

/// A link too slow for a full batch answer inside a request's time (a phone stuck at 9%, 0.2.1):
/// the requests get smaller until they come, and the download finishes in one go.
#[test]
fn a_slow_link_gets_smaller_requests_and_finishes() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    let pic = |i: usize| { let mut v = vec![i as u8; 40 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.to_path_buf());
    for i in 0..120 { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    for i in 0..10 { a.write(&format!("文档{i:02}.md"), &format!("第 {i} 篇")) }
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.to_path_buf(), library: lib.clone(), merge: true, paused: false, apart: false })).unwrap();
    let slow = Arc::new(Flaky { cloud: cloud.clone(), cut: HashSet::new(), asked: Default::default(), slow: 3 });
    let r = sync_folder(&Run { http: slow.clone(), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".png")).count(), 120);
    let asked = slow.asked.lock().unwrap();
    assert!(!asked.is_empty() && asked.iter().all(|s| s.len() <= 3), "{}", asked.len());
}

#[test]
fn a_first_download_comes_a_batch_at_a_time_and_goes_on_after_a_cut() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    // Pictures of 40 KB (a batch and 50 more), documents, and one 40 MB file (chunked).
    let n = crate::remote::engine::BATCH_COUNT + 50;
    let pic = |i: usize| { let mut v = vec![i as u8; 40 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let big: Vec<u8> = (0..40 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let f = Dir(a.root.to_path_buf());
    for i in 0..n { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    for i in 0..30 { a.write(&format!("文档{i:02}.md"), &format!("第 {i} 篇")) }
    f.write(".assets/录像.mov", &big).unwrap();
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());

    // The phone joins as the app does (into a folder Quiet made, put together on the first sync).
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.to_path_buf(), library: lib.clone(), merge: true, paused: false, apart: false })).unwrap();
    // The network goes when the second batch of pictures is asked for.
    let cut = (n - 50..n).map(|i| crate::remote::blob_sha(&pic(i))).collect();
    let flaky = Arc::new(Flaky { cloud: cloud.clone(), cut, asked: Default::default(), slow: usize::MAX });
    let run = |http: Arc<Flaky>| Run { http, ..b.run() };
    let seen = RefCell::new(vec![]);
    let r = sync_folder(&run(flaky.clone()), &b.link(), &|| false, &|p, d, t, _| if p == Phase::FirstDownload { seen.borrow_mut().push((d, t)) });
    // What came before is on disk, whole, and the folder says offline.
    assert_eq!(folder_state(&SyncState::Syncing { phase: Phase::FirstDownload, done: 0, total: 0, bytes: None }, &r), SyncState::Offline);
    let first = b.files_raw();
    let pics = first.keys().filter(|p| p.ends_with(".png")).count();
    assert!(pics > 0 && pics < n, "{pics} pictures after the cut; asked {:?}", flaky.asked.lock().unwrap().iter().map(|a| a.len()).collect::<Vec<_>>());
    for (p, bytes) in &first { if let Some(i) = p.strip_prefix(".assets/p").and_then(|n| n.strip_suffix(".png")) { assert_eq!(bytes, &pic(i.parse().unwrap())) } }
    // The pages come before the pictures (they sort after `.assets`), all of them.
    assert_eq!(first.keys().filter(|p| p.ends_with(".md")).count(), 30);
    assert_eq!(seen.borrow().first().map(|s| s.1), Some(n as u64 + 31), "{:?}", seen.borrow());
    // No request asks for more than one answer of the service's (`api::MAX_BATCH_BYTES`).
    assert!(flaky.asked.lock().unwrap().iter().all(|s| s.len() * 40 * 1024 <= api::MAX_BATCH_BYTES as usize));

    // Back online: it goes on, fetching nothing it already has.
    let had: HashSet<String> = first.iter().filter(|(p, _)| *p != ".quiet/format.json").map(|(_, b)| crate::remote::blob_sha(b)).collect();
    let again = Arc::new(Flaky { cloud: cloud.clone(), cut: HashSet::new(), asked: Default::default(), slow: usize::MAX });
    seen.borrow_mut().clear();
    let r = sync_folder(&run(again.clone()), &b.link(), &|| false, &|p, d, t, _| if p == Phase::FirstDownload { seen.borrow_mut().push((d, t)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.asked.lock().unwrap().iter().flatten().all(|s| !had.contains(s)));
    assert_eq!(seen.borrow().last(), Some(&(n as u64 + 31, n as u64 + 31)));
    let all = b.files_raw();
    assert_eq!(all[".assets/录像.mov"], big);
    assert_eq!(all.keys().filter(|p| p.ends_with(".png")).count(), n);
    assert_eq!(all["文档07.md"], "第 7 篇".as_bytes());
    // Nothing half written left behind.
    assert!(!all.keys().any(|p| p.ends_with(".tmp")));
}

#[test]
fn an_export_writes_large_files_in_pieces() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    let big: Vec<u8> = (0..36 * 1024 * 1024u32).map(|i| (i % 253) as u8).collect();
    Dir(a.root.to_path_buf()).write(".assets/大.mov", &big).unwrap();
    a.write("a.md", "a");
    let lib = a.on(None).library;
    let r = a.sync().unwrap();
    assert!(r.1.uploaded.len() == 2, "{r:?}");
    let dest = temp("export");
    assert_eq!(download_to(&a.run(), &lib, None, &dest).unwrap(), 2);
    assert_eq!(vfs::read(dest.join(".assets/大.mov")).unwrap(), big);
    assert_eq!(vfs::read_to_string(dest.join("a.md")).unwrap(), "a");
}

/// A folder on disk whose `settle` fails from the `n`th on (the power going before the batch reached the disk).
struct Cut { dir: Dir, n: usize, calls: std::cell::Cell<usize> }

impl Folder for Cut {
    fn list(&self) -> Result<Vec<Local>> { self.dir.list() }
    fn read(&self, p: &str) -> Result<Vec<u8>> { self.dir.read(p) }
    fn write(&self, p: &str, b: &[u8]) -> Result<()> { self.dir.write(p, b) }
    fn remove(&self, p: &str) -> Result<()> { self.dir.remove(p) }
    fn exists(&self, p: &str) -> bool { self.dir.exists(p) }
    fn write_batched(&self, p: &str, b: &[u8]) -> Result<()> { self.dir.write_batched(p, b) }
    fn settle(&self, paths: &[String]) -> Result<()> {
        self.calls.set(self.calls.get() + 1);
        if self.calls.get() >= self.n { return Err(Error::Local("power cut".into())) }
        self.dir.settle(paths)
    }
}

#[test]
fn a_batch_cut_off_before_it_settled_comes_again_and_only_it() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    // Pictures: two batches.
    let n = crate::remote::engine::BATCH_COUNT + 50;
    let pic = |i: usize| { let mut v = vec![i as u8; 40 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.to_path_buf());
    for i in 0..n { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.to_path_buf(), library: lib.clone(), merge: true, paused: false, apart: false })).unwrap();
    let flaky = Arc::new(Flaky { cloud: cloud.clone(), cut: HashSet::new(), asked: Default::default(), slow: usize::MAX });
    let run = Run { http: flaky.clone(), ..b.run() };
    // The first batch settles; the second is written, and the power goes before it settles.
    let cut = Cut { dir: Dir(b.root.to_path_buf()), n: 2, calls: Default::default() };
    assert!(sync_in(&run, &b.link(), &cut, false, &|| false, &|_, _, _, _| {}).is_err());
    // The batch being written, and what the ones before it (settled) asked for.
    let writing = State::load(&b.home.state_dir("k")).unwrap().writing;
    let second: HashSet<String> = writing.iter().map(|p| crate::remote::blob_sha(&vfs::read(a.root.join(p)).unwrap())).collect();
    let first: HashSet<String> = flaky.asked.lock().unwrap().iter().flatten().filter(|s| !second.contains(*s)).cloned().collect();
    assert!(writing.len() > 1 && !first.is_empty(), "{} written, {} settled", writing.len(), first.len());
    // What the drive lost: one of that batch gone, one torn.
    let mut lost = writing.iter();
    let (gone, torn) = (lost.next().unwrap().clone(), lost.next().unwrap().clone());
    vfs::remove_file(b.root.join(&gone)).unwrap();
    vfs::write(b.root.join(&torn), b"\x89half").unwrap();

    flaky.asked.lock().unwrap().clear();
    let r = sync_in(&run, &b.link(), &Dir(b.root.to_path_buf()), false, &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    let again: HashSet<String> = flaky.asked.lock().unwrap().iter().flatten().cloned().collect();
    // That batch comes again, whole; the one that settled doesn't.
    assert!(second.is_subset(&again), "the cut batch wasn't fetched again");
    assert!(first.is_disjoint(&again), "a settled batch was fetched again");
    assert!(State::load(&b.home.state_dir("k")).unwrap().writing.is_empty());
    let all = b.files_raw();
    for i in 0..n { assert_eq!(all[&format!(".assets/p{i:03}.png")], pic(i)) }
    assert!(!all.keys().any(|p| p.ends_with(".tmp")));
}

/// Signed out (everywhere) and in again, `on` connects a folder to the library it synced with,
/// not a new one of the same name: by its sync state here, else by the library id in its marker.
#[test]
fn signed_out_and_in_again_on_joins_the_folders_library() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write(".quiet/format.json", "{\"format\":6,\"id\":\"lib-notes\"}");
    a.write("周报.md", "a1");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    sign_out(&a.home, cloud.clone(), "macos").unwrap();
    sign_in(&a.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    a.write("周报.md", "a2");
    let l = a.on(None);
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&a.state()));
    // Another copy of the folder, with files of its own and no sync state here: its marker says.
    let b = Pc::new(&cloud, "PC");
    b.write(".quiet/format.json", "{\"format\":6,\"id\":\"lib-notes\"}");
    b.write("别的.md", "b");
    assert_eq!(b.on(None).library, lib);
    assert!(synced(&b.state()));
    assert_eq!(b.files()["周报.md"], "a2");
    assert_eq!(a.api().libraries().unwrap().len(), 1);
    // Another library's marker: a folder of its own.
    let c = Pc::new(&cloud, "Air");
    c.write(".quiet/format.json", "{\"format\":6,\"id\":\"other\"}");
    c.write("别的.md", "c");
    assert_ne!(c.on(None).library, lib);
}

/// A folder kept inside another library and synced on its own: the pictures and attachments its
/// pages take from that library's asset folder (by an old absolute path, or relative to it) are in
/// its cloud copy as its own `.assets/<name>`, so another computer (or the web) has them; nothing
/// is added to it here, coming back down writes nothing, and the outer library is left as it was.
/// The cloud follows the outer file: changed, it goes up again; gone, it goes from the cloud.
#[test]
fn a_folder_inside_a_library_takes_its_borrowed_pictures_along() {
    let cloud = Arc::new(FakeCloud::new());
    let (mut a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    let outer = a.root.to_path_buf();
    Dir(outer.clone()).write(".quiet/format.json", b"{\"format\":6}").unwrap();
    for f in [".assets/a b.png", ".assets/unused.png", ".assets/files/u1/说明.pdf"] { Dir(outer.clone()).write(f, f.as_bytes()).unwrap() }
    let _outer = std::mem::replace(&mut a.root, vfs::TestDir::alias(outer.join("Han Meimei")));
    a.write(".quiet/format.json", "{\"format\":6}");
    a.write("Signals & Clocks/Clock.md", "![](/Users/x/Documents/Quiet.md/.assets/a%20b.png)\n\n[说明](../../.assets/files/u1/说明.pdf)\n");
    let here = a.files();
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    let got = b.files();
    assert_eq!(got.get(".assets/a b.png").map(String::as_str), Some(".assets/a b.png"));
    assert_eq!(got.get(".assets/files/u1/说明.pdf").map(String::as_str), Some(".assets/files/u1/说明.pdf"));
    assert!(!got.contains_key(".assets/unused.png"));
    assert_eq!(got["Signals & Clocks/Clock.md"], here["Signals & Clocks/Clock.md"]);
    // Nothing was added here, and syncing again neither sends nor takes anything.
    let (_, out) = a.sync().unwrap();
    assert!(out.uploaded.is_empty() && out.downloaded.is_empty(), "{out:?}");
    assert_eq!(a.files(), here);
    // Changed in the outer library: the cloud follows, and still nothing lands here.
    Dir(outer.clone()).write(".assets/a b.png", b"redrawn").unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert_eq!(b.files()[".assets/a b.png"], "redrawn");
    assert_eq!(a.files(), here);
    // Another computer edits a page: it comes down, the borrowed files stay where they are.
    b.write("Signals & Clocks/Clock.md", "![](/Users/x/Documents/Quiet.md/.assets/a%20b.png)\n\n[说明](../../.assets/files/u1/说明.pdf)\n\nmore\n");
    assert!(synced(&b.state()) && synced(&a.state()));
    assert!(a.files()["Signals & Clocks/Clock.md"].ends_with("more\n"));
    assert!(!a.root.join(".assets/a b.png").exists() && !a.root.join(".assets/files").exists());
    // Removed elsewhere while a page still names it: the outer file stays, and it goes up again
    // at this computer's next sync (the one after taking the removal; the next poll at most).
    vfs::remove_file(b.root.join(".assets/files/u1/说明.pdf")).unwrap();
    assert!(synced(&b.state()) && synced(&a.state()) && synced(&a.state()) && synced(&b.state()));
    assert!(outer.join(".assets/files/u1/说明.pdf").exists());
    assert!(b.files().contains_key(".assets/files/u1/说明.pdf"));
    // Gone from the outer library: gone from the cloud.
    vfs::remove_file(outer.join(".assets/a b.png")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(!b.files().contains_key(".assets/a b.png"));
    assert!(outer.join(".assets/unused.png").exists());
}

/// A folder no library holds borrows nothing.
#[test]
fn a_folder_of_its_own_borrows_nothing() {
    let root = temp("own");
    Dir(root.to_path_buf()).write("n.md", b"![](/Users/x/Quiet.md/.assets/p.png)").unwrap();
    assert!(crate::store::Store::borrowed_assets_at(&root).unwrap().is_empty());
    assert!(!root.join(".assets").exists());
}

// ------------------------------------------------------------ a server of one's own (cloud-self-host.md)

#[test]
fn connection_links_are_read_every_way_they_come() {
    let key = "qk_abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrstu";
    let want = Connection { base: "https://quiet-sync.han.workers.dev".into(), secret: key.into() };
    for s in [
        format!("https://quiet-sync.han.workers.dev/pair#{key}"),
        format!("  https://Quiet-Sync.han.workers.dev/pair/#{key}\n"),
        format!("quiet-sync.han.workers.dev/pair#{key}"),
        format!("https://quiet-sync.han.workers.dev {key}"),
        want.app_link(),
    ] { assert_eq!(Connection::parse(&s), Some(want.clone()), "{s}"); }
    assert_eq!(Connection::parse(&want.link()), Some(want.clone()));
    assert!(want.app_link().starts_with("quietmd://open?view=sync&connect=https%3A%2F%2F"));
    assert_eq!(Connection::parse("http://localhost:8787/pair#qk_local_dev_key_000000").map(|c| c.base), Some("http://localhost:8787".into()));
    for bad in ["http://evil.example/pair#qk_aaaaaaaaaaaaaaaaaaaa", "https://x.example/pair#short", "https://x.example/pair#qk_aaaaaaaa<script>aaaaaaa", "javascript:alert(1)#qk_aaaaaaaaaaaaaaaaaaaa", "https://x.example", "", "a b c"] {
        assert_eq!(Connection::parse(bad), None, "{bad}");
    }
    // Never printed whole in logs.
    assert!(!format!("{want:?}").contains(key));
    // A server's address alone is told apart from something that isn't a link at all (what's next is said, not 「这不是链接」).
    for (s, base) in [("https://quiet-sync.han.workers.dev", "https://quiet-sync.han.workers.dev"), (" quiet-sync.han.workers.dev/ ", "https://quiet-sync.han.workers.dev"), ("https://sync.example.com/pair", "https://sync.example.com"), ("https://sync.example.com/pair#", "https://sync.example.com")] {
        assert_eq!(Connection::address_only(s).as_deref(), Some(base), "{s}");
    }
    for not in ["", "hello", "a b.example", "https://api.quiet.md", "https://x.example/pair#short", &want.link(), "javascript:alert(1)"] {
        assert_eq!(Connection::address_only(not), None, "{not}");
    }
}

#[test]
fn servers_connected_before_are_found_again() {
    let data = temp("known");
    assert!(known_servers(&data).is_empty());
    // state left by two servers (a third is Quiet's own, not offered), none chosen any more
    for h in ["quiet-sync.han.workers.dev", "sync.example.com", "api.quiet.md"] {
        let d = data.join("cloud").join(h);
        vfs::create_dir_all(&d).unwrap();
        vfs::write(d.join("config.json"), b"{}").unwrap();
    }
    let k = known_servers(&data);
    assert_eq!(k.len(), 2);
    assert!(k.contains(&"https://quiet-sync.han.workers.dev".to_string()) && k.contains(&"https://sync.example.com".to_string()));
    // the one chosen last comes first
    select(&data, Some("https://sync.example.com")).unwrap();
    select(&data, None).unwrap();
    assert_eq!(known_servers(&data)[0], "https://sync.example.com");
}

#[test]
fn a_device_connects_with_the_key_and_another_with_a_pairing_code() {
    let cloud = Arc::new(FakeCloud::self_hosted("qk_the_server_key_000000000000"));
    let data = temp("self-a");
    let a = Home::at(&data, BASE);
    let c = Connection::parse(&format!("{BASE}/pair#qk_the_server_key_000000000000")).unwrap();
    let user = connect_in(&a, cloud.clone(), &c, "macos").unwrap();
    assert_eq!(user.plan, "self");
    assert!(a.token().is_some());
    // A wrong key is refused and keeps nothing.
    let b_dir = temp("self-b");
    let b = Home::at(&b_dir, BASE);
    let wrong = Connection { base: BASE.into(), secret: "qk_not_it_0000000000000000".into() };
    assert!(matches!(connect_in(&b, cloud.clone(), &wrong, "macos"), Err(Error::Auth(_))));
    assert!(b.token().is_none());
    // The first device makes a code; the second connects with it, once.
    let code = a.api(cloud.clone(), "macos").pair_code().unwrap();
    let pc = Connection::parse(&code.link).unwrap();
    assert_eq!(pc.secret, code.code);
    connect_in(&b, cloud.clone(), &Connection { base: BASE.into(), secret: code.code.clone() }, "ios").unwrap();
    let c3_dir = temp("self-c");
    let c3 = Home::at(&c3_dir, BASE);
    assert!(connect_in(&c3, cloud.clone(), &Connection { base: BASE.into(), secret: code.code }, "ios").is_err());
    // A new key: the old link stops working, connected devices stay.
    let k = a.api(cloud.clone(), "macos").rotate_key().unwrap();
    assert!(connect_in(&c3, cloud.clone(), &c, "ios").is_err());
    connect_in(&c3, cloud.clone(), &Connection { base: BASE.into(), secret: k.key }, "ios").unwrap();
    assert!(b.api(cloud.clone(), "ios").me().is_ok());
    // Quiet's own service isn't one to connect to with a key.
    let official = Arc::new(FakeCloud::new());
    let d_dir = temp("self-d");
    assert!(connect_in(&Home::at(&d_dir, BASE), official, &c, "macos").is_err());
}

#[test]
fn two_devices_sync_through_a_server_of_their_own() {
    let cloud = Arc::new(FakeCloud::self_hosted("qk_the_server_key_000000000000"));
    let c = Connection { base: BASE.into(), secret: "qk_the_server_key_000000000000".into() };
    let pc = |name: &str| {
        let hd = temp(&format!("{name}-home"));
        let p = Pc { home: Home::at(&hd, BASE), _home: hd, cloud: cloud.clone(), root: temp(name), name: name.into(), id: format!("id-{name}") };
        connect_in(&p.home, cloud.clone(), &c, "macos").unwrap();
        p
    };
    let (a, b) = (pc("a"), pc("b"));
    a.write("note.md", "hello from a");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(b.files().get("note.md").map(String::as_str), Some("hello from a"));
    b.write("note.md", "edited on b");
    assert!(synced(&b.state()));
    assert!(synced(&a.state()));
    assert_eq!(a.files().get("note.md").map(String::as_str), Some("edited on b"));
}

#[test]
fn the_server_chosen_is_kept_per_device() {
    let data = temp("chosen");
    assert_eq!(selected(&data), None);
    select(&data, Some("https://quiet-sync.han.workers.dev/")).unwrap();
    assert_eq!(selected(&data).as_deref(), Some("https://quiet-sync.han.workers.dev"));
    select(&data, None).unwrap();
    select(&data, None).unwrap();
    assert_eq!(selected(&data), None);
    // Back on Quiet's service, the own one is remembered to go back to.
    assert_eq!(last_own(&data).as_deref(), Some("https://quiet-sync.han.workers.dev"));
    assert!(is_official("https://api.quiet.md") && is_official("https://staging.api.quiet.md") && !is_official("https://quiet-sync.han.workers.dev"));
    assert!(Home::at(&data, "https://quiet-sync.han.workers.dev").self_hosted());
}


// ------------------------------------------------------------ live plans and pausing (0.2.4)

/// A first upload's plan follows the folder (a Windows report, 0.2.3: notes removed while it
/// went still counted in its 1,331): removed files drop out of the total, new ones are added,
/// one changed after it went up goes again as it is now; the bar never goes back.
#[test]
fn a_first_upload_follows_the_folder_as_it_changes() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Windows"), Pc::new(&cloud, "Mac"));
    for i in 0..150 { a.write(&format!("笔记{i:03}.md"), &format!("第 {i} 篇")) }
    let lib = a.on(None).library;
    let seen = RefCell::new(vec![]);
    let changed = std::cell::Cell::new(false);
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|p, d, t, bytes| if p == Phase::FirstUpload {
        seen.borrow_mut().push((d, t, bytes));
        if d >= 50 && !changed.replace(true) {
            for i in 100..110 { vfs::remove_file(a.root.join(format!("笔记{i:03}.md"))).unwrap() }
            a.write("笔记000.md", "改过");
            for i in 0..5 { a.write(&format!("新{i}.md"), "新") }
        }
    });
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    let seen = seen.into_inner();
    assert_eq!(seen.first().map(|s| s.1), Some(150));
    assert_eq!(seen.last().map(|s| (s.0, s.1)), Some((145, 145)), "{seen:?}");
    let parts: Vec<f64> = seen.iter().filter_map(|(_, _, b)| b.map(|(x, y)| x as f64 / y.max(1) as f64)).collect();
    assert!(parts.windows(2).all(|w| w[1] >= w[0]), "{parts:?}");
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(a.files(), b.files());
    assert_eq!(b.files().get("笔记000.md").map(String::as_str), Some("改过"));
    assert!(!b.files().contains_key("笔记105.md") && b.files().contains_key("新4.md"));
}

/// The fake service through a network the person pauses in the middle of the `at`-th request to
/// a route ending in `route`; noting the blobs each upload carried.
struct Pausing { cloud: Arc<FakeCloud>, stop: Arc<std::sync::atomic::AtomicBool>, route: &'static str, at: usize, n: std::sync::atomic::AtomicUsize, uploaded: std::sync::Mutex<Vec<String>>, pressed: std::sync::Mutex<Option<std::time::Instant>> }

impl Pausing {
    fn new(cloud: &Arc<FakeCloud>, route: &'static str, at: usize) -> Arc<Pausing> {
        Arc::new(Pausing { cloud: cloud.clone(), stop: Arc::default(), route, at, n: Default::default(), uploaded: Default::default(), pressed: Default::default() })
    }
}

impl Http for Pausing {
    fn send(&self, req: Request) -> Result<crate::remote::Response> { self.cloud.send(req) }
    fn send_until(&self, req: Request, _sent: &dyn Fn(u64), stop: &Arc<std::sync::atomic::AtomicBool>) -> Result<crate::remote::Response> {
        use std::sync::atomic::Ordering::SeqCst;
        if req.url.ends_with(self.route) && self.n.fetch_add(1, SeqCst) == self.at { *self.pressed.lock().unwrap() = Some(std::time::Instant::now()); self.stop.store(true, SeqCst) }
        if stop.load(SeqCst) { return Err(Error::Offline(crate::remote::PAUSED.into())) }
        if req.url.ends_with("/v1/objects/upload") { self.uploaded.lock().unwrap().extend(api::decode_batch(req.body.as_deref().unwrap()).unwrap().into_iter().map(|(s, _, _)| s)) }
        self.cloud.send(req)
    }
}

/// Pause takes hold in the middle of a request (0.2.3 waited for the whole first upload to end):
/// paused where it was, and later (the app quit and opened again) it goes on, sending nothing again.
#[test]
fn pause_takes_hold_in_the_middle_of_an_upload_and_it_goes_on_from_there() {
    use std::sync::atomic::Ordering::SeqCst;
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Windows"), Pc::new(&cloud, "Mac"));
    for i in 0..150 { a.write(&format!("笔记{i:03}.md"), &format!("第 {i} 篇 {}", "字".repeat(200))) }
    let lib = a.on(None).library;
    let http = Pausing::new(&cloud, "/v1/objects/upload", 1);
    let stop = http.stop.clone();
    let r = sync_folder(&Run { http: http.clone(), stop: Some(stop.clone()), ..a.run() }, &a.link(), &|| stop.load(SeqCst), &|_, _, _, _| {});
    let t = http.pressed.lock().unwrap().expect("pressed");
    assert!(matches!(r, Ok((Done::Paused { done: 50, total: 150 }, _))), "{r:?}");
    assert_eq!(folder_state(&SyncState::Off, &r), SyncState::Paused { done: 50, total: 150 });
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
    let before: HashSet<String> = http.uploaded.lock().unwrap().iter().cloned().collect();
    assert!(!before.is_empty());
    let again = Pausing::new(&cloud, "/v1/objects/upload", usize::MAX);
    let r = sync_folder(&Run { http: again.clone(), stop: Some(again.stop.clone()), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.uploaded.lock().unwrap().iter().all(|s| !before.contains(s)));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(a.files(), b.files());
}

/// A first download pauses in the middle of a batch the same way, and goes on; a file made here
/// meanwhile is kept and goes up.
#[test]
fn pause_takes_hold_in_the_middle_of_a_download_and_nothing_made_meanwhile_is_lost() {
    use std::sync::atomic::Ordering::SeqCst;
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    let pic = |i: usize| { let mut v = vec![i as u8; 100 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.to_path_buf());
    for i in 0..200 { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    a.write("周报.md", "a");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.to_path_buf(), library: lib.clone(), merge: true, paused: false, apart: false })).unwrap();
    let http = Pausing::new(&cloud, "/v1/objects/batch", 1);
    let stop = http.stop.clone();
    let r = sync_folder(&Run { http: http.clone(), stop: Some(stop.clone()), ..b.run() }, &b.link(), &|| stop.load(SeqCst), &|_, _, _, _| {});
    assert!(matches!(r, Ok((Done::Paused { .. }, _))), "{r:?}");
    let pics = b.files_raw().keys().filter(|p| p.ends_with(".png")).count();
    assert!(pics < 200, "{pics}");
    b.write("路上写的.md", "新");
    let again = Pausing::new(&cloud, "/v1/objects/batch", usize::MAX);
    let r = sync_folder(&Run { http: again.clone(), stop: Some(again.stop.clone()), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".png")).count(), 200);
    assert!(synced(&a.state()));
    assert_eq!(a.files_raw().get("路上写的.md").map(|b| b.as_slice()), Some("新".as_bytes()));
}

// ------------------------------------------------------------ several devices through a bad network

/// Seeded random numbers (xorshift), as the edit fuzzer's.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 >> 12; self.0 ^= self.0 << 25; self.0 ^= self.0 >> 27; self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) }
    fn below(&mut self, n: usize) -> usize { (self.next() % n.max(1) as u64) as usize }
}

/// The fake service through a bad network, faults drawn from a seed: a request lost before it
/// arrives, an answer lost after the service acted on it, a server error; and a pause pressed in
/// the middle of a request. `calm` turns the faults off.
struct Chaos { cloud: Arc<FakeCloud>, rng: std::sync::Mutex<Rng>, calm: std::sync::atomic::AtomicBool, stop: Arc<std::sync::atomic::AtomicBool> }

impl Http for Chaos {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        use std::sync::atomic::Ordering::SeqCst;
        if !self.calm.load(SeqCst) {
            let roll = self.rng.lock().unwrap().below(100);
            match roll {
                0..4 => return Err(Error::Offline("lost on the way".into())),
                4..7 => { let _ = self.cloud.send(req); return Err(Error::Offline("answer lost".into())) }
                7..9 => return Ok(crate::remote::Response { status: 500, headers: vec![], body: br#"{"error":{"code":"internal","message":"chaos"}}"#.to_vec() }),
                9..11 => { self.stop.store(true, SeqCst); return Err(Error::Offline(crate::remote::PAUSED.into())) }
                _ => {}
            }
        }
        self.cloud.send(req)
    }
    fn send_until(&self, req: Request, _sent: &dyn Fn(u64), stop: &Arc<std::sync::atomic::AtomicBool>) -> Result<crate::remote::Response> {
        if stop.load(std::sync::atomic::Ordering::SeqCst) { return Err(Error::Offline(crate::remote::PAUSED.into())) }
        self.send(req)
    }
}

fn seeds() -> u64 { std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(4) }

/// Three devices edit, remove, move and add files and pictures, sync through a bad network and
/// get paused in the middle of requests; once the network is good they all hold the same files,
/// and what each wrote last is there. `FDL_FUZZ_SEEDS` sets how many seeds (4 by default).
#[test]
fn devices_converge_through_a_bad_network() {
    use std::sync::atomic::Ordering::SeqCst;
    for seed in 1..=seeds() {
        let cloud = Arc::new(FakeCloud::new());
        let pcs = [Pc::new(&cloud, "Mac"), Pc::new(&cloud, "Windows"), Pc::new(&cloud, "iPhone")];
        let nets: Vec<Arc<Chaos>> = (0..3).map(|i| Arc::new(Chaos { cloud: cloud.clone(), rng: std::sync::Mutex::new(Rng(seed * 7919 + i)), calm: Default::default(), stop: Arc::default() })).collect();
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        for i in 0..60 { pcs[0].write(&format!("初始{i:02}.md"), &format!("{seed}-{i}")) }
        let lib = pcs[0].on(None).library;
        assert!(synced(&pcs[0].state()), "seed {seed}");
        // They joined to put their folders together with it (as a phone or the web does).
        for p in &pcs[1..] { p.on(Some(&lib)); p.home.update(|c| if let Some(l) = c.link_mut("k") { l.merge = true }).unwrap(); }
        let sync = |i: usize| {
            let net = &nets[i];
            let run = Run { http: net.clone(), stop: Some(net.stop.clone()), ..pcs[i].run() };
            let r = sync_folder(&run, &pcs[i].link(), &|| net.stop.load(SeqCst), &|_, _, _, _| {});
            // Paused: the person goes on later.
            if matches!(r, Ok((Done::Paused { .. }, _))) { net.stop.store(false, SeqCst) }
            r
        };
        for step in 0..80 {
            let i = rng.below(3);
            let p = &pcs[i];
            let names: Vec<String> = p.files_raw().into_keys().filter(|n| !n.starts_with('.')).collect();
            match rng.below(10) {
                0 | 1 => p.write(&format!("新{step}-{i}.md"), &format!("{seed} {step}")),
                2 | 3 if !names.is_empty() => { let n = &names[rng.below(names.len())]; p.write(n, &format!("改 {seed} {step} {i}")) }
                4 if !names.is_empty() => { let n = &names[rng.below(names.len())]; let _ = vfs::remove_file(p.root.join(n)); }
                5 if !names.is_empty() => { let n = &names[rng.below(names.len())]; let _ = vfs::rename(p.root.join(n), p.root.join(format!("移{step}-{n}"))); }
                6 => Dir(p.root.to_path_buf()).write(&format!(".assets/图{step}.png"), &[0x89, step as u8, i as u8, rng.below(256) as u8]).unwrap(),
                _ => { let _ = sync(i); }
            }
        }
        for n in &nets { n.calm.store(true, SeqCst); n.stop.store(false, SeqCst) }
        for (i, p) in pcs.iter().enumerate() { p.write(&format!("最后-{i}.md"), &format!("{seed} last {i}")) }
        for _ in 0..4 { for i in 0..3 { let r = sync(i); assert!(r.is_ok(), "seed {seed}: {r:?}"); } }
        let all = |p: &Pc| p.files_raw().into_iter().filter(|(n, _)| !n.starts_with(".quiet/")).collect::<BTreeMap<_, _>>();
        let first = all(&pcs[0]);
        for p in &pcs[1..] { assert_eq!(all(p), first, "seed {seed}: {} differs from Mac", p.name) }
        for i in 0..3 { assert_eq!(first.get(&format!("最后-{i}.md")), Some(&format!("{seed} last {i}").into_bytes()), "seed {seed}") }
    }
}

/// Signing in with an email code: asked for, a wrong one refused, the right one keeps the session; codes typed full-width or pasted with spaces read the same.
#[test]
fn signing_in_with_an_email_code_keeps_the_session_here() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("email-home");
    let home = Home::at(&home_dir, BASE);
    let sent = home.api(cloud.clone(), "macos").email_start("e@example.com").unwrap();
    assert_eq!((sent.resend_after, sent.expires_in), (60, 600));
    assert!(matches!(sign_in_email(&home, cloud.clone(), "e@example.com", "000000", "macos"), Err(Error::Auth(m)) if m == api::EMAIL_CODE_WRONG));
    assert!(home.token().is_none());
    assert_eq!(clean_code("１２３ ４５６"), "123456");
    assert_eq!(clean_code(" 123-456\n"), "123456");
    let u = sign_in_email(&home, cloud.clone(), "E@example.com", &clean_code("１２３４５６"), "macos").unwrap();
    assert_eq!(u.email, "e@example.com");
    assert_eq!(home.api(cloud.clone(), "macos").me().unwrap().user.email, "e@example.com");
}

/// An Obsidian vault synced as a folder: the pictures its notes show from `attachments/` (not
/// `.assets/`) go up with them, and on the other computer the note shows them, by a relative link
/// and by `![[…]]` across the vault (its `.obsidian/app.json` came along, the rest of `.obsidian/`
/// did not); a PDF and `.markdown` too, never `node_modules/` nor what no page shows.
#[test]
fn a_vaults_attachments_folder_comes_along_and_its_notes_show_the_pictures() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    let png: Vec<u8> = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0u8, 1, 2, 255, 254]].concat();
    a.write(".obsidian/app.json", r#"{"attachmentFolderPath":"attachments"}"#);
    a.write(".obsidian/workspace.json", "{}");
    a.write(".obsidian/plugins/p/main.js", "x");
    a.write("Notes/Page.md", "# Page\n\n![](../attachments/a%20b.png)\n\n![[shot.png]]\n");
    Dir(a.root.to_path_buf()).write("attachments/a b.png", &png).unwrap();
    Dir(a.root.to_path_buf()).write("attachments/shot.png", &png[..6]).unwrap();
    a.write("attachments/paper.pdf", "%PDF-1.4");
    a.write("Notes/old.markdown", "old");
    a.write("node_modules/x/logo.png", "no");
    a.write("tools/run.sh", "no");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()), "{:?}", b.state());
    let got = b.files_raw();
    assert_eq!(got["attachments/a b.png"], png);
    assert_eq!(got["attachments/shot.png"], png[..6]);
    for p in ["attachments/paper.pdf", "Notes/old.markdown", ".obsidian/app.json", "Notes/Page.md"] { assert!(got.contains_key(p), "{p}: {:?}", got.keys()) }
    for p in [".obsidian/workspace.json", ".obsidian/plugins/p/main.js", "node_modules/x/logo.png", "tools/run.sh"] { assert!(!got.contains_key(p), "{p}") }
    // The note on B: both pictures are files there.
    let mut s = crate::store::Store::open_at(b.root.to_path_buf()).unwrap();
    let page = s.list().into_iter().find(|e| e.meta.rel == "Notes/Page.md").expect("listed").id;
    let srcs = s.load(&page).unwrap().asset_sources();
    assert_eq!(srcs.len(), 2, "{srcs:?}");
    for src in &srcs { assert!(crate::paths::resolve(src, &b.root.join("Notes")).is_file(), "{src} shows on B"); }
    // A picture added to the vault later goes the same way.
    drop(s);
    a.write("attachments/new.webp", "webp");
    assert!(synced(&a.state()) && synced(&b.state()));
    assert_eq!(b.files_raw()["attachments/new.webp"], b"webp");
}

/// An empty folder (made in the app, or emptied there) is a folder on the other device too, and
/// one removed goes there too; a folder made empty by removing the last page stays, a hidden or
/// a dependency folder never goes. Nothing is written into the folder for it.
#[test]
fn empty_folders_sync_and_go() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Web"), Pc::new(&cloud, "CLI"));
    a.write("周报.md", "a");
    for d in ["空", "项目/子文件夹", ".hidden", "node_modules"] { vfs::create_dir_all(a.root.join(d)).unwrap() }
    a.write("项目/.DS_Store", "finder");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.on(Some(&lib));
    assert!(synced(&b.state()), "{:?}", b.state());
    for d in ["空", "项目/子文件夹"] { assert!(b.root.join(d).is_dir(), "{d} came") }
    for d in [".hidden", "node_modules"] { assert!(!b.root.join(d).exists(), "{d} stayed") }
    // No file for it, on either side.
    assert!(!b.root.join("空").join(engine::FOLDER_MARK).exists() && !a.root.join("空").join(engine::FOLDER_MARK).exists());
    assert_eq!(vfs::read_dir(b.root.join("空")).unwrap().count(), 0);
    // A page put in it: the page comes, the folder stays.
    a.write("空/页.md", "p");
    assert!(synced(&a.state()) && synced(&b.state()));
    assert_eq!(b.files()["空/页.md"], "p");
    // The page deleted, the folder kept (emptied here): still a folder there.
    vfs::remove_file(a.root.join("空/页.md")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(b.root.join("空").is_dir() && !b.root.join("空/页.md").exists());
    // The folder deleted: gone there too, its litter with it.
    vfs::write(b.root.join("空/.DS_Store"), "finder").unwrap();
    vfs::remove_dir_all(a.root.join("空")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(!b.root.join("空").exists());
    // Made on the other side, back the other way.
    vfs::create_dir_all(b.root.join("新文件夹")).unwrap();
    assert!(synced(&b.state()) && synced(&a.state()));
    assert!(a.root.join("新文件夹").is_dir());
    // A folder with a page in it removed as a whole: nothing left behind.
    vfs::remove_dir_all(a.root.join("项目")).unwrap();
    assert!(synced(&a.state()) && synced(&b.state()));
    assert!(!b.root.join("项目").exists());
}

/// The fake service, noting how many requests to `route` are under way at once (each held a
/// moment, as the service holds them) and every request's route in the order they ended; the
/// `fail`-th request to `route` is dropped.
struct Crowd { cloud: Arc<FakeCloud>, route: &'static str, fail: usize, n: std::sync::atomic::AtomicUsize, now: std::sync::atomic::AtomicUsize, most: std::sync::atomic::AtomicUsize, log: std::sync::Mutex<Vec<String>> }

impl Crowd {
    fn new(cloud: &Arc<FakeCloud>, route: &'static str, fail: usize) -> Arc<Crowd> {
        Arc::new(Crowd { cloud: cloud.clone(), route, fail, n: Default::default(), now: Default::default(), most: Default::default(), log: Default::default() })
    }
    fn most(&self) -> usize { self.most.load(std::sync::atomic::Ordering::SeqCst) }
    fn log(&self) -> Vec<String> { self.log.lock().unwrap().clone() }
}

impl Http for Crowd {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        use std::sync::atomic::Ordering::SeqCst;
        let route = req.url.rsplit_once("/v1/").map_or(req.url.clone(), |(_, r)| r.to_string());
        if req.url.ends_with(self.route) {
            let k = self.n.fetch_add(1, SeqCst) + 1;
            self.most.fetch_max(self.now.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.now.fetch_sub(1, SeqCst);
            if k == self.fail { return Err(Error::Offline("dropped".into())) }
        }
        let r = self.cloud.send(req);
        self.log.lock().unwrap().push(route);
        r
    }
}

/// A first upload's requests go several at a time (on the service each is a Worker of its own,
/// whose storage writes go six at a time: one after another, 1000 notes took a minute), the
/// commit only once all of them are in; the progress still only moves on, to the end.
#[test]
fn a_first_upload_sends_several_requests_at_a_time_and_the_commit_last() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    // 45 files of 900 KB: a dozen requests of about 4 MB.
    for i in 0..45 { a.write(&format!("n{i:02}.md"), &format!("{i:02}").repeat(450 * 1024)); }
    let lib = a.on(None).library;
    let crowd = Crowd::new(&cloud, "/v1/objects/upload", 0);
    let seen = RefCell::new(vec![]);
    let r = sync_folder(&Run { http: crowd.clone(), ..a.run() }, &a.link(), &|| false, &|p, d, t, b| if p == Phase::FirstUpload { seen.borrow_mut().push((d, t, b.unwrap().0)) });
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    let ups = crowd.log().iter().filter(|r| r.as_str() == "objects/upload").count();
    assert!(ups >= 8, "{ups} upload requests");
    assert!(crowd.most() > 1 && crowd.most() <= super::super::client::UPLOAD_PARALLEL, "{} at once", crowd.most());
    let log = crowd.log();
    let commit = log.iter().rposition(|r| r.ends_with("/commit")).expect("a commit");
    assert!(log.iter().rposition(|r| r == "objects/upload").unwrap() < commit, "{log:?}");
    let s = seen.borrow();
    assert!(s.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].2 <= w[1].2), "{s:?}");
    assert_eq!(s.last().map(|x| (x.0, x.1)), Some((45, 45)));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(b.files(), a.files());
}

/// One of a first upload's requests dropped: the others under way end, none is started after it,
/// the head doesn't move; the next sync sends only what didn't get there and finishes.
#[test]
fn a_dropped_request_ends_a_first_upload_and_the_next_sync_finishes_it() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    for i in 0..45 { a.write(&format!("n{i:02}.md"), &format!("{i:02}").repeat(450 * 1024)); }
    let lib = a.on(None).library;
    let crowd = Crowd::new(&cloud, "/v1/objects/upload", 3);
    let r = sync_folder(&Run { http: crowd.clone(), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(matches!(r, Err(Error::Offline(_))), "{r:?}");
    let log = crowd.log();
    assert!(!log.iter().any(|r| r.ends_with("/commit")), "{log:?}");
    let sent = log.iter().filter(|r| r.as_str() == "objects/upload").count();
    assert!(sent < 12, "{sent} requests after the dropped one");
    let again = Crowd::new(&cloud, "/v1/objects/upload", 0);
    let r = sync_folder(&Run { http: again.clone(), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.log().iter().filter(|r| r.as_str() == "objects/upload").count() < 12 + 1 - sent.min(12));
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(b.files(), a.files());
}

/// A first upload cut off halfway, then the person signs out and in again (a self-hosted server's
/// report, 2026-12-12: 断开、刷新、重新登录): on again goes back to the same cloud folder, not a
/// second one, sends only what didn't get there, and another device gets every file.
#[test]
fn a_first_upload_cut_off_then_signing_out_and_in_finishes_into_the_same_folder() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    for i in 0..45 { a.write(&format!("n{i:02}.md"), &format!("{i:02}").repeat(450 * 1024)); }
    let lib = a.on(None).library;
    let crowd = Crowd::new(&cloud, "/v1/objects/upload", 3);
    let r = sync_folder(&Run { http: crowd.clone(), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(matches!(r, Err(Error::Offline(_))), "{r:?}");
    let sent = crowd.log().iter().filter(|r| r.as_str() == "objects/upload").count();
    sign_out(&a.home, cloud.clone(), "macos").unwrap();
    sign_in(&a.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    assert_eq!(a.on(None).library, lib, "a second cloud folder after signing in again");
    assert_eq!(a.api().libraries().unwrap().len(), 1);
    let again = Crowd::new(&cloud, "/v1/objects/upload", 0);
    let r = sync_folder(&Run { http: again.clone(), ..a.run() }, &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(again.log().iter().filter(|r| r.as_str() == "objects/upload").count() < 12 + 1 - sent.min(12));
    let b = Pc::new(&cloud, "PC");
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    assert_eq!(b.files(), a.files());
}

/// A computer's first download asks for its batch eight requests at a time (four on a phone).
#[test]
fn a_first_download_asks_several_requests_at_a_time() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
    let pic = |i: usize| { let mut v = vec![i as u8; 100 * 1024]; v[0] = 0x89; v[1] = (i >> 8) as u8; v };
    let f = Dir(a.root.to_path_buf());
    for i in 0..300 { f.write(&format!(".assets/p{i:03}.png"), &pic(i)).unwrap() }
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    b.write(".quiet/format.json", "{}");
    b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.to_path_buf(), library: lib.clone(), merge: true, paused: false, apart: false })).unwrap();
    let crowd = Crowd::new(&cloud, "/v1/objects/batch", 0);
    let r = sync_folder(&Run { http: crowd.clone(), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".png")).count(), 300);
    let most = crowd.most();
    assert!(most > 4.min(super::super::client::PARALLEL - 1) && most <= super::super::client::PARALLEL, "{most} at once");
}

/// A first download's next batch is fetched while the one before is written (`prefetch`), and
/// that answer is the one used: every file asked for once, none twice; one of its requests
/// dropped, the batch still comes whole.
#[test]
fn a_first_download_fetches_the_next_batch_meanwhile_and_asks_for_nothing_twice() {
    struct Asked { cloud: Arc<FakeCloud>, shas: std::sync::Mutex<Vec<String>>, drop: usize, n: std::sync::atomic::AtomicUsize }
    impl Http for Asked {
        fn send(&self, req: Request) -> Result<crate::remote::Response> {
            if req.url.ends_with("/v1/objects/batch") {
                let k = self.n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if k == self.drop { return Err(Error::Offline("dropped".into())) }
                let v: serde_json::Value = serde_json::from_slice(req.body.as_deref().unwrap_or_default()).unwrap();
                self.shas.lock().unwrap().extend(v["shas"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()));
            }
            self.cloud.send(req)
        }
    }
    for drop in [0, super::super::client::PARALLEL + 2] {
        let cloud = Arc::new(FakeCloud::new());
        let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "iPhone"));
        let n = crate::remote::engine::BATCH_COUNT * 2 + 40;
        let f = Dir(a.root.to_path_buf());
        for i in 0..n { f.write(&format!("n{i:04}.md"), format!("第 {i} 篇").as_bytes()).unwrap() }
        let lib = a.on(None).library;
        assert!(synced(&a.state()));
        b.write(".quiet/format.json", "{}");
        b.home.update(|c| c.folders.push(Link { key: "k".into(), path: b.root.to_path_buf(), library: lib.clone(), merge: true, paused: false, apart: false })).unwrap();
        let asked = Arc::new(Asked { cloud: cloud.clone(), shas: Default::default(), drop, n: Default::default() });
        let r = sync_folder(&Run { http: asked.clone(), ..b.run() }, &b.link(), &|| false, &|_, _, _, _| {});
        assert!(synced(&folder_state(&SyncState::Off, &r)), "drop {drop}: {r:?}");
        assert_eq!(b.files_raw().keys().filter(|p| p.ends_with(".md")).count(), n, "drop {drop}");
        let shas = asked.shas.lock().unwrap().clone();
        let once: std::collections::HashSet<_> = shas.iter().collect();
        assert_eq!(once.len(), shas.len(), "drop {drop}: asked for some twice");
        assert!(shas.len() >= n, "drop {drop}: {} asked", shas.len());
    }
}

/// A first upload of many files keeps each one's base for later merges (written without pushing
/// each through the drive's cache): two devices editing different paragraphs of one merge.
#[test]
fn a_big_first_upload_keeps_the_bases_merges_need() {
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    for i in 0..40 { a.write(&format!("n{i:02}.md"), &format!("# 第 {i} 篇\n\n第一段\n\n第二段\n")); }
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    let bases = a.home.state_dir("k").join("base");
    for (p, text) in a.files() { assert!(bases.join(crate::remote::blob_sha(text.as_bytes())).fs_is_file(), "no base for {p}") }
    b.on(Some(&lib));
    assert!(synced(&b.state()));
    a.write("n07.md", "# 第 7 篇\n\n第一段，Mac 改的\n\n第二段\n");
    b.write("n07.md", "# 第 7 篇\n\n第一段\n\n第二段，PC 改的\n");
    assert!(synced(&b.state()));
    assert!(synced(&a.state()));
    assert_eq!(a.files()["n07.md"], "# 第 7 篇\n\n第一段，Mac 改的\n\n第二段，PC 改的\n");
}

/// A service from before 云端空间's lists (2026-12-09, or a self-hosted one not updated): no `types` in its
/// space, no route for the lists, and a history/clear that clears everything whatever the body says.
struct OldService { cleared: std::sync::Mutex<Vec<Option<Vec<u8>>>> }

impl Http for OldService {
    fn send(&self, req: Request) -> Result<crate::remote::Response> {
        let ok = |b: &str| Ok(crate::remote::Response { status: 200, headers: vec![], body: b.as_bytes().to_vec() });
        let space = r#"{"usage":{"current":10,"history":5,"quota":100},"libraries":[{"id":"l","name":"Notes","current":{"bytes":10,"files":1},"kinds":{"documents":{"bytes":10,"files":1},"attachments":{"bytes":0,"files":0},"trash":{"bytes":0,"files":0},"other":{"bytes":0,"files":0}},"history":{"bytes":5,"files":2}}]}"#;
        let path = req.url.split("://").nth(1).and_then(|u| u.find('/').map(|i| &u[i..])).unwrap_or("").split('?').next().unwrap_or("").to_string();
        match (req.method.as_str(), path.as_str()) {
            ("GET", "/v1/me/space") => ok(space),
            ("POST", "/v1/libraries/l/history/clear") => { self.cleared.lock().unwrap().push(req.body.clone()); ok(space) }
            (m, p) => Ok(crate::remote::Response { status: 404, headers: vec![], body: format!(r#"{{"error":{{"code":"not_found","message":"no route {m} {p}"}}}}"#).into_bytes() }),
        }
    }
}

/// The app ahead of its service: what the service can't do yet reads as unsupported, not as an error to show,
/// and nothing that would clear more than asked reaches it; what it could do before still works.
#[test]
fn an_older_service_is_asked_only_what_it_can_do() {
    let old = Arc::new(OldService { cleared: Default::default() });
    let api = Api { http: old.clone(), base: "https://old.test".into(), token: Some("t".into()), app: "test".into() };
    let sp = api.space().unwrap();
    assert!(!sp.libraries[0].types.known);
    let e = api.space_files("l", api::SpaceList::Files, None, api::SpaceSort::Size, 0, 8).unwrap_err();
    assert!(api::unsupported(&e), "{e}");
    // clearing by file, time, deleted files or .quiet would clear it all there: refused before it is sent
    for what in [api::ClearHistory { deleted: true, ..Default::default() }, api::ClearHistory { before: Some(1), ..Default::default() }, api::ClearHistory { paths: vec!["a.md".into()], ..Default::default() }] {
        assert!(api::unsupported(&api.clear("l", &what).unwrap_err()));
    }
    assert!(old.cleared.lock().unwrap().is_empty());
    // 清除全部历史版本 is the old request, and goes through
    api.clear_history("l").unwrap();
    assert_eq!(*old.cleared.lock().unwrap(), vec![None]);
}

/// Sync turned on while the cloud has a folder of the same name, nobody asked (local::recognize): the same
/// folder by its marker, joined whatever the files; one that holds mostly the same files, joined; another,
/// uploaded as `Notes (2)`. 和云端那个分开 (`Some("")`) sends a joined one up again as a new folder.
#[test]
fn a_folder_of_the_same_name_is_recognized_or_uploaded_apart() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write(".quiet/format.json", r#"{"format":6,"id":"f-1"}"#);
    for i in 0..5 { a.write(&format!("n{i}.md"), &format!("note {i}")) }
    let lib = a.on(None).library;
    a.sync().unwrap();
    // 1. the same folder (its marker), here with other files: joined, the two put together
    let b = Pc::new(&cloud, "Preview");
    b.write(".quiet/format.json", r#"{"format":6,"id":"f-1"}"#);
    b.write("only-here.md", "new");
    let l = b.on(None);
    assert_eq!((l.library.as_str(), l.merge), (lib.as_str(), true));
    assert!(synced(&b.state()));
    assert!(b.files().contains_key("n0.md") && b.files().contains_key("only-here.md"), "{:?}", b.files().keys());
    // 2. no marker, mostly the same files (a copy, one changed): joined
    let c = Pc::new(&cloud, "Air");
    for i in 0..5 { c.write(&format!("n{i}.md"), &format!("note {i}")) }
    c.write("n4.md", "changed");
    assert_eq!(c.on(None).library, lib);
    // 3. a few in common only (two of seven): another folder, uploaded as Notes (2)
    let d = Pc::new(&cloud, "PC");
    for i in 0..2 { d.write(&format!("n{i}.md"), &format!("note {i}")) }
    for i in 0..5 { d.write(&format!("other{i}.md"), "x") }
    let dl = d.on(None).library;
    assert_ne!(dl, lib);
    let names: Vec<String> = a.api().libraries().unwrap().into_iter().map(|l| l.name).collect();
    assert!(names.contains(&"Notes".to_string()) && names.contains(&"Notes (2)".to_string()), "{names:?}");
    // 和云端那个分开: off, then up again as a new one; the cloud's stays
    turn_off(&b.home, "k").unwrap();
    let apart = b.on(Some(""));
    assert!(apart.library != lib && apart.library != dl && !apart.merge);
    assert!(a.api().libraries().unwrap().iter().any(|l| l.name == "Notes (3)"));
}

#[test]
fn folders_alike_by_most_of_their_files() {
    let t = temp("alike");
    let f = Dir(t.to_path_buf());
    for i in 0..10 { f.write(&format!("{i}.md"), format!("n{i}").as_bytes()).unwrap() }
    let own = f.list().unwrap();
    let own: Vec<&Local> = own.iter().collect();
    let entry = |i: usize, s: &str| Entry { path: format!("{i}.md"), sha: crate::sync_base::blob_sha(s.as_bytes()), size: s.len() as u64 };
    let tree = |same: usize, extra: usize| (0..same).map(|i| entry(i, &format!("n{i}"))).chain((same..10).map(|i| entry(i, "zz"))).chain((10..10 + extra).map(|i| entry(i, "e"))).collect::<Vec<_>>();
    assert!(alike(&t, &own, &tree(6, 0)));
    assert!(!alike(&t, &own, &tree(5, 0)));
    // the larger side counts: 6 of 10 here, but the cloud's has 15
    assert!(!alike(&t, &own, &tree(6, 5)));
    assert!(alike(&t, &own, &tree(10, 6)));
}

/// 设置 › 同步 lists a folder here and the cloud's copy of it once (local::pair): the same marker → paired; no
/// marker but mostly the same files → paired; another folder of the same name → not (shown in both places);
/// each cloud folder to one folder here at most.
#[test]
fn folders_here_pair_with_the_clouds_copies() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write(".quiet/format.json", r#"{"format":6,"id":"f-1"}"#);
    for i in 0..5 { a.write(&format!("n{i}.md"), &format!("note {i}")) }
    let lib = a.on(None).library;
    a.sync().unwrap();
    let free = a.api().libraries().unwrap();
    let free: Vec<&Library> = free.iter().collect();
    let ask = |pc: &Pc| pair(&pc.api(), &[("k".into(), pc.root.to_path_buf(), "Notes".into())], &free).remove("k");
    let same = Pc::new(&cloud, "Preview");
    same.write(".quiet/format.json", r#"{"format":6,"id":"f-1"}"#);
    same.write("only-here.md", "x");
    assert_eq!(ask(&same), Some(lib.clone()));
    let copy = Pc::new(&cloud, "Air");
    for i in 0..5 { copy.write(&format!("n{i}.md"), &format!("note {i}")) }
    assert_eq!(ask(&copy), Some(lib.clone()));
    let other = Pc::new(&cloud, "PC");
    for i in 0..5 { other.write(&format!("o{i}.md"), "x") }
    assert_eq!(ask(&other), None);
    // two folders here that both look like it: the one with its marker gets it, the other none
    let two = pair(&a.api(), &[("copy".into(), copy.root.to_path_buf(), "Notes".into()), ("same".into(), same.root.to_path_buf(), "Notes".into())], &free);
    assert_eq!((two.get("same"), two.get("copy")), (Some(&lib), None));
}

/// End-to-end encryption through the app's own path (cloud-e2ee.md): a folder synced into an
/// encrypted library, a second computer locked out until it has the keys (the recovery key here),
/// then both editing; the keys come back after a restart from what the device keeps; the service
/// holds no names or contents.
#[test]
fn an_encrypted_folder_syncs_between_two_computers() {
    use crate::remote::cloud::e2ee::account::{DeviceKeys, recover, setup};
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    assert!(a.home.unlocked(&a.api()).unwrap().is_none(), "no keys before they are set up");
    let (u, rk) = setup(&a.api(), DeviceKeys::generate(&a.id), "Mac").unwrap();
    let u = a.home.keep_unlocked(u);
    let (lib, _) = a.api().create_encrypted(&u.lock().unwrap(), "机密笔记").unwrap();
    a.home.update(|c| c.encrypted.insert(lib.id.clone())).unwrap();
    a.write("计划X/秘密文件.md", "绝密内容-alpha-7c1f");
    a.write("b.md", "second");
    a.on(Some(&lib.id));
    assert!(synced(&a.state()), "{:?}", a.state());
    assert!(a.home.floor(&lib.id).is_some(), "the highest commit seen is kept");

    // The other computer joins the library; without the keys it can't read it.
    b.on(Some(&format!("+{}", lib.id)));
    assert!(b.home.is_encrypted(&lib.id), "joining an encrypted library marks it");
    assert!(matches!(b.sync(), Err(Error::Locked(m)) if m == LOCKED));
    let ub = recover(&b.api(), &rk, DeviceKeys::generate(&b.id), "PC").unwrap();
    b.home.keep_unlocked(ub);
    assert!(synced(&b.state()), "{:?}", b.state());
    assert_eq!(a.files(), b.files());
    b.write("b.md", "edited on PC");
    assert!(synced(&b.state()));
    let r = a.sync();
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(a.files()["b.md"], "edited on PC");

    // After a restart: the keys from what the device kept, the log checked against the entry it saw last.
    let again = Home::at(&a.home.data, BASE);
    assert!(again.unlocked(&a.api()).unwrap().is_some());
    let stored = cloud.stored();
    for s in ["绝密内容-alpha-7c1f", "秘密文件", "计划X", "机密笔记", "edited on PC"] {
        assert!(!stored.windows(s.len()).any(|w| w == s.as_bytes()), "{s} is on the service");
    }
}

/// A plaintext library encrypted from one computer (cloud-e2ee.md §8): its history copied, the
/// head swapped; the other computer, synced before, finds out on its next sync and goes on from the
/// copy of where it was, with no download and nothing lost on either side.
#[test]
fn a_plaintext_folder_is_encrypted_and_the_other_computer_goes_on() {
    use crate::remote::cloud::e2ee::account::{DeviceKeys, recover, setup};
    let cloud = Arc::new(FakeCloud::new());
    let (a, b) = (Pc::new(&cloud, "Mac"), Pc::new(&cloud, "PC"));
    a.write("a.md", "one");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    a.write("a.md", "two");
    a.write("计划/b.md", "b");
    assert!(synced(&a.state()));
    b.write(".quiet/format.json", "{}");
    b.on(Some(&format!("+{lib}")));
    assert!(synced(&b.state()));
    let (u, rk) = setup(&a.api(), DeviceKeys::generate(&a.id), "Mac").unwrap();
    a.home.keep_unlocked(u);
    let ub = recover(&b.api(), &rk, DeviceKeys::generate(&b.id), "PC").unwrap();
    b.home.keep_unlocked(ub);

    let before = a.api().log(&lib, 100).unwrap().commits.len();
    let steps = std::cell::Cell::new((0, 0));
    encrypt_folder(&a.run(), &a.link(), "Notes", &|d, t| steps.set((d, t))).unwrap();
    assert!(a.home.is_encrypted(&lib));
    assert_eq!(steps.get(), (before as u64, before as u64), "every commit copied");
    let l = a.api().libraries().unwrap().into_iter().find(|l| l.id == lib).unwrap();
    assert!(l.encrypted() && l.name.is_empty());
    assert_eq!(a.api().log(&lib, 100).unwrap().commits.len(), before, "the history came along");
    // Both carry on: A from its own swap, B from the copy of where it was.
    a.write("a.md", "three");
    let r = a.sync();
    assert!(r.is_ok(), "{r:?}");
    let r = b.sync();
    assert!(r.is_ok(), "{r:?}");
    assert!(b.home.is_encrypted(&lib), "the other computer finds out");
    assert_eq!(a.files(), b.files());
    assert_eq!(b.files()["a.md"], "three");
    b.write("计划/b.md", "from PC");
    assert!(b.sync().is_ok());
    assert!(a.sync().is_ok());
    assert_eq!(a.files()["计划/b.md"], "from PC");
}

/// iCloud Keychain / Block Store as the tests see them: one copy per service address and account.
struct MapEscrow(std::sync::Mutex<BTreeMap<String, String>>);
impl Escrow for MapEscrow {
    fn get(&self, service: &str, account: &str) -> Option<String> { self.0.lock().unwrap().get(&format!("{service} {account}")).cloned() }
    fn put(&self, service: &str, account: &str, text: &str) -> bool { self.0.lock().unwrap().insert(format!("{service} {account}"), text.into()); true }
}

/// Nothing asked of the person (cloud-e2ee.md §6.1–6.3, user 2026-12-10): with the service at
/// `default`, the first computer sets the keys up by itself and its new folder is encrypted; a
/// second device on the same Apple ID gets them from the system's sync (through the escrow key,
/// which the others then see it came by); a third without it asks, and a tap of 允许 (with the four
/// digits) on the first lets it in. No device keeps a recovery key; 导出恢复码 makes a new one,
/// and the one before stops working.
#[test]
fn keys_come_with_nothing_asked() {
    use crate::remote::cloud::e2ee::account::{self as acc, PairUi};
    set_escrow(Box::new(MapEscrow(Default::default())));
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    let at = |name: &str, base: &str| {
        let hd = temp(&format!("{name}-home"));
        let pc = Pc { home: Home::at(&hd, base), _home: hd, cloud: cloud.clone(), root: temp(name), name: name.into(), id: format!("id-{name}") };
        sign_in(&pc.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
        pc
    };
    // One service address shared by A and B (the same Apple ID's keychain); C's has no copy.
    let (a, b, c) = (at("Mac", "https://escrow-a.fake.test"), at("iPhone", "https://escrow-a.fake.test"), at("PC", "https://escrow-c.fake.test"));
    let dev = |p: &Pc| Device { id: p.id.clone(), name: p.name.clone() };
    assert_eq!(a.home.ensure_keys(&a.api(), &dev(&a)).unwrap(), Keys::Ready, "set up with nothing asked");
    a.write("计划.md", "只给自己看-91ac");
    let lib = a.on(None).library;
    assert!(a.home.is_encrypted(&lib), "a new folder is encrypted under default");
    assert!(synced(&a.state()), "{:?}", a.state());
    assert!(a.home.escrowed());

    assert_eq!(b.home.ensure_keys(&b.api(), &dev(&b)).unwrap(), Keys::Ready, "the system's sync brought the escrow key");
    a.home.refresh_keys(&a.api()).unwrap();
    assert_eq!(a.home.unlocked(&a.api()).unwrap().unwrap().lock().unwrap().members.devices[&b.id].via, "escrow", "the others see how it came in");
    b.on(Some(&format!("+{lib}")));
    assert!(synced(&b.state()), "{:?}", b.state());
    assert_eq!(b.files()["计划.md"], "只给自己看-91ac");

    assert_eq!(c.home.ensure_keys(&c.api(), &dev(&c)).unwrap(), Keys::NeedsDevice);
    struct Yes(std::sync::Mutex<Option<String>>);
    impl PairUi for Yes {
        fn show(&self, _: &str) {}
        fn confirm(&self, digits: &str) -> bool { *self.0.lock().unwrap() = Some(digits.into()); true }
    }
    let (capi, cname, cid) = (c.api(), c.name.clone(), c.id.clone());
    let cui = Arc::new(Yes(Default::default()));
    let cui2 = cui.clone();
    let asking = std::thread::spawn(move || acc::request(&capi, acc::DeviceKeys::generate(&cid), &cname, &*cui2));
    let id = loop { if let Some(id) = a.home.join_requests(&a.api()).into_iter().next() { break id } std::thread::sleep(std::time::Duration::from_millis(20)) };
    let aui = Yes(Default::default());
    let u = a.home.unlocked(&a.api()).unwrap().unwrap();
    let added = acc::allow(&a.api(), &mut u.lock().unwrap(), &id, &aui).unwrap();
    a.home.note_trusted(&u.lock().unwrap());
    let uc = asking.join().unwrap().unwrap();
    assert_eq!(added, c.id);
    assert_eq!(*aui.0.lock().unwrap(), *cui.0.lock().unwrap(), "both screens showed the same digits");
    c.home.keep_unlocked(uc);
    // 导出恢复码: a new code each time, the one before refused.
    let first = a.home.new_recovery_code(&a.api()).unwrap();
    let second = c.home.new_recovery_code(&c.api()).unwrap();
    assert_ne!(first, second);
    let d = at("Spare", "https://escrow-d.fake.test");
    assert!(acc::recover(&d.api(), &crate::remote::cloud::e2ee::recovery::RecoveryKey::parse(&first).unwrap(), acc::DeviceKeys::generate("id-Spare"), "Spare").is_err(), "the code before stops working");
    assert!(acc::recover(&d.api(), &crate::remote::cloud::e2ee::recovery::RecoveryKey::parse(&second).unwrap(), acc::DeviceKeys::generate("id-Spare"), "Spare").is_ok());
    c.on(Some(&format!("+{lib}")));
    assert!(synced(&c.state()), "{:?}", c.state());
    assert_eq!(c.files()["计划.md"], "只给自己看-91ac");
}

/// The browser's 允许 (`Asking`): stepped, never blocking, the same messages and checks as
/// `request`. Allowed, both screens show the same digits and the keys open the folder; the other
/// device's `no:` ends it here; a reveal changed on the way doesn't match the commitment, and the
/// holder shares nothing.
#[test]
fn a_request_asked_step_by_step() {
    use crate::remote::cloud::e2ee::account::{self as acc, Asked, Asking, KeyService, PairUi};
    use crate::remote::cloud::api::{BoxAt, KeyBox, LibraryKey};
    use crate::remote::cloud::e2ee::Result as R;
    set_escrow(Box::new(MapEscrow(Default::default())));
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    let at = |name: &str| {
        let hd = temp(&format!("{name}-home"));
        let pc = Pc { home: Home::at(&hd, &format!("https://step-{name}.fake.test")), _home: hd, cloud: cloud.clone(), root: temp(name), name: name.into(), id: format!("id-{name}") };
        sign_in(&pc.home, cloud.clone(), "fake:s@example.com", "macos").unwrap();
        pc
    };
    let (a, w) = (at("StepMac"), at("StepWeb"));
    let dev = |p: &Pc| Device { id: p.id.clone(), name: p.name.clone() };
    assert_eq!(a.home.ensure_keys(&a.api(), &dev(&a)).unwrap(), Keys::Ready);
    assert_eq!(w.home.ensure_keys(&w.api(), &dev(&w)).unwrap(), Keys::NeedsDevice);
    a.write("计划.md", "网页也能看-3f2e");
    let lib = a.on(None).library;
    assert!(synced(&a.state()), "{:?}", a.state());
    struct Say(std::sync::Mutex<Option<String>>);
    impl PairUi for Say {
        fn show(&self, _: &str) {}
        fn confirm(&self, digits: &str) -> bool { *self.0.lock().unwrap() = Some(digits.into()); true }
    }
    let request = || loop { if let Some(id) = a.home.join_requests(&a.api()).into_iter().next() { break id } std::thread::sleep(std::time::Duration::from_millis(20)) };
    let holder = |id: String| {
        let (api, home) = (a.api(), Home::at(&a.home.data, &a.home.base));
        std::thread::spawn(move || {
            let ui = Say(Default::default());
            let u = home.unlocked(&api).unwrap().unwrap();
            let r = acc::allow(&api, &mut u.lock().unwrap(), &id, &ui);
            (r.map_err(|e| e.0), ui.0.lock().unwrap().clone())
        })
    };
    let run = |svc: &dyn KeyService, ask: &mut Asking| -> std::result::Result<(acc::Unlocked, String), String> {
        let mut shown = String::new();
        loop {
            match ask.step(svc).map_err(|e| e.0)? {
                Asked::Digits(d) => { shown = d; ask.confirm(svc, true).map_err(|e| e.0)? }
                Asked::Waiting => std::thread::sleep(std::time::Duration::from_millis(20)),
                Asked::Done(u) => return Ok((u, shown)),
            }
        }
    };

    // The other device says no: the next step ends it, and the keys stay where they were.
    let mut ask = Asking::start(&w.api(), acc::DeviceKeys::generate(&w.id), &w.name).unwrap();
    assert_eq!(request(), ask.id());
    a.api().pair_post(ask.id(), "h:no:").unwrap();
    let err = run(&w.api(), &mut ask).err().unwrap();
    assert!(err.contains("stopped"), "{err}");
    assert!(ask.step(&w.api()).is_err(), "over once refused");

    // A reveal changed on the way (the service in the middle): the holder sees it isn't the key
    // committed to and stops before any digits; this side's request ends too.
    /// The service in the middle: changes this side's reveal on the way out (`true`), or cuts the holder's key short on the way in.
    struct Tamper(Api, bool);
    impl KeyService for Tamper {
        fn key_log(&self, after: u64) -> R<Vec<(u64, String)>> { self.0.key_log(after) }
        fn append_key(&self, seq: u64, body: &str) -> R<()> { self.0.append_key(seq, body) }
        fn key_boxes(&self) -> R<Vec<KeyBox>> { self.0.key_boxes() }
        fn put_key_boxes(&self, put: &[KeyBox], remove: &[BoxAt]) -> R<()> { self.0.put_key_boxes(put, remove) }
        fn library_keys(&self, library: &str) -> R<Vec<LibraryKey>> { self.0.library_keys(library) }
        fn put_library_keys(&self, library: &str, keys: &[LibraryKey]) -> R<()> { self.0.put_library_keys(library, keys) }
        fn pair_open(&self) -> R<String> { self.0.pair_open() }
        fn pair_list(&self) -> R<Vec<String>> { self.0.pair_list() }
        fn pair_post(&self, id: &str, body: &str) -> R<()> {
            let Some(r) = body.strip_prefix("n:reveal:").filter(|_| self.1) else { return self.0.pair_post(id, body) };
            let mut n = crate::remote::cloud::e2ee::b64::dec(r).unwrap();
            n[0] ^= 1;
            self.0.pair_post(id, &format!("n:reveal:{}", crate::remote::cloud::e2ee::b64::enc(&n)))
        }
        fn pair_read(&self, id: &str, after: u64) -> R<Vec<(u64, String)>> {
            let b64 = crate::remote::cloud::e2ee::b64::enc;
            Ok(self.0.pair_read(id, after)?.into_iter().map(|(n, b)| match b.strip_prefix("h:key:").filter(|_| !self.1) {
                Some(k) => (n, format!("h:key:{}", b64(&crate::remote::cloud::e2ee::b64::dec(k).unwrap()[..16]))),
                None => (n, b),
            }).collect())
        }
        fn pair_close(&self, id: &str) -> R<()> { self.0.pair_close(id) }
        fn encrypted_libraries(&self) -> R<Vec<String>> { self.0.encrypted_libraries() }
    }
    let t = Tamper(w.api(), true);
    let mut ask = Asking::start(&t, acc::DeviceKeys::generate(&w.id), &w.name).unwrap();
    let h = holder(request());
    let err = run(&t, &mut ask).err().unwrap();
    let (held, digits) = h.join().unwrap();
    assert!(held.as_ref().is_err_and(|e| e.contains("committed to")), "{held:?}");
    assert_eq!(digits, None, "no digits shown on the holder");
    assert!(err.contains("no such pairing") || err.contains("stopped"), "{err}");
    assert!(!a.home.unlocked(&a.api()).unwrap().unwrap().lock().unwrap().members.devices.contains_key(&w.id), "not on the list");

    // The holder's key cut short on the way: the reveal fails here, and the holder hears it at once
    // (a no), not after the pairing's ten minutes.
    let t = Tamper(w.api(), false);
    let mut ask = Asking::start(&t, acc::DeviceKeys::generate(&w.id), &w.name).unwrap();
    let h = holder(request());
    let begun = std::time::Instant::now();
    assert!(run(&t, &mut ask).is_err());
    let (held, digits) = h.join().unwrap();
    assert!(held.as_ref().is_err_and(|e| e.contains("stopped") || e.contains("no such pairing")), "{held:?}");
    assert!(begun.elapsed() < std::time::Duration::from_secs(30), "the holder heard at once");
    assert_eq!(digits, None);

    // Allowed: the same digits on both, and the keys open the folder.
    let mut ask = Asking::start(&w.api(), acc::DeviceKeys::generate(&w.id), &w.name).unwrap();
    let h = holder(request());
    let (u, shown) = run(&w.api(), &mut ask).unwrap();
    let (added, theirs) = h.join().unwrap();
    assert_eq!(added.unwrap(), w.id);
    assert_eq!(Some(shown), theirs, "both screens showed the same digits");
    w.home.keep_unlocked(u);
    w.on(Some(&format!("+{lib}")));
    assert!(synced(&w.state()), "{:?}", w.state());
    assert_eq!(w.files()["计划.md"], "网页也能看-3f2e");
}

/// Under `default`, a plaintext folder is due to be encrypted once this device has the keys; not before, and not after.
#[test]
fn a_plaintext_folder_is_due_for_encryption_under_default() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "Mac");
    a.write("a.md", "x");
    a.on(None);
    assert!(synced(&a.state()));
    assert!(!migration_due(&a.home, &a.api(), &a.link()), "the service says nothing: off");
    cloud.set_e2ee("default");
    let a = Pc { home: Home::at(&a.home.data, BASE), ..a };
    assert!(!migration_due(&a.home, &a.api(), &a.link()), "no keys yet");
    a.home.ensure_keys(&a.api(), &Device { id: a.id.clone(), name: a.name.clone() }).unwrap();
    assert!(migration_due(&a.home, &a.api(), &a.link()));
    encrypt_folder(&a.run(), &a.link(), "Notes", &|_, _| {}).unwrap();
    assert!(!migration_due(&a.home, &a.api(), &a.link()));
    assert!(synced(&a.state()));
}

/// A migration cut short just before the swap (the connection gone) goes on from what it copied:
/// the second try uploads nothing again and reads no plaintext commit it copied already.
#[test]
fn a_migration_cut_short_goes_on_from_its_copies() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "ResumeMac");
    a.write("a.md", "one");
    let lib = a.on(None).library;
    for i in 0..12 { a.write(&format!("n{}.md", i % 3), &format!("edit {i}")); assert!(synced(&a.state())) }
    cloud.set_e2ee("default");
    let a = Pc { home: Home::at(&a.home.data, BASE), ..a };
    assert_eq!(a.home.ensure_keys(&a.api(), &Device { id: a.id.clone(), name: a.name.clone() }).unwrap(), Keys::Ready);
    let total = a.api().log(&lib, 100).unwrap().commits.len() as u64;
    // Every copy up, then the network goes: the swap fails (and so do its tries again).
    let r = encrypt_folder(&a.run(), &a.link(), "Notes", &|d, t| if d == t && d > 0 { cloud.set_offline(true) });
    assert!(matches!(r, Err(Error::Offline(_))), "{r:?}");
    assert!(!a.home.is_encrypted(&lib));
    assert!(a.home.state_dir(&a.link().key).join("encrypting.json").fs_is_file(), "where it got to is kept");
    cloud.set_offline(false);
    let n = cloud.requests().len();
    let seen = std::cell::Cell::new(0);
    encrypt_folder(&a.run(), &a.link(), "Notes", &|d, _| seen.set(d)).unwrap();
    assert_eq!(seen.get(), total);
    let again: Vec<_> = cloud.requests()[n..].to_vec();
    assert!(!again.iter().any(|(m, p)| m == "POST" && p == "/v1/objects/upload"), "nothing uploaded again: {again:?}");
    assert!(again.len() < 12, "a few requests, not the history again: {again:?}");
    assert!(a.home.is_encrypted(&lib) && !a.home.state_dir(&a.link().key).join("encrypting.json").fs_is_file());
    a.write("a.md", "after");
    assert!(synced(&a.state()));
    assert!(a.api().libraries().unwrap().iter().any(|l| l.id == lib && l.encrypted()));
}

/// Once this device has the account's keys, the service can't turn end-to-end encryption off
/// (cloud-sec-review 2026-12-10, finding 3): it says `off`, or nothing, and a folder joined to a
/// plaintext library (an empty one, here) is still encrypted before any of it goes up.
#[test]
fn a_device_with_keys_never_uploads_plaintext() {
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    let a = Pc::new(&cloud, "Mac");
    assert_eq!(a.home.ensure_keys(&a.api(), &Device { id: a.id.clone(), name: a.name.clone() }).unwrap(), Keys::Ready);
    cloud.set_e2ee("off");
    let a = Pc { home: Home::at(&a.home.data, BASE), ..a };
    assert_eq!(a.home.e2ee_mode(&a.api()), "default", "the keys keep it on");
    let lib = a.api().create("看起来是明文的空库").unwrap();
    a.write("秘密.md", "不该明文上传-5d2e");
    a.on(Some(&format!("+{}", lib.id)));
    assert!(synced(&a.state()), "{:?}", a.state());
    assert!(a.home.is_encrypted(&lib.id));
    assert!(a.api().libraries().unwrap().into_iter().find(|l| l.id == lib.id).unwrap().encrypted());
    let stored = cloud.stored();
    for s in ["不该明文上传-5d2e", "秘密"] { assert!(!stored.windows(s.len()).any(|w| w == s.as_bytes()), "{s} is on the service") }
}

/// A service passing an encrypted library off as plaintext to a device joining it: the library's
/// keys give it away, so the device syncs it encrypted and never starts encrypting it over again.
#[test]
fn an_encrypted_library_passed_off_as_plaintext_stays_encrypted() {
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    let a = Pc::new(&cloud, "Mac");
    assert_eq!(a.home.ensure_keys(&a.api(), &Device { id: a.id.clone(), name: a.name.clone() }).unwrap(), Keys::Ready);
    let lib = a.api().create("Notes").unwrap();
    a.write("a.md", "加密的-91c4");
    a.on(Some(&format!("+{}", lib.id)));
    assert!(synced(&a.state()) && a.home.is_encrypted(&lib.id));
    let commits = a.api().libraries().unwrap().into_iter().find(|l| l.id == lib.id).unwrap().head;
    // Another folder on this device joins it, the service now saying it is plaintext.
    a.home.update(|c| c.encrypted.remove(&lib.id)).unwrap();
    cloud.hide_enc(true);
    let root = temp("joined-lied-to");
    let link = turn_on(&a.home, &a.api(), "j", &root, "Notes", Some(&lib.id)).unwrap();
    let r = sync_folder(&a.run(), &link, &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(a.home.is_encrypted(&lib.id));
    assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), "加密的-91c4");
    assert_eq!(a.api().libraries().unwrap().into_iter().find(|l| l.id == lib.id).unwrap().head, commits, "not encrypted over again");
}

/// A migration cut short after it made the library's key (the app quit, the network gone): the
/// next sync finishes it, though the library has keys and the service still lists it plaintext —
/// its head is plaintext, so it isn't an encrypted library passed off as one (the 0.2.8 launch: a
/// Windows device stuck with its folder not syncing).
#[test]
fn a_migration_cut_short_is_finished_by_the_next_sync() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "CutMac");
    a.write("a.md", "迁移前-3c1d");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    cloud.set_e2ee("default");
    let a = Pc { home: Home::at(&a.home.data, BASE), ..a };
    a.home.ensure_keys(&a.api(), &Device { id: a.id.clone(), name: a.name.clone() }).unwrap();
    // Cut short: the key made, nothing copied, the service's list still plaintext.
    { let u = a.home.unlocked(&a.api()).unwrap().unwrap(); u.lock().unwrap().new_library(&a.api(), &lib).unwrap(); }
    a.write("a.md", "迁移后-8e2f");
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(a.api().libraries().unwrap().into_iter().find(|l| l.id == lib).unwrap().encrypted(), "finished");
    assert!(a.home.is_encrypted(&lib));
    let stored = cloud.stored();
    assert!(!stored.windows("迁移后-8e2f".len()).any(|w| w == "迁移后-8e2f".as_bytes()), "the edit went up encrypted");
}

/// A device stuck before the fix (it took a cut-short migration's key for an encrypted library and
/// marked it so): its next sync finds the head plaintext, finishes the migration, and syncs.
#[test]
fn a_device_stuck_on_a_cut_short_migration_is_put_right() {
    let cloud = Arc::new(FakeCloud::new());
    let a = Pc::new(&cloud, "StuckMac");
    a.write("a.md", "迁移前-4b7a");
    let lib = a.on(None).library;
    assert!(synced(&a.state()));
    cloud.set_e2ee("default");
    let a = Pc { home: Home::at(&a.home.data, BASE), ..a };
    a.home.ensure_keys(&a.api(), &Device { id: a.id.clone(), name: a.name.clone() }).unwrap();
    { let u = a.home.unlocked(&a.api()).unwrap().unwrap(); u.lock().unwrap().new_library(&a.api(), &lib).unwrap(); }
    a.home.update(|c| c.encrypted.insert(lib.clone())).unwrap();
    a.write("a.md", "迁移后-6d0e");
    let r = sync_folder(&a.run(), &a.link(), &|| false, &|_, _, _, _| {});
    assert!(synced(&folder_state(&SyncState::Off, &r)), "{r:?}");
    assert!(a.api().libraries().unwrap().into_iter().find(|l| l.id == lib).unwrap().encrypted());
    let stored = cloud.stored();
    assert!(!stored.windows("迁移后-6d0e".len()).any(|w| w == "迁移后-6d0e".as_bytes()), "the edit went up encrypted");
}

/// Keys kept without the log entry they were checked against (a reinstall that kept the Keychain):
/// not trusted to unlock (finding 4); the device is let in again like a new one.
#[test]
fn keys_without_their_anchor_dont_unlock() {
    let cloud = Arc::new(FakeCloud::new());
    cloud.set_e2ee("default");
    // A service address of its own: the escrow (one for every test, once one sets it) holds no copy from another test's account.
    const AT: &str = "https://anchor.fake.test";
    let hd = temp("Anchor-home");
    let a = Pc { home: Home::at(&hd, AT), _home: hd, cloud: cloud.clone(), root: temp("Anchor"), name: "Mac".into(), id: "id-Anchor".into() };
    sign_in(&a.home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let dev = Device { id: a.id.clone(), name: a.name.clone() };
    assert_eq!(a.home.ensure_keys(&a.api(), &dev).unwrap(), Keys::Ready);
    let dk = a.home.device_keys().unwrap();
    // The anchor gone, the keys still there.
    a.home.keep(&KeptKeys { device: dk.encode().to_string(), trusted: None }).unwrap();
    let a = Pc { home: Home::at(&a.home.data, AT), ..a };
    assert!(matches!(a.home.unlocked(&a.api()), Err(Error::Locked(m)) if m == LOST));
    // Let in again (restored from the escrow, where a test before put one, or waiting for 允许), never set up anew or unlocked with the old keys.
    let k = a.home.ensure_keys(&a.api(), &dev).unwrap();
    assert!(k == Keys::NeedsDevice || k == Keys::Ready, "{k:?}");
    assert!(a.home.device_keys().is_none_or(|n| n.sign_hex() != dk.sign_hex()), "the old keys aren't used");
    assert_eq!(cloud_log_genesis_count(&a), 1, "not set up a second time");
}

fn cloud_log_genesis_count(pc: &Pc) -> usize {
    crate::remote::cloud::e2ee::account::KeyService::key_log(&pc.api(), 0).unwrap().iter().filter(|(_, b)| b.contains("genesis")).count()
}
