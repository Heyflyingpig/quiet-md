//! A folder's threads against [`FakeCloud`]: the watcher, the settling, pulls, offline and back.

use super::*;
use fdl_core::remote::cloud::FakeCloud;

/// Removed when it drops: bind it (`&temp(..)` in a call would go at the end of that statement).
fn temp(what: &str) -> fdl_core::vfs::TestDir { fdl_core::vfs::TestDir::new(&format!("quiet-cloud-rt-{what}")).canonical() }

/// After the folder's threads were told to stop: waits (answering flushes) until they're gone, at most
/// ten seconds, so none writes into a test folder that is being removed.
fn wind_down(rx: Receiver<Event>) {
    let end = Instant::now() + Duration::from_secs(10);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) { if let Event::Flush(ack) = e { let _ = ack.send(()); } }
}

/// Events until `want` says yes (Flush answered on the way), at most `secs`.
fn until(rx: &Receiver<Event>, secs: u64, want: impl Fn(&str, &SyncState) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        match e {
            Event::Flush(ack) => { let _ = ack.send(()); }
            Event::Folder(k, s) if want(&k, &s) => return true,
            _ => {}
        }
    }
    false
}

fn synced(k: &str, s: &SyncState) -> bool { k == "k" && matches!(s, SyncState::Synced { .. }) }

#[test]
fn a_folder_syncs_at_start_after_edits_and_when_asked() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("home");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let root = temp("folder");
    std::fs::write(root.join("a.md"), "one").unwrap();
    let api = home.api(cloud.clone(), "macos");
    let link = local::turn_on(&home, &api, "k", &root, "Notes", None).unwrap();
    let (tx, rx) = channel();
    let ctx = Ctx { home: home.clone(), http: cloud.clone(), token: home.token().unwrap(), user: home.load().user.unwrap().id, device: Device { id: "d".into(), name: "Mac".into() }, events: tx };
    let w = Worker::start(ctx, link.clone());
    assert!(until(&rx, 20, synced), "synced at start");
    // Another computer on the same account.
    let other_dir = temp("other");
    let other = Home::at(&other_dir, "https://api.fake.test");
    local::sign_in(&other, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let elsewhere = temp("elsewhere");
    let run = Run { home: &other, http: cloud.clone(), token: other.token().unwrap(), user: other.load().user.unwrap().id, device: Device { id: "e".into(), name: "PC".into() }, stop: None, app: "t".into() };
    let theirs = Link { path: elsewhere.to_path_buf(), ..link.clone() };
    local::sync_folder(&run, &theirs, &|| false, &|_, _, _, _| {}).unwrap();
    assert_eq!(std::fs::read_to_string(elsewhere.join("a.md")).unwrap(), "one");
    // An edit here: the watcher wakes the thread, which waits for the files to settle.
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(root.join("b.md"), "two").unwrap();
    assert!(until(&rx, 30, synced), "synced after the edit");
    local::sync_folder(&run, &theirs, &|| false, &|_, _, _, _| {}).unwrap();
    assert_eq!(std::fs::read_to_string(elsewhere.join("b.md")).unwrap(), "two");
    // An edit elsewhere comes down when asked (the live feed, a window coming forward).
    std::fs::write(elsewhere.join("c.md"), "three").unwrap();
    local::sync_folder(&run, &theirs, &|| false, &|_, _, _, _| {}).unwrap();
    let _ = w.tx.send(Cmd::Pull);
    assert!(until(&rx, 20, synced));
    assert_eq!(std::fs::read_to_string(root.join("c.md")).unwrap(), "three");
    // Offline: says so, and catches up when back.
    cloud.set_offline(true);
    let _ = w.tx.send(Cmd::Now);
    assert!(until(&rx, 20, |_, s| *s == SyncState::Offline));
    cloud.set_offline(false);
    assert!(until(&rx, 30, synced), "back after the retry");
    // A lapsed sign-in stops the folder until the person signs in.
    cloud.fail_next("unauthorized");
    let _ = w.tx.send(Cmd::Now);
    assert!(until(&rx, 20, |_, s| *s == SyncState::Attention(fdl_core::remote::cloud::status::Reason::SignIn)));
    drop(w);
    wind_down(rx);
}

/// The service, with the account's folders failing the first `fail` times they are asked for.
struct NoFolders { cloud: Arc<FakeCloud>, fail: std::sync::Mutex<u32> }

impl Http for NoFolders {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        if req.method == "GET" && req.url.ends_with("/v1/libraries") {
            let mut n = self.fail.lock().unwrap();
            if *n > 0 { *n -= 1; return Err(Error::Offline("dropped".into())) }
        }
        self.cloud.send(req)
    }
}

