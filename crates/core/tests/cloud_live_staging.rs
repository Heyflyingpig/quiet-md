//! The live feed and the shared runtime support against staging. Ignored by default; run with
//!
//! ```sh
//! QUIET_CLOUD_API=https://staging.api.quiet.md \
//! QUIET_CLOUD_TEST_SECRET="$(cat ~/.config/quiet/staging-test-secret)" \
//!   cargo test -p fdl_core --test cloud_live_staging -- --ignored
//! ```

use fdl_core::remote::cloud::api::Live;
use fdl_core::remote::cloud::live;
use fdl_core::remote::cloud::local::{self, Home, Run};
use std::time::{Duration, Instant};

fn temp(what: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("quiet-live-e2e-{what}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
#[ignore]
fn another_device_moving_the_head_is_pushed_live() {
    let base = local::api_base();
    assert!(base.contains("staging"), "set QUIET_CLOUD_API to staging");
    let secret = std::env::var("QUIET_CLOUD_TEST_SECRET").expect("QUIET_CLOUD_TEST_SECRET");
    let email = format!("live-{}@test.quiet.md", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let token = format!("test:{secret}:{email}");
    let (a, b) = (Home::at(&temp("a"), &base), Home::at(&temp("b"), &base));
    let http = local::http_for(&base, None);
    let ua = local::sign_in(&a, http.clone(), &token, "cli").unwrap();
    local::sign_in(&b, http.clone(), &token, "cli").unwrap();
    let root = temp("folder");
    std::fs::write(root.join("x.md"), "1").unwrap();
    let link = local::turn_on(&a, &a.api(http.clone(), "cli"), "k", &root, "Live", None).unwrap();
    let mut feed = live::connect(&base, &b.token().unwrap(), "0.0.0/e2e", &link.library).unwrap();
    // The head as it is, on connecting.
    let first = Instant::now();
    loop {
        if let Some(Live::Head { .. }) = feed.read().unwrap() { break }
        assert!(first.elapsed() < Duration::from_secs(15), "no head on connect");
    }
    let run = Run { home: &a, http: http.clone(), token: a.token().unwrap(), user: ua.id, device: a.device().unwrap(), stop: None, app: "0.0.0/e2e".into() };
    let (_, out) = local::sync_folder(&run, &link, &|| false, &|_, _, _, _| {}).unwrap();
    let pushed = out.commit.unwrap();
    let t = Instant::now();
    loop {
        match feed.read().unwrap() {
            Some(Live::Head { commit, .. }) if commit.as_deref() == Some(pushed.as_str()) => break,
            _ => {}
        }
        assert!(t.elapsed() < Duration::from_secs(15), "the move wasn't pushed");
        feed.ping().unwrap();
    }
    eprintln!("pushed in {} ms", t.elapsed().as_millis());
    local::sign_out(&a, http.clone(), "cli").unwrap();
    local::sign_out(&b, http, "cli").unwrap();
    assert!(a.token().is_none());
}

/// How long an edit takes to reach another device once both are warm (the
/// app keeps its connection between syncs): A's sync, the push, B's sync.
#[test]
#[ignore]
fn latency_of_an_edit_reaching_another_device() {
    let base = local::api_base();
    assert!(base.contains("staging"), "set QUIET_CLOUD_API to staging");
    let secret = std::env::var("QUIET_CLOUD_TEST_SECRET").expect("QUIET_CLOUD_TEST_SECRET");
    let email = format!("lat-{}@test.quiet.md", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let token = format!("test:{secret}:{email}");
    let (a, b) = (Home::at(&temp("a"), &base), Home::at(&temp("b"), &base));
    let http = local::http_for(&base, None);
    let ua = local::sign_in(&a, http.clone(), &token, "cli").unwrap();
    let ub = local::sign_in(&b, http.clone(), &token, "cli").unwrap();
    let (ra, rb) = (temp("fa"), temp("fb"));
    for i in 0..30 { std::fs::write(ra.join(format!("n{i}.md")), format!("# {i}\n\nv0\n")).unwrap(); }
    let la = local::turn_on(&a, &a.api(http.clone(), "cli"), "k", &ra, "Lat", None).unwrap();
    let run_a = Run { home: &a, http: http.clone(), token: a.token().unwrap(), user: ua.id, device: a.device().unwrap(), stop: None, app: "0.0.0/e2e".into() };
    local::sync_folder(&run_a, &la, &|| false, &|_, _, _, _| {}).unwrap();
    let lb = local::turn_on(&b, &b.api(http.clone(), "cli"), "k", &rb, "Lat", Some(&la.library)).unwrap();
    let run_b = Run { home: &b, http: http.clone(), token: b.token().unwrap(), user: ub.id, device: b.device().unwrap(), stop: None, app: "0.0.0/e2e".into() };
    local::sync_folder(&run_b, &lb, &|| false, &|_, _, _, _| {}).unwrap();
    let mut feed = live::connect(&base, &b.token().unwrap(), "0.0.0/e2e", &lb.library).unwrap();
    let mut rows = vec![];
    for round in 1..=4 {
        std::fs::write(ra.join("n3.md"), format!("# 3\n\nv{round}\n")).unwrap();
        let t0 = Instant::now();
        // As the app syncs after an edit here (the head taken to be where it was).
        let (_, out) = local::sync_edit(&run_a, &la, &|| false, &|_, _, _, _| {}).unwrap();
        let pushed = out.commit.unwrap();
        let t1 = Instant::now();
        loop {
            if let Some(Live::Head { commit, .. }) = feed.read().unwrap() && commit.as_deref() == Some(pushed.as_str()) { break }
            assert!(t1.elapsed() < Duration::from_secs(15), "the move wasn't pushed");
        }
        let t2 = Instant::now();
        local::sync_folder(&run_b, &lb, &|| false, &|_, _, _, _| {}).unwrap();
        let t3 = Instant::now();
        assert_eq!(std::fs::read_to_string(rb.join("n3.md")).unwrap(), format!("# 3\n\nv{round}\n"));
        rows.push(((t1 - t0).as_millis(), (t2 - t1).as_millis(), (t3 - t2).as_millis(), (t3 - t0).as_millis()));
        std::thread::sleep(Duration::from_secs(2));
    }
    for (i, (s, p, l, all)) in rows.iter().enumerate() { eprintln!("round {}: A sync {s} ms, push {p} ms, B sync {l} ms, total {all} ms", i + 1) }
    local::sign_out(&a, http.clone(), "cli").unwrap();
    local::sign_out(&b, http, "cli").unwrap();
    for d in [&ra, &rb] { let _ = std::fs::remove_dir_all(d); }
}

/// What a commit costs the server in rows: `QUIET_ROWS_COMMITS` (default 60) one-file edits from
/// one device, a second apart, their start and end printed in UTC to read the staging namespaces'
/// and D1's `rowsWritten` for those minutes from Cloudflare's GraphQL analytics (history-and-sync.md §1.3).
#[test]
#[ignore]
fn rows_written_per_commit() {
    let base = local::api_base();
    assert!(base.contains("staging"), "set QUIET_CLOUD_API to staging");
    let secret = std::env::var("QUIET_CLOUD_TEST_SECRET").expect("QUIET_CLOUD_TEST_SECRET");
    let n: usize = std::env::var("QUIET_ROWS_COMMITS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let email = format!("rows-{}@test.quiet.md", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let a = Home::at(&temp("rows"), &base);
    let http = local::http_for(&base, None);
    let ua = local::sign_in(&a, http.clone(), &format!("test:{secret}:{email}"), "cli").unwrap();
    let ra = temp("frows");
    for i in 0..30 { std::fs::write(ra.join(format!("n{i}.md")), format!("# {i}\n\nv0\n")).unwrap(); }
    let la = local::turn_on(&a, &a.api(http.clone(), "cli"), "k", &ra, "Rows", None).unwrap();
    let run = Run { home: &a, http: http.clone(), token: a.token().unwrap(), user: ua.id, device: a.device().unwrap(), stop: None, app: "0.0.0/e2e".into() };
    local::sync_folder(&run, &la, &|| false, &|_, _, _, _| {}).unwrap();
    std::thread::sleep(Duration::from_secs(61 - (now_secs() % 60)));
    eprintln!("start {}", now_secs());
    for i in 1..=n {
        std::fs::write(ra.join("n3.md"), format!("# 3\n\nv{i}\n")).unwrap();
        let (_, out) = local::sync_edit(&run, &la, &|| false, &|_, _, _, _| {}).unwrap();
        assert!(out.commit.is_some());
        std::thread::sleep(Duration::from_millis(700));
    }
    eprintln!("end {} ({n} commits)", now_secs());
    std::thread::sleep(Duration::from_secs(61 - (now_secs() % 60)));
    local::sign_out(&a, http, "cli").unwrap();
    let _ = std::fs::remove_dir_all(&ra);
}

fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() }

/// Sign in with Apple against staging: the service takes the test token as an identity token,
/// with the raw nonce (and no authorization code), and the account it makes is then deleted.
/// Needs staging open to new accounts (`SIGNUP=open`): in a closed beta the service refuses it.
#[test]
#[ignore]
fn signing_in_with_apple_and_deleting_the_account() {
    let base = local::api_base();
    assert!(base.contains("staging"), "set QUIET_CLOUD_API to staging");
    let secret = std::env::var("QUIET_CLOUD_TEST_SECRET").expect("QUIET_CLOUD_TEST_SECRET");
    let email = format!("apple-{}@test.quiet.md", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let home = Home::at(&temp("apple"), &base);
    let http = local::http_for(&base, None);
    let (nonce, _) = fdl_core::remote::cloud::signin::apple_nonce();
    let a = local::Apple { identity_token: format!("test:{secret}:{email}"), authorization_code: String::new(), nonce, name: Some("Apple Test".into()) };
    let user = local::sign_in_apple(&home, http.clone(), &a, "ios").unwrap();
    assert_eq!(user.email, email);
    let api = home.api(http.clone(), "ios");
    assert_eq!(api.me().unwrap().user.email, email);
    api.delete_account(&email).unwrap();
    assert!(api.me().is_err(), "the account is gone");
}