/// Just signed in on a second computer: the account's other folders show even when the first look
/// at the account doesn't bring them (asked again within seconds, not at the next look ten
/// minutes on); and a look asked with an earlier session never shows its folders.
#[test]
fn the_accounts_folders_show_after_signing_in_even_when_the_first_look_misses_them() {
    let cloud = Arc::new(FakeCloud::new());
    // A folder of the account's, from the first computer.
    let first_dir = temp("first");
    let first = Home::at(&first_dir, "https://api.fake.test");
    local::sign_in(&first, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let root = temp("notes");
    std::fs::write(root.join("a.md"), "one").unwrap();
    let lib = local::turn_on(&first, &first.api(cloud.clone(), "macos"), "k", &root, "Notes", None).unwrap().library;
    // The second signs in; its first look at the account loses the folders on the way.
    let home_dir = temp("second");
    let home = Home::at(&home_dir, "https://api.fake.test");
    let http = Arc::new(NoFolders { cloud: cloud.clone(), fail: std::sync::Mutex::new(2) });
    local::sign_in(&home, http.clone(), "fake:a@example.com", "macos").unwrap();
    let (mut rt, rx) = Runtime::with(home.clone(), http);
    rt.token = home.token();
    let take = |rt: &mut Runtime| loop {
        if let Event::Account { token, usage, sign_ins, libraries, sessions, deleted, export } = rx.recv_timeout(Duration::from_secs(10)).expect("an answer") {
            rt.took_account(token.as_deref(), usage, sign_ins, libraries, sessions, deleted, export);
            return
        }
    };
    rt.refresh_account(true);
    take(&mut rt);
    assert!(rt.libraries.is_empty());
    // Asked again by itself, sooner each time than the ten minutes before.
    let start = Instant::now();
    while rt.libraries.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "the folders never came");
        std::thread::sleep(Duration::from_millis(200));
        if rt.account_retry.is_some_and(|(at, _)| Instant::now() >= at) { rt.retry_account(); take(&mut rt) }
    }
    assert_eq!(rt.libraries.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), [lib.as_str()]);
    assert!(rt.account_retry.is_none());
    // An answer asked with a session that is no longer this one's (signed out and in as someone else) is dropped.
    rt.token = Some("qs_someoneelse".into());
    rt.took_account(home.token().as_deref(), None, None, Some(vec![]), None, None, None);
    assert_eq!(rt.libraries.len(), 1);
}

/// The service, each request a little late: a run is still going when the folder's threads stop.
struct Slow(Arc<FakeCloud>);

impl Http for Slow {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        std::thread::sleep(Duration::from_millis(150));
        self.0.send(req)
    }
}

/// A folder's threads stopped in the middle of a run (the folder renamed or merged, the app
/// quitting) leave it on: only the person pauses a folder. It was left paused for good.
#[test]
fn a_folder_stopped_in_the_middle_of_a_run_is_not_paused() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("home");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    // The account's folder, from another computer; it comes down here, slowly.
    let first_dir = temp("first");
    let first = Home::at(&first_dir, "https://api.fake.test");
    local::sign_in(&first, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let theirs = temp("theirs");
    for i in 0..400 { std::fs::write(theirs.join(format!("{i}.md")), format!("page {i}")).unwrap(); }
    let lib = local::turn_on(&first, &first.api(cloud.clone(), "macos"), "f", &theirs, "Notes", None).unwrap();
    let run = Run { home: &first, http: cloud.clone(), token: first.token().unwrap(), user: first.load().user.unwrap().id, device: Device { id: "e".into(), name: "PC".into() }, stop: None, app: "t".into() };
    local::sync_folder(&run, &lib, &|| false, &|_, _, _, _| {}).unwrap();
    let root = temp("folder");
    let link = local::turn_on(&home, &home.api(cloud.clone(), "macos"), "k", &root, "Notes", Some(&lib.library)).unwrap();
    let (tx, rx) = channel();
    let http: Arc<dyn Http + Send + Sync> = Arc::new(Slow(cloud.clone()));
    let ctx = Ctx { home: home.clone(), http, token: home.token().unwrap(), user: home.load().user.unwrap().id, device: Device { id: "d".into(), name: "Mac".into() }, events: tx };
    let w = Worker::start(ctx, link);
    let start = Instant::now();
    while !w.busy.load(Ordering::SeqCst) { assert!(start.elapsed() < Duration::from_secs(10), "never started"); std::thread::sleep(Duration::from_millis(20)) }
    std::thread::sleep(Duration::from_millis(400));
    drop(w);
    // The run gives up at its next request.
    std::thread::sleep(Duration::from_secs(2));
    wind_down(rx);
    assert!(!home.load().link("k").unwrap().paused);
}

/// Quiet's own save goes up at once, not after the watcher's quiet spell, and the watcher's
/// report of that same write doesn't sync it again; `watched` says when another device is there.
#[test]
fn a_save_in_quiet_is_pushed_at_once() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("home");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let root = temp("folder");
    std::fs::write(root.join("a.md"), "one").unwrap();
    let api = home.api(cloud.clone(), "macos");
    local::turn_on(&home, &api, "k", &root, "Notes", None).unwrap();
    let (rt, rx) = Runtime::with(home.clone(), cloud.clone());
    let mut rt = rt;
    rt.token = home.token();
    rt.device = Some(Device { id: "d".into(), name: "Mac".into() });
    rt.reconcile();
    assert!(until(&rx, 20, synced), "synced at start");
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}
    let file = root.join("b.md");
    std::fs::write(&file, "two").unwrap();
    let t = Instant::now();
    rt.saved(&file);
    assert!(until(&rx, 5, synced));
    assert!(t.elapsed() < QUIET, "pushed in {:?}", t.elapsed());
    assert!(cloud.requests().iter().any(|(_, p)| p.ends_with("/commit")));
    // The watcher's report of it comes and goes: nothing more is synced.
    let n = cloud.requests().len();
    std::thread::sleep(QUIET + Duration::from_millis(1000));
    assert_eq!(cloud.requests().len(), n, "{:?}", &cloud.requests()[n..]);
    // Sooner saves only while another device is there, and only for what is synced.
    assert!(!rt.watched(&file));
    rt.workers["k"].others.store(true, Ordering::SeqCst);
    assert!(rt.watched(&file) && !rt.watched(&root.join(".quiet/x.json")) && !rt.watched(&temp("elsewhere").join("c.md")));
    rt.stop_all();
    drop(rt);
    wind_down(rx);
}
