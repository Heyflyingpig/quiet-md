//! `quiet sync …`: Quiet's cloud sync from the command line (cloud-sync.md
//! §8). The CLI and the app on one computer are one device: the same session
//! in the keychain, the same links and sync state (`remote::cloud::local`),
//! and a lock per folder so they never sync it at the same time.

use std::path::Path;

use fdl_core::remote::Error;
use fdl_core::remote::cloud::api::{FileVersion, Library};
use fdl_core::remote::cloud::deploy::{self, Options, Step, Storage};
use fdl_core::remote::cloud::local::{self, Api, Connection, Home, Link, Run};
use fdl_core::remote::cloud::{api, signin};
use fdl_core::remote::cloud::status::{AccountState, CloudStatus, FolderSync, OwnServer, Phase, Reason, SyncState};
use fdl_core::top_folders::{TopFolderEntry, TopFolders};
use serde_json::{Value, json};

use crate::Args;
use crate::fail::{Fail, R, fail};

const PLATFORM: &str = "cli";

pub(crate) fn err(e: Error) -> Fail {
    match e {
        Error::Auth(m) if m == api::CLOSED_BETA => fail("closed_beta", m).hint("sign in with another Google account, or ask to join the beta"),
        Error::Auth(m) => fail("signed_out", format!("not signed in: {m}")).hint("`quiet sync login` signs in"),
        Error::Offline(m) => fail("offline", format!("can't connect: {m}")).hint("check the network; edits stay here and go up on the next sync"),
        Error::Quota(m) => fail("quota", format!("the cloud space is full: {m}")).hint("free some space at the account page (app.quiet.md/account)"),
        Error::Upgrade => fail("upgrade", "this version of Quiet is too old for the cloud").hint("update Quiet"),
        Error::NotFound(m) => fail("not_found", m),
        Error::RateLimited { .. } => fail("rate_limited", "too many requests just now").hint("try again in a minute"),
        e => fail("sync", e.to_string()),
    }
}

fn http_for(base: &str) -> std::sync::Arc<dyn fdl_core::remote::Http + Send + Sync> { local::http_for(base, None) }

/// A Cloudflare API token: piped in (`--token-stdin`), else `CLOUDFLARE_API_TOKEN`.
fn cf_token(a: &Args) -> R<String> {
    let t = if a.has("wrangler") { wrangler_token()? } else if a.has("token-stdin") { read_stdin("a Cloudflare API token")? } else { std::env::var("CLOUDFLARE_API_TOKEN").unwrap_or_default() };
    let t = t.trim().to_string();
    if t.is_empty() { return Err(fail("usage", "this needs a Cloudflare API token").hint(format!("make one at {} and pipe it in with --token-stdin, or set CLOUDFLARE_API_TOKEN", deploy::token_page()))) }
    Ok(t)
}

/// The token `wrangler login` keeps (`wrangler auth token --json`: `{"type":"oauth","token":…}`), so an
/// agent deploying for someone has them click Allow once instead of making a token; never printed.
fn wrangler_token() -> R<String> {
    let npx = if cfg!(windows) { "npx.cmd" } else { "npx" };
    let out = std::process::Command::new(npx).args(["-y", "wrangler@4", "auth", "token", "--json"]).stderr(std::process::Stdio::inherit()).output()
        .map_err(|e| fail("usage", format!("couldn't run wrangler: {e}")).hint("--wrangler needs Node.js (npx); or make a token and use --token-stdin"))?;
    let token = serde_json::from_slice::<serde_json::Value>(&out.stdout).ok().and_then(|v| v.get("token").and_then(|t| t.as_str()).map(str::to_string)).filter(|t| !t.is_empty());
    token.ok_or_else(|| fail("usage", "wrangler has no Cloudflare sign-in").hint("run `npx wrangler login` and choose Allow in the browser, then try again"))
}

fn read_stdin(what: &str) -> R<String> {
    use std::io::{IsTerminal, Read};
    if std::io::stdin().is_terminal() { eprintln!("Paste {what}, then press Return:"); let mut l = String::new(); std::io::stdin().read_line(&mut l)?; return Ok(l) }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    Ok(s)
}

/// This computer syncs with a server of the person's own, or "this is for those".
fn own(home: &Home) -> R<()> {
    if home.self_hosted() { Ok(()) } else { Err(fail("not_own_server", "this computer syncs with Quiet's service, not a server of your own").hint("`quiet sync deploy` sets one up; `quiet sync connect LINK` connects to one")) }
}

fn step_text(s: Step) -> &'static str {
    match s {
        Step::Account => "Checking the Cloudflare account…",
        Step::Database => "Making the database…",
        Step::Storage => "Setting up storage…",
        Step::Upload => "Uploading the server…",
        Step::Address => "Giving it an address…",
        Step::Waiting => "Waiting for it to come up…",
    }
}

fn deploy_err(e: Error) -> Fail {
    match e {
        Error::Auth(m) => fail("cloudflare_token", format!("Cloudflare refused the token: {m}")).hint(format!("make one with the permissions this needs at {}", deploy::token_page())),
        Error::Offline(m) => fail("offline", format!("can't reach Cloudflare: {m}")),
        e => fail("deploy", e.to_string()),
    }
}

fn http(home: &Home) -> std::sync::Arc<dyn fdl_core::remote::Http + Send + Sync> { local::http_for(&home.base, None) }

pub(crate) fn api(home: &Home) -> Api { home.api(http(home), PLATFORM) }

/// The session's run, or "sign in".
pub(crate) fn run(home: &Home) -> R<Run<'_>> {
    let c = home.load();
    let (Some(token), Some(user)) = (home.token(), c.user) else { return Err(fail("signed_out", "not signed in to Quiet's cloud").hint("`quiet sync login` signs in")) };
    if c.expired { return Err(fail("signed_out", format!("the sign-in of {} ran out", user.email)).hint("`quiet sync login` signs in again")) }
    Ok(Run { home, http: http(home), token, user: user.id, device: home.device().map_err(err)?, stop: None, app: local::app_header(PLATFORM) })
}

/// A failed call that says the session is gone marks it, as the app does.
fn noting(home: &Home, e: Error) -> Fail {
    if matches!(e, Error::Auth(_)) { let _ = home.update(|c| c.expired = true); }
    err(e)
}

pub(crate) fn name_of(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string()) }

/// The top-level folder `spec` names: its name, path or key.
fn top(spec: &str) -> R<TopFolderEntry> {
    let (entries, _) = TopFolders::entries();
    let path = std::path::absolute(spec).ok().filter(|p| p.exists()).map(|p| p.canonicalize().unwrap_or(p));
    let mut hits: Vec<&TopFolderEntry> = entries.iter().filter(|e| e.key == spec || path.as_ref().is_some_and(|p| e.path.canonicalize().is_ok_and(|q| q == *p))).collect();
    if hits.is_empty() { hits = entries.iter().filter(|e| name_of(&e.path).to_lowercase() == spec.trim_end_matches(['/', '\\']).to_lowercase()).collect(); }
    match hits.as_slice() {
        [e] => Ok((*e).clone()),
        [] => Err(fail("not_found", format!("no top-level folder {spec:?}")).hint("`quiet folders` lists them")),
        _ => Err(fail("ambiguous", format!("several folders are called {spec:?}")).hint("pass its path or key instead")),
    }
}

/// Opens `url` in the system browser; the address is printed too, for when that can't happen.
fn open_browser(url: &str) {
    eprintln!("Opening the browser to sign in. If it doesn't open, go to:\n{url}");
    #[cfg(target_os = "macos")]
    let c = std::process::Command::new("/usr/bin/open").arg(url).status();
    #[cfg(target_os = "windows")]
    let c = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let c = std::process::Command::new("xdg-open").arg(url).status();
    let _ = c;
}

fn state_line(s: &SyncState) -> String {
    match s {
        SyncState::Off => "off".into(),
        SyncState::Synced { at } => format!("synced {}", ago(*at)),
        SyncState::Syncing { phase, done, total, .. } => format!("{} {done}/{total}", match phase { Phase::Checking => "checking", Phase::Uploading | Phase::FirstUpload => "uploading", Phase::Encrypting => "encrypting", Phase::Downloading | Phase::FirstDownload => "downloading" }),
        SyncState::Offline => "offline (edits stay here)".into(),
        SyncState::Paused { done, total } => format!("paused at {done}/{total}"),
        SyncState::Attention(r) => format!("needs you: {}", reason(r)),
    }
}

fn reason(r: &Reason) -> String {
    match r {
        Reason::QuotaFull => "the cloud space is full; new edits stay on this computer".into(),
        Reason::TooLarge { files } => format!("{} file(s) over 1 GB not uploaded: {}", files.len(), files.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", ")),
        Reason::BadNames { files } => format!("{} file(s) with names this system can't use not downloaded: {}", files.len(), files.join(", ")),
        Reason::SignIn => "sign in again (`quiet sync login`)".into(),
        Reason::Locked => "it is end-to-end encrypted: unlock it here (`quiet sync e2ee join` or `recover`)".into(),
        Reason::Upgrade => "update Quiet".into(),
        Reason::FirstChoice => "both this folder and the cloud have files: `quiet sync now FOLDER --merge` puts them together, or `quiet sync clone` downloads into a new folder".into(),
        Reason::LibraryGone => "its cloud copy was removed (restorable for 30 days at app.quiet.md/account)".into(),
        Reason::OtherSync => "this folder also syncs with GitHub".into(),
        Reason::LocalOnly => "this folder is only on this device".into(),
        Reason::Local { message } | Reason::Other { message } => message.clone(),
    }
}

fn ago(ms: u64) -> String {
    let s = fdl_core::remote::cloud::now().saturating_sub(ms) / 1000;
    match s { 0..60 => "just now".into(), 60..3600 => format!("{} min ago", s / 60), 3600..86400 => format!("{} h ago", s / 3600), _ => format!("{} days ago", s / 86400) }
}

fn size(b: u64) -> String { if b >= 1 << 30 { format!("{:.1} GB", b as f64 / (1u64 << 30) as f64) } else { format!("{:.1} MB", b as f64 / (1u64 << 20) as f64) } }

/// One sync of a linked folder, its progress on stderr; the status it leaves is kept for the app and `status`.
pub(crate) fn sync_one(run: &Run, link: &Link, out: &mut String) -> R<SyncState> {
    let last = std::cell::Cell::new(0u64);
    let progress = |p: Phase, done: u64, total: u64, _: Option<(u64, u64)>| if total > 0 && done != last.get() { last.set(done); eprintln!("{} {done}/{total}", if p == Phase::FirstDownload { "downloading" } else { "uploading" }) };
    let r = local::sync_folder(run, link, &|| false, &progress);
    let prev = run.home.last_state(&link.key).unwrap_or_default();
    let state = local::folder_state(&prev, &r);
    run.home.set_last_state(&link.key, &state);
    match r {
        Ok((_, o)) => {
            let name = name_of(&link.path);
            let mut parts = vec![];
            if !o.uploaded.is_empty() { parts.push(format!("{} up", o.uploaded.len())) }
            if !o.downloaded.is_empty() { parts.push(format!("{} down", o.downloaded.len())) }
            if !o.merged.is_empty() { parts.push(format!("{} merged", o.merged.len())) }
            if !o.conflicts.is_empty() { parts.push(format!("{} conflict(s) kept for you to pick in Quiet", o.conflicts.len())) }
            *out += &format!("{name}\t{}{}\n", state_line(&state), if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) });
            Ok(state)
        }
        Err(e) => Err(noting(run.home, e)),
    }
}

/// A line typed at the terminal after `prompt` (on stderr); None at the end of input.
fn ask(prompt: &str) -> Option<String> {
    use std::io::Write;
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut s = String::new();
    (std::io::stdin().read_line(&mut s).ok()? > 0).then(|| s.trim().to_string())
}

/// `quiet sync login --email [ADDRESS] [--code CODE]`: a code sent to the address, then typed here (five tries).
/// Without a terminal (a script, `quiet mcp`) it only sends the code, and `--code` signs in with it afterwards.
fn email_login(home: &Home, a: &Args) -> R<api::User> {
    use std::io::IsTerminal;
    let tty = std::io::stdin().is_terminal();
    let email = match a.get("email") {
        Some(e) => e.trim().to_string(),
        None if tty => ask("Email: ").unwrap_or_default(),
        None => return Err(fail("usage", "--email needs an address here").hint("quiet sync login --email you@example.com")),
    };
    if email.is_empty() { return Err(fail("usage", "no email address")) }
    let signed_in = |code: &str| local::sign_in_email(home, http(home), &email, &local::clean_code(code), PLATFORM);
    if let Some(code) = a.get("code") { return signed_in(code).map_err(code_err) }
    let sent = api(home).email_start(&email).map_err(err)?;
    if !tty { return Err(fail("code_sent", format!("a code was sent to {email}; it works for {} minutes", sent.expires_in / 60)).hint(format!("quiet sync login --email {email} --code CODE"))) }
    eprintln!("A 6-digit code was sent to {email}. It works for {} minutes; look in spam if it doesn't arrive.", sent.expires_in / 60);
    loop {
        let Some(code) = ask("Code: ") else { return Err(fail("cancelled", "no code entered")) };
        if code.is_empty() { continue }
        match signed_in(&code) {
            Err(Error::Auth(m)) if m == api::EMAIL_CODE_WRONG => eprintln!("That code isn't right; try again."),
            r => return r.map_err(code_err),
        }
    }
}

fn code_err(e: Error) -> Fail {
    match e {
        Error::Auth(m) if m == api::EMAIL_CODE_EXPIRED => fail("code_expired", "that code has expired or was used").hint("`quiet sync login --email ADDRESS` sends a new one"),
        Error::Auth(m) if m == api::EMAIL_CODE_WRONG => fail("code_wrong", "that code isn't right"),
        e => err(e),
    }
}

/// `quiet sync e2ee …`: end-to-end encryption on this device (cloud-e2ee.md §6, §8).
fn e2ee(home: &Home, a: &Args, out: &mut String) -> R<()> {
    use fdl_core::remote::cloud::e2ee::account::{self as acc, DeviceKeys, Hold, Join, PairUi};
    use fdl_core::remote::cloud::e2ee::recovery::RecoveryKey;
    let json_out = a.has("json");
    let run = run(home)?;
    let api = api(home);
    let e2 = |e: fdl_core::remote::cloud::e2ee::Error| fail("e2ee", e.0);
    let me = run.device.clone();
    struct Term;
    impl PairUi for Term {
        fn show(&self, code: &str) { eprintln!("On the other device, enter: {code}") }
        fn confirm(&self, digits: &str) -> bool { ask(&format!("Both screens show {digits}? [y/N] ")).is_some_and(|s| s.eq_ignore_ascii_case("y")) }
    }
    let unlocked = || home.unlocked(&api).map_err(err)?.ok_or_else(|| fail("locked", "this device has no keys for end-to-end encryption").hint("`quiet sync e2ee setup` (the first device), `join` (pair with one that has them) or `recover`"));
    match a.pos.get(1).map(String::as_str).unwrap_or("status") {
        "status" => {
            let has = home.device_keys().is_some();
            let c = home.load();
            let mut devices = vec![];
            let mut epoch = 0;
            if has { let u = unlocked()?; let u = u.lock().unwrap(); epoch = u.epoch(); devices = u.members.devices.values().filter(|d| d.revoked.is_none()).map(|d| json!({ "id": d.id, "name": u.device_name(&d.id).unwrap_or_default(), "this": d.id == u.device.id })).collect(); }
            let folders: Vec<Value> = c.folders.iter().map(|l| json!({ "folder": name_of(&l.path), "encrypted": c.encrypted.contains(&l.library) })).collect();
            if json_out { *out += &format!("{}
", json!({ "keys": has, "epoch": epoch, "devices": devices, "folders": folders })); return Ok(()) }
            *out += if has { "this device has the keys\n" } else { "this device has no keys (`quiet sync e2ee setup`, `join` or `recover`)\n" };
            for d in &devices { *out += &format!("device\t{}{}\n", d["name"].as_str().unwrap_or(""), if d["this"] == true { "\t(this one)" } else { "" }); }
            for f in &folders { *out += &format!("{}\t{}\n", f["folder"].as_str().unwrap_or(""), if f["encrypted"] == true { "end-to-end encrypted" } else { "not encrypted" }); }
            Ok(())
        }
        "setup" => {
            if home.device_keys().is_some() { return Err(fail("exists", "this device has its keys already")) }
            let (u, rk) = acc::setup(&api, DeviceKeys::generate(&me.id), &me.name).map_err(|e| fail("e2ee", e.0).hint("another device set the keys up already? `quiet sync e2ee join` pairs with it"))?;
            home.keep_unlocked(u);
            let w = rk.code().expect("a new key is made from a code");
            *out += &if json_out { format!("{}\n", json!({ "recovery_key": w })) } else { format!("End-to-end encryption is set up. Your recovery code (write it down; it is shown once, and without it and your devices nothing can be read again):\n\n{w}\n") };
            Ok(())
        }
        "recover" => {
            // --words: the flag before codes, for a script still passing an old code's 24 words.
            let text = match a.get("code").or(a.get("words")) { Some(w) => w.to_string(), None => ask("Recovery code: ").unwrap_or_default() };
            let rk = RecoveryKey::parse(&text).map_err(e2)?;
            let u = acc::recover(&api, &rk, DeviceKeys::generate(&me.id), &me.name).map_err(e2)?;
            home.keep_unlocked(u);
            *out += if json_out { "{\"recovered\":true}\n" } else { "this device has the keys again\n" };
            Ok(())
        }
        // This device has the keys and lets another in: a code to type there.
        "pair" => {
            let u = unlocked()?;
            let mut u = u.lock().unwrap();
            let id = acc::hold(&api, &mut u, if a.has("qr") { Hold::Qr } else { Hold::Code }, &Term).map_err(e2)?;
            home.note_trusted(&u);
            *out += &if json_out { format!("{}\n", json!({ "added": id })) } else { format!("{} has the keys now\n", u.device_name(&id).unwrap_or(id)) };
            Ok(())
        }
        // This device gets the keys from one that has them.
        "join" => {
            if home.device_keys().is_some() { return Err(fail("exists", "this device has its keys already")) }
            let code = match a.pos.get(2) { Some(c) => c.clone(), None => ask("Code from the other device: ").unwrap_or_default() };
            let how = if code.starts_with("quietmd://") { Join::Qr(code) } else { Join::Code(code) };
            let u = acc::join(&api, DeviceKeys::generate(&me.id), &me.name, how, &Term).map_err(e2)?;
            home.keep_unlocked(u);
            *out += if json_out { "{\"joined\":true}\n" } else { "this device has the keys now\n" };
            Ok(())
        }
        // 允许: a new device that asked to be let in (`request`, or the app waiting on a new computer); the
        // oldest one, or the pairing id given; waits up to --wait seconds (default 0) for one to ask.
        "allow" => {
            let u = unlocked()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(a.get("wait").and_then(|w| w.parse().ok()).unwrap_or(0));
            let id = loop {
                let open = acc::pending(&api).map_err(e2)?;
                let pick = match a.pos.get(2) { Some(want) => open.into_iter().find(|i| i == want), None => open.into_iter().next() };
                if let Some(id) = pick { break id }
                if std::time::Instant::now() >= deadline { return Err(fail("not_found", "no device is asking to be let in").hint("on the new device, sign in (the app asks by itself) or run `quiet sync e2ee request`")) }
                std::thread::sleep(std::time::Duration::from_secs(1));
            };
            let mut u = u.lock().unwrap();
            let added = acc::allow(&api, &mut u, &id, &Term).map_err(e2)?;
            home.note_trusted(&u);
            *out += &if json_out { format!("{}\n", json!({ "added": added })) } else { format!("{} has the keys now\n", u.device_name(&added).unwrap_or(added)) };
            Ok(())
        }
        // This device asks to be let in: a device that has the keys says 允许 (`allow`, or the app's notice).
        "request" => {
            if home.device_keys().is_some() { return Err(fail("exists", "this device has its keys already")) }
            eprintln!("Waiting for another device to allow this one (Settings › Sync there, or `quiet sync e2ee allow`)…");
            let u = acc::request(&api, DeviceKeys::generate(&me.id), &me.name, &Term).map_err(e2)?;
            home.keep_unlocked(u);
            *out += if json_out { "{\"joined\":true}\n" } else { "this device has the keys now\n" };
            Ok(())
        }
        // A device off the list: what is written from now on it can't read.
        "remove" => {
            let spec = a.pos.get(2).ok_or_else(|| fail("usage", "missing a device (`quiet sync e2ee status` lists them)"))?;
            let u = unlocked()?;
            let mut u = u.lock().unwrap();
            let hits: Vec<String> = u.members.devices.values().filter(|d| d.revoked.is_none() && (d.id.starts_with(spec.as_str()) || d.name == *spec)).map(|d| d.id.clone()).collect();
            let [id] = hits.as_slice() else { return Err(fail("not_found", format!("no single device {spec:?}")).hint("`quiet sync e2ee status` lists them")) };
            if *id == u.device.id { return Err(fail("usage", "that is this device")) }
            u.revoke(&api, id).map_err(e2)?;
            home.note_trusted(&u);
            *out += if json_out { "{\"removed\":true}\n" } else { "removed; it can't read anything written from now on\n" };
            Ok(())
        }
        // A new recovery code (导出恢复码): the one before stops working.
        "recovery-code" => {
            let w = home.new_recovery_code(&api).map_err(err)?;
            *out += &if json_out { format!("{}\n", json!({ "recovery_key": w })) } else { format!("Your new recovery code (write it down; it is shown once, and the one before no longer works):\n\n{w}\n") };
            Ok(())
        }
        // A synced folder's cloud copy encrypted, its history with it; the service lets go of the plaintext.
        "encrypt" => {
            let t = top(a.pos.get(2).ok_or_else(|| fail("usage", "missing a folder"))?)?;
            let link = home.load().link(&t.key).cloned().ok_or_else(|| fail("not_synced", format!("{} doesn't sync", name_of(&t.path))))?;
            local::encrypt_folder(&run, &link, &name_of(&t.path), &|d, n| if !json_out { eprint!("\rcopying the history: {d}/{n}") }).map_err(|e| noting(home, e))?;
            if !json_out { eprintln!(); }
            *out += &if json_out { format!("{}\n", json!({ "folder": t.key, "encrypted": true })) } else { format!("{} is end-to-end encrypted in the cloud now\n", name_of(&t.path)) };
            Ok(())
        }
        s => Err(fail("usage", format!("no `quiet sync e2ee {s}`")).hint("status, setup, recover, recovery-code, pair, join, allow, request, remove or encrypt")),
    }
}

/// `quiet sync SUBCOMMAND …`.
pub fn sync(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let json_out = a.has("json");
    let sub = a.pos.first().map(String::as_str).unwrap_or("status");
    let arg = |i: usize, what: &str| a.pos.get(i).map(String::as_str).ok_or_else(|| fail("usage", format!("missing {what}")).hint("`quiet help sync` shows how to call it"));
    match sub {
        "login" if home.self_hosted() => Err(fail("own_server", format!("this computer syncs with your own server, {}", local::host(&home.base)))
            .hint("`quiet sync server official` goes back to Quiet's service")),
        "deploy" => {
            let token = cf_token(a)?;
            let mut o = Options::new(env!("CARGO_PKG_VERSION"));
            if let Some(n) = a.get("name") { o.name = n.into() }
            o.account = a.get("account").map(String::from);
            o.region = a.get("region").map(String::from);
            o.domain = a.get("domain").map(String::from);
            o.storage = match a.get("storage").unwrap_or("auto") { "auto" => Storage::Auto, "do" => Storage::DurableObjects, "r2" => Storage::R2, x => return Err(fail("bad_args", format!("--storage {x:?}: auto, do or r2"))) };
            if let Some(q) = a.get("quota-gb") { o.quota = Some(q.parse::<u64>().map_err(|_| fail("bad_args", "--quota-gb takes a whole number"))? << 30) }
            let cf = local::http_for(deploy::API, None);
            let d = deploy::deploy(&*cf, &token, &o, &|st| eprintln!("{}", step_text(st))).map_err(deploy_err)?;
            // The key is in the link alone: a connection that fails still leaves it with the person.
            let (home, _) = local::connect(http_for(&d.connection.base), &d.connection, PLATFORM)
                .map_err(|e| { let f = err(e); let h = format!("the server is up; connect to it with `quiet sync connect {}` (keep the link to yourself)", d.connection.link()); f.hint(h) })?;
            home.update(|c| c.worker = Some(d.name.clone())).map_err(err)?;
            *out += &if json_out { format!("{}\n", json!({ "server": home.base, "workers_dev": d.workers_dev, "account": d.account, "name": d.name, "storage": d.storage, "region": d.region, "link": d.connection.link() })) } else {
                format!("Your server is up at {} and this computer syncs with it.\nThe link below connects any device (keep it to yourself; `quiet sync rotate-key` makes a new one):\n{}\n\nNext: `quiet sync on FOLDER`; on a phone, `quiet sync pair` shows a code to scan.\n", home.base, d.connection.link())
            };
            Ok(())
        }
        "connect" => {
            let text = match (a.pos.get(1).map(String::as_str), a.pos.get(2)) {
                (Some("-") | None, _) => read_stdin("a connection link")?,
                (Some(addr), Some(k)) => format!("{addr} {k}"),
                (Some(l), None) => l.to_string(),
            };
            let c = Connection::parse(&text).ok_or_else(|| match Connection::address_only(&text) {
                Some(b) => fail("key_missing", format!("{b} is the server's address; connecting also takes its key")).hint(format!("`quiet sync pair` on a connected device gives a link with one; with none connected, `quiet sync recover {b}` makes a new key with the Cloudflare account it runs on")),
                None => fail("bad_args", "that isn't a connection link").hint("paste the whole link, https://…/pair#…, or the address and the key"),
            })?;
            let (home, _) = local::connect(http_for(&c.base), &c, PLATFORM).map_err(|e| match e {
                Error::Auth(m) => fail("bad_key", m).hint("the key may have been replaced, or the code used or run out: `quiet sync pair` on a connected device gives a new one"),
                e => err(e),
            })?;
            *out += &if json_out { format!("{}\n", json!({ "server": home.base })) } else { format!("connected to {}; this computer syncs with it from now on (`quiet sync on FOLDER`)\n", local::host(&home.base).replace('_', ":")) };
            Ok(())
        }
        // A new key made with the Cloudflare account the server runs on (the link lost, no device connected), then connected.
        "recover" => {
            let base = local::server_base(arg(1, "the server's address")?).ok_or_else(|| fail("bad_args", "that isn't a server address"))?;
            let kept = Home::for_base(&base).cloudflare_token();
            let token = match kept { Some(t) if !a.has("wrangler") && !a.has("token-stdin") => t, _ => cf_token(a)? };
            let cf = local::http_for(deploy::API, None);
            let c = deploy::recover(&*cf, &token, &base).map_err(|e| match e {
                Error::NotFound(m) => fail("not_found", m).hint(format!("sign in to the Cloudflare account it was deployed with and make a token at {}", deploy::token_page())),
                e => deploy_err(e),
            })?;
            let (home, _) = local::connect(http_for(&c.base), &c, PLATFORM)
                .map_err(|e| { let h = format!("the new key is made; connect with `quiet sync connect {}` (keep the link to yourself)", c.link()); err(e).hint(h) })?;
            let _ = home.set_cloudflare_token(&token);
            *out += &if json_out { format!("{}\n", json!({ "server": home.base, "link": c.link() })) } else {
                format!("A new key is made and this computer syncs with {} again.\nThe old key and links no longer connect anything; devices already connected stay connected.\nThe new link (keep it; it connects any device):\n{}\n", local::host(&home.base).replace('_', ":"), c.link())
            };
            Ok(())
        }
        "server" => {
            let data = home.data.clone();
            match a.pos.get(1).map(String::as_str) {
                None => { *out += &if json_out { format!("{}\n", json!({ "server": home.base, "own": home.self_hosted() })) } else { format!("{}{}\n", home.base, if home.self_hosted() { " (your own)" } else { " (Quiet's service)" }) }; }
                Some("official") => {
                    local::select(&data, None).map_err(err)?;
                    *out += &format!("this computer syncs with Quiet's service again ({})\n", local::official_base());
                }
                Some(addr) => {
                    let base = local::server_base(addr).ok_or_else(|| fail("bad_args", format!("{addr:?} isn't a server address")))?;
                    if Home::for_base(&base).token().is_none() { return Err(fail("not_connected", format!("this computer hasn't connected to {base}")).hint("`quiet sync connect LINK` connects with its link")) }
                    local::select(&data, Some(&base)).map_err(err)?;
                    *out += &format!("this computer syncs with {base} again\n");
                }
            }
            Ok(())
        }
        "pair" => {
            own(&home)?;
            run(&home)?;
            let p = api(&home).pair_code().map_err(|e| noting(&home, e))?;
            let c = Connection::parse(&p.link).ok_or_else(|| fail("sync", "the server sent a link this version can't read"))?;
            if json_out { *out += &format!("{}\n", json!({ "link": p.link, "app_link": c.app_link(), "expires": p.expires })); return Ok(()) }
            *out += &format!("{}\nScan it with the phone's camera and choose Open in Quiet, or paste this link in Quiet on the other device (Settings › Sync › Your own server):\n{}\nIt works once, until {}.\n", local::qr_text(&c.app_link()), p.link, fmt_time(p.expires));
            Ok(())
        }
        "rotate-key" => {
            own(&home)?;
            run(&home)?;
            let k = api(&home).rotate_key().map_err(|e| noting(&home, e))?;
            *out += &if json_out { format!("{}\n", json!({ "link": k.link })) } else { format!("New key made: the old link no longer connects anything; devices already connected stay connected.\nThe new link:\n{}\n", k.link) };
            Ok(())
        }
        "upgrade-server" => {
            own(&home)?;
            let name = a.get("name").map(String::from).or_else(|| deploy::worker_name(&home.base)).or_else(|| home.load().worker).ok_or_else(|| fail("usage", "which Worker? the server isn't on workers.dev").hint("pass --name WORKER"))?;
            let token = cf_token(a)?;
            let cf = local::http_for(deploy::API, None);
            deploy::upgrade(&*cf, &token, a.get("account"), &name, env!("CARGO_PKG_VERSION")).map_err(deploy_err)?;
            *out += &format!("{name} now runs the server of Quiet {}\n", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "login" if a.has("email") || a.get("email").is_some() => {
            let u = email_login(&home, a)?;
            *out += &if json_out { format!("{}\n", json!({ "signed_in": u })) } else { format!("signed in as {}\n", u.email) };
            Ok(())
        }
        "login" => {
            // Out of reach (a proxy only the browser uses): say which server, and how to name the proxy.
            let reach = |e: Error| { let off = matches!(e, Error::Offline(_)); let f = err(e); if off { f.hint("if you use a proxy, set HTTPS_PROXY (e.g. http://127.0.0.1:7890 or socks5://127.0.0.1:7891) or turn on your proxy app's TUN mode") } else { f } };
            let u = match signin::test_id_token() {
                Some(t) => local::sign_in(&home, http(&home), &t, PLATFORM).map_err(reach)?,
                None if a.has("device") => {
                    let t = signin::device_flow(&*http(&home), &|url, code| eprintln!("On a phone or another computer, go to {url} and enter {code}")).map_err(reach)?;
                    local::sign_in(&home, http(&home), &t, PLATFORM).map_err(reach)?
                }
                None => {
                    let p = signin::begin().map_err(|e| err(e).hint("set QUIET_GOOGLE_DESKTOP_CLIENT_ID, or use a build that has it"))?;
                    open_browser(&p.url);
                    let c = p.wait_code(&format!("{}/signed-in", local::web_base(&home.base)), &|| false).map_err(err)?;
                    let h = http(&home);
                    local::sign_in_code(&home, h.clone(), &c.google, &|| c.exchange(&*h), PLATFORM).map_err(reach)?
                }
            };
            *out += &if json_out { format!("{}\n", json!({ "signed_in": u })) } else { format!("signed in as {}\n", u.email) };
            Ok(())
        }
        "logout" => {
            if a.has("everywhere") { api(&home).revoke(None).map_err(err)?; }
            local::sign_out(&home, http(&home), PLATFORM).map_err(err)?;
            *out += &if json_out { "{\"signed_out\":true}\n".into() } else { "signed out; the folders stay as they are on this computer\n".to_string() };
            Ok(())
        }
        // Which proxy sync goes through, and whether Quiet's server and Google's sign-in can be reached through it.
        "check" => {
            use fdl_core::remote::{Http, Request, UreqHttp, proxy};
            let r = proxy::refresh().0;
            let from = match r.from { proxy::Source::Env => "the environment (HTTPS_PROXY / ALL_PROXY)", proxy::Source::Setting => "Settings › Sync", proxy::Source::Pac => "the system's automatic setup (PAC)", proxy::Source::Manual => "the system's proxy", proxy::Source::None => "none" };
            let probe = |url: String| {
                let h = UreqHttp::new(None);
                let t = std::time::Instant::now();
                let res = h.send(Request { method: "GET".into(), url, headers: vec![], body: None });
                let ms = t.elapsed().as_millis() as u64;
                match res { Ok(x) => json!({ "ok": true, "status": x.status, "ms": ms, "via": h.way().flatten().unwrap_or_else(|| "direct".into()) }), Err(e) => json!({ "ok": false, "error": e.to_string(), "ms": ms }) }
            };
            let quiet = probe(format!("{}/v1/status", home.base.trim_end_matches('/')));
            let google = probe("https://oauth2.googleapis.com/".into());
            let own = home.self_hosted();
            let host = home.base.split("://").nth(1).unwrap_or(&home.base).trim_end_matches('/').to_string();
            // what to try when the server can't be reached: the proxy; for workers.dev, a domain of one's own
            let hint = (quiet["ok"] != true).then(|| format!("{}{}",
                if r.proxies.is_empty() { "no proxy is in use: if the browser reaches it through a proxy, give Quiet the proxy's address (Settings › Network & Privacy › Proxy, or HTTPS_PROXY) or turn on the proxy app's TUN mode" } else { "the proxy above didn't get through: check that it is running and that it can reach the server" },
                if host.ends_with(".workers.dev") { "; workers.dev addresses are unreliable in some regions (mainland China): add a custom domain to the Worker on Cloudflare and connect with the link's address replaced by it (or `quiet sync deploy --domain HOST`)" } else { "" }));
            let v = json!({ "proxy": { "from": from, "proxies": r.proxies, "direct": r.direct }, "server": { "host": host, "own": own }, "quiet": quiet, "google": google, "hint": hint });
            if json_out { *out += &format!("{v}\n"); return Ok(()) }
            *out += &format!("proxy: {from}{}\n", if r.proxies.is_empty() { String::new() } else { format!(": {}{}", r.proxies.join(", "), if r.direct { ", then direct" } else { "" }) });
            let name = if own { format!("{host} (your own server)") } else { host.clone() };
            for (name, x) in [(name, &v["quiet"]), ("oauth2.googleapis.com (Google sign-in)".into(), &v["google"])] {
                *out += &if x["ok"] == true { format!("{name}: reachable via {} ({} ms)\n", x["via"].as_str().unwrap_or(""), x["ms"]) } else { format!("{name}: can't connect: {}\n", x["error"].as_str().unwrap_or("")) };
            }
            if let Some(h) = v["hint"].as_str() { *out += &format!("hint: {h}\n"); }
            Ok(())
        }
        "status" => {
            let s = status(&home);
            if json_out { *out += &format!("{}\n", serde_json::to_string(&s).unwrap()); return Ok(()) }
            let own = s.server.as_ref().map(|v| local::host(&v.base).replace('_', ":"));
            *out += &match &s.account {
                AccountState::SignedIn { .. } if let Some(h) = &own => format!("connected to your server {h}{}\n", s.usage.map(|u| format!(", {} of {} used", size(u.current + u.history), size(u.quota))).unwrap_or_default()),
                AccountState::SignedOut | AccountState::SigningIn | AccountState::Expired { .. } if let Some(h) = &own => format!("not connected to your server {h} (`quiet sync connect LINK`, or `quiet sync server official`)\n"),
                AccountState::SignedOut | AccountState::SigningIn => "not signed in (`quiet sync login`)\n".to_string(),
                AccountState::SignedIn { email, .. } => format!("signed in as {email}{}\n", s.usage.map(|u| format!(", {} of {} used", size(u.current + u.history), size(u.quota))).unwrap_or_default()),
                AccountState::Expired { email } => format!("the sign-in of {email} ran out (`quiet sync login`)\n"),
            };
            for f in &s.folders {
                let c = if f.conflicts > 0 { format!(", {} conflict(s)", f.conflicts) } else { String::new() };
                *out += &format!("{}\t{}{c}\n", f.name, state_line(&f.state));
            }
            for l in &s.elsewhere { *out += &format!("{}\tin the cloud only (`quiet sync clone {} DEST`)\n", l.name, l.id); }
            Ok(())
        }
        "on" => {
            let t = top(arg(1, "a folder")?)?;
            let run = run(&home)?;
            let api = api(&home);
            // --merge: put together with the --join library, a copy of the folder kept first; from another library too
            let link = match (a.get("join"), a.has("merge")) {
                (Some(lib), true) => {
                    let mut libs = api.libraries().map_err(|e| noting(&home, e))?;
                    home.open_names(&api, &mut libs, &mut Default::default());
                    let id = libs.iter().find(|l| l.id == lib || l.name == lib).map(|l| l.id.clone()).ok_or_else(|| fail("not_found", format!("no cloud folder {lib}")).hint("`quiet sync list-remote` lists them"))?;
                    let (link, shot) = local::merge_into(&home, &api, &t.key, &t.path, &name_of(&t.path), &id).map_err(|e| noting(&home, e))?;
                    if !json_out { *out += &format!("{} put together with the cloud folder {id}; a copy of it as it was is at {}\n", name_of(&t.path), shot.display()); }
                    link
                }
                (_, true) => return Err(fail("usage", "--merge needs --join LIBRARY")),
                (join, false) => {
                    let had = home.load().link(&t.key).is_some();
                    let link = local::turn_on(&home, &api, &t.key, &t.path, &name_of(&t.path), join).map_err(|e| noting(&home, e))?;
                    if !json_out { *out += &format!("{} syncs with the cloud now\n", name_of(&t.path)); }
                    // a namesake left apart: how to put the two together
                    if !had && join.is_none() && !link.merge && !json_out && let Ok(mut libs) = api.libraries() {
                        home.open_names(&api, &mut libs, &mut Default::default());
                        let name = name_of(&t.path);
                        if let Some(o) = libs.iter().find(|l| l.id != link.library && l.name == name && !home.load().folders.iter().any(|f| f.library == l.id)) {
                            *out += &format!("the cloud has another {name} ({}); this one went up apart. To put the two together: quiet sync on {name} --join {} --merge\n", o.id, o.id);
                        }
                    }
                    link
                }
            };
            let state = sync_one(&run, &link, out)?;
            if json_out { *out += &format!("{}\n", json!({ "folder": t.key, "library": link.library, "state": state })); }
            Ok(())
        }
        "off" => {
            let t = top(arg(1, "a folder")?)?;
            let l = local::turn_off(&home, &t.key).map_err(err)?;
            home.set_last_state(&t.key, &SyncState::Off);
            *out += &if json_out { format!("{}\n", json!({ "folder": t.key, "was": l.map(|l| l.library) })) } else { format!("{} no longer syncs; its files stay here\n", name_of(&t.path)) };
            Ok(())
        }
        "now" => {
            let run = run(&home)?;
            let keys: Vec<String> = match a.pos.get(1) {
                Some(spec) => {
                    let t = top(spec)?;
                    if home.load().link(&t.key).is_none() {
                        // Synced before (signed out since): `on` connects it to that cloud folder again, not a new one.
                        let before = fdl_core::remote::engine::State::load(&home.state_dir(&t.key)).is_ok_and(|s| !s.repo.is_empty());
                        let what = if before { "connects it to its cloud folder again" } else { "turns it on" };
                        return Err(fail("not_synced", format!("{} doesn't sync", name_of(&t.path))).hint(format!("`quiet sync on {spec}` {what}")))
                    }
                    if a.has("merge") { home.update(|c| if let Some(l) = c.link_mut(&t.key) { l.merge = true }).map_err(err)?; }
                    vec![t.key]
                }
                None => home.load().folders.iter().map(|l| l.key.clone()).collect(),
            };
            if keys.is_empty() { *out += "no folder syncs yet (`quiet sync on FOLDER`)\n"; return Ok(()) }
            let all = a.pos.get(1).is_none();
            let mut states = serde_json::Map::new();
            let mut text = String::new();
            for k in keys {
                let Some(link) = home.load().link(&k).cloned() else { continue };
                let st = match sync_one(&run, &link, &mut text) {
                    Ok(st) => st,
                    // All of them: one that can't sync (its cloud copy removed, a file in the way)
                    // says why on its line, and the others still go. Signed out, none can.
                    Err(f) if all && f.code != "signed_out" => {
                        let st = home.last_state(&k).unwrap_or_default();
                        text += &format!("{}\t{}\n", name_of(&link.path), if matches!(st, SyncState::Attention(_)) { state_line(&st) } else { f.message.clone() });
                        st
                    }
                    Err(f) => return Err(f),
                };
                states.insert(k, json!(st));
            }
            let keys: Vec<String> = states.keys().cloned().collect();
            if !json_out { crate::history::mirror_after_sync(&home, &keys, &mut text); }
            *out += &if json_out { format!("{}\n", Value::Object(states)) } else { text };
            Ok(())
        }
        "mirror" => crate::history::mirror(&home, a, out),
        "e2ee" => e2ee(&home, a, out),
        "list-remote" | "ls" => {
            run(&home)?;
            let mut libs = api(&home).libraries().map_err(|e| noting(&home, e))?;
            home.open_names(&api(&home), &mut libs, &mut Default::default());
            let c = home.load();
            if json_out { *out += &format!("{}\n", json!({ "libraries": libs })); return Ok(()) }
            if libs.is_empty() { *out += "nothing in the cloud yet\n"; }
            for l in libs {
                let here = c.folders.iter().find(|x| x.library == l.id).map(|x| format!("\there: {}", x.path.display())).unwrap_or_default();
                // An encrypted library's name opens with the keys; its counts the service can't see.
                let what = if l.encrypted() { "end-to-end encrypted".into() } else { format!("{} files, {}", l.files, size(l.bytes)) };
                *out += &format!("{}\t{}\t{what}\t{}{here}\n", l.name, l.id, ago(l.updated));
            }
            Ok(())
        }
        "clone" => {
            let run = run(&home)?;
            let lib = library(&home, arg(1, "a library (`quiet sync list-remote`)")?)?;
            let dest = std::path::absolute(arg(2, "where to put it")?).map_err(|e| fail("bad_args", e.to_string()))?;
            let (entries, fixed) = TopFolders::entries();
            if fixed { return Err(fail("fixed", "this run's folder list is fixed (QUIET_MD_HOME is set)").hint("set QUIET_MD_FOLDERS too, or unset QUIET_MD_HOME")) }
            let key = clone(&run, &lib, &dest, entries).map_err(|e| noting(&home, e))?;
            *out += &if json_out { format!("{}\n", json!({ "library": lib.id, "path": dest, "key": key })) } else { format!("{} downloaded to {} and added to Quiet's folders; it syncs from now on\n", lib.name, dest.display()) };
            Ok(())
        }
        "devices" => {
            run(&home)?;
            if a.pos.get(1).map(String::as_str) == Some("sign-out") {
                let id = arg(2, "a device's id (from `quiet sync devices`)")?;
                let ds = api(&home).sessions().map_err(|e| noting(&home, e))?;
                let d = ds.iter().find(|d| d.id.starts_with(id) && !id.is_empty()).ok_or_else(|| fail("not_found", format!("no device {id:?}")).hint("`quiet sync devices` lists them"))?;
                if d.current { return Err(fail("usage", "that is this computer").hint("`quiet sync logout` signs it out")) }
                api(&home).revoke(Some(&d.id)).map_err(|e| noting(&home, e))?;
                *out += &if json_out { format!("{}\n", json!({ "signed_out": d.id })) } else { format!("signed out {}; its folders stay on it\n", d.device_name) };
                return Ok(());
            }
            let ds = api(&home).sessions().map_err(|e| noting(&home, e))?;
            if json_out { *out += &format!("{}\n", json!({ "devices": ds })); return Ok(()) }
            for d in &ds {
                *out += &format!("{}\t{}\t{}\t{}{}\n", &d.id[..8.min(d.id.len())], d.kind, d.device_name, fmt_time(d.last_seen), if d.current { "\t(this computer)" } else { "" });
            }
            Ok(())
        }
        // What both devices changed, still to decide (the app's 设置 › 同步 › 待确认的改动), and a pick on it.
        "conflicts" => {
            let links: Vec<Link> = match a.pos.get(1) {
                Some(spec) => { let t = top(spec)?; home.load().link(&t.key).cloned().into_iter().collect() }
                None => home.load().folders.clone(),
            };
            let mut list = vec![];
            for l in &links { for p in fdl_core::remote::cloud::conflict::pending(&home.data, &l.key, &l.path) { list.push((name_of(&l.path), p)) } }
            if json_out {
                let v: Vec<_> = list.iter().map(|(f, p)| json!({ "folder": f, "path": p.path, "device": p.device, "time": p.time, "places": p.places, "reverse": p.reverse, "outside": p.outside, "gone": p.gone })).collect();
                *out += &format!("{}\n", serde_json::Value::Array(v));
                return Ok(())
            }
            if list.is_empty() { *out += "nothing to review\n"; }
            for (f, p) in &list {
                let what = if p.gone { "\tdeleted or moved away (--keep theirs brings theirs back, --keep mine lets it go)" } else if p.reverse { "\ttook theirs (--keep theirs puts yours back)" } else { "" };
                *out += &format!("{f}/{}\t{} {}\t{}{}{what}\n", p.path, if p.outside { "changed by" } else { "changed on" }, p.device, fmt_time(p.time), if p.places > 1 { format!("\t{} places", p.places) } else { String::new() });
            }
            Ok(())
        }
        "resolve" => {
            use fdl_core::remote::cloud::conflict::{self, Pick};
            let (link, rel) = doc(&home, arg(1, "a document")?)?;
            let pick = match a.get("keep") {
                Some("mine") => Pick::Mine, Some("theirs") => Pick::Theirs, Some("both") => Pick::Both,
                _ => return Err(fail("usage", "--keep mine, theirs or both").hint("quiet sync resolve FOLDER/doc.xml --keep both")),
            };
            let records: Vec<_> = conflict::pending(&home.data, &link.key, &link.path).into_iter().filter(|p| p.path == rel).collect();
            if records.is_empty() { return Err(fail("not_found", format!("{rel} has nothing to review")).hint("`quiet sync conflicts` lists what has")) }
            for p in &records { conflict::settle(&link.path, &p.record, pick).map_err(err)? }
            *out += &if json_out { format!("{}\n", json!({ "folder": name_of(&link.path), "path": rel, "settled": records.len() })) }
                else { format!("{}/{rel}: kept {}{}\n", name_of(&link.path), match pick { Pick::Mine => "this device's", Pick::Theirs => "theirs", Pick::Both => "both" }, if records.len() > 1 { format!(" ({} records)", records.len()) } else { String::new() }) };
            Ok(())
        }
        "history" => {
            let run = run(&home)?;
            let (link, rel) = doc(&home, arg(1, "a document")?)?;
            let vs = api(&home).history(&link.library, &rel).map_err(|e| noting(&home, e))?;
            let _ = run;
            if json_out { *out += &format!("{}\n", json!({ "path": rel, "versions": vs })); return Ok(()) }
            if vs.is_empty() { *out += "no versions in the cloud yet\n"; }
            for (i, v) in vs.iter().enumerate() {
                *out += &format!("{}\t{}\t{}\t{}\t{}\n", i + 1, &v.commit[..12], fmt_time(v.time), v.device_name, v.sha.as_ref().map_or("removed".to_string(), |_| size_b(v.size)));
            }
            Ok(())
        }
        "restore" => {
            let run = run(&home)?;
            let (link, rel) = doc(&home, arg(1, "a document")?)?;
            let which = arg(2, "a version (from `quiet sync history DOC`)")?;
            let vs = api(&home).history(&link.library, &rel).map_err(|e| noting(&home, e))?;
            let v: &FileVersion = match which.parse::<usize>() {
                Ok(n) if n >= 1 && n <= vs.len() && which.len() < 6 => &vs[n - 1],
                _ => vs.iter().find(|v| v.commit.starts_with(which)).ok_or_else(|| fail("not_found", format!("no version {which:?} of {rel}")).hint("`quiet sync history DOC` lists them"))?,
            };
            if v.sha.is_none() { return Err(fail("bad_args", "that version is the file's removal").hint("pick an earlier one")) }
            let bytes = local::version(&run, &link.library, &v.commit, &rel).map_err(|e| noting(&home, e))?;
            fdl_core::remote::engine::Folder::write(&fdl_core::remote::engine::Dir(link.path.clone()), &rel, &bytes).map_err(err)?;
            let mut text = String::new();
            sync_one(&run, &link, &mut text)?;
            *out += &if json_out { format!("{}\n", json!({ "path": rel, "restored": v.commit })) } else { format!("{rel} is back as it was {} (from {}); the change went up as a new version\n", fmt_time(v.time), v.device_name) };
            Ok(())
        }
        "export" => {
            let run = run(&home)?;
            let dest = std::path::absolute(arg(1, "where to put it")?).map_err(|e| fail("bad_args", e.to_string()))?;
            local::empty_dest(&dest).map_err(err)?;
            let libs = api(&home).libraries().map_err(|e| noting(&home, e))?;
            let mut done = vec![];
            for l in &libs {
                let mut name = l.name.replace(['/', '\\', ':'], "_");
                let mut n = 2;
                while dest.join(&name).exists() { name = format!("{} ({n})", l.name); n += 1 }
                let files = local::download_to(&run, &l.id, None, &dest.join(&name)).map_err(|e| noting(&home, e))?;
                if !json_out { *out += &format!("{}\t{files} files\n", dest.join(&name).display()); }
                done.push(json!({ "library": l.id, "path": dest.join(&name), "files": files }));
            }
            if json_out { *out += &format!("{}\n", json!({ "exported": done })); }
            Ok(())
        }
        "space" => {
            run(&home)?;
            space(&home, a, json_out, out)
        }
        x => Err(fail("usage", format!("unknown sync command {x:?}")).hint("`quiet help sync` lists them")),
    }
}


/// `quiet sync space …` (docs/design/cloud-space.md): the account's space and each folder's share; one folder's
/// files, history or duplicates; clearing history (all, older than, deleted files', `.quiet/`'s, some files');
/// deleting a library from the cloud (`remove`, 30 days to bring it back) or for good (`purge`).
fn space(home: &Home, a: &Args, json_out: bool, out: &mut String) -> R<()> {
    let ap = api(home);
    let sp = ap.space().map_err(|e| noting(home, e))?;
    let arg = |i: usize, what: &str| a.pos.get(i).map(String::as_str).ok_or_else(|| fail("usage", format!("missing {what}")).hint("`quiet help sync` shows how to call it"));
    let find = |spec: &str, gone: bool| -> R<api::LibrarySpace> {
        let pool = if gone { &sp.deleted } else { &sp.libraries };
        let hits: Vec<&api::LibrarySpace> = pool.iter().filter(|l| l.id == spec || l.name.eq_ignore_ascii_case(spec)).collect();
        match hits.len() {
            1 => Ok(hits[0].clone()),
            0 if gone => Err(fail("not_found", format!("no library {spec:?} removed from the cloud")).hint("`quiet sync space` lists them")),
            0 => Err(fail("not_found", format!("no library {spec:?} in the cloud")).hint("`quiet sync space` lists them")),
            _ => Err(fail("ambiguous", format!("several libraries are called {spec:?}")).hint("pass its id (`quiet sync space --json`)")),
        }
    };
    match a.pos.get(1).map(String::as_str) {
        None => {
            if json_out { *out += &format!("{}\n", json!(sp)); return Ok(()) }
            let u = sp.usage;
            let used = u.current + u.history;
            *out += &format!("{} of {} used ({} files, {} version history), {} left\n", size_b(used), size_b(u.quota), size_b(u.current), size_b(u.history), size_b(u.quota.saturating_sub(used)));
            if u.quota > 0 && used >= u.quota { *out += "the cloud space is full: new edits stay on this computer until some is freed\n" }
            else if u.quota > 0 && used * 5 >= u.quota * 4 { *out += "the cloud space is nearly full\n" }
            for l in &sp.libraries {
                *out += &format!("\n{}\t{}\n  files\t{} in {}\n", l.name, l.id, size_b(l.current.bytes), l.current.files);
                let t = &l.types;
                for (what, x) in [("documents", t.documents), ("pictures", t.pictures), ("attachments", t.files), ("tables", t.tables), ("trash", t.trash), ("index and settings", t.internal)] {
                    if x.files > 0 { *out += &format!("    {what}\t{} in {}\n", size_b(x.bytes), x.files) }
                }
                *out += &format!("  version history\t{}\n", size_b(l.history.bytes));
                if l.history_deleted.bytes > 0 { *out += &format!("    of deleted files\t{} (`quiet sync space clear {} --deleted`)\n", size_b(l.history_deleted.bytes), l.name) }
                let ag = l.history_age;
                for (d, b) in [(7, ag.d7), (30, ag.d30), (90, ag.d90)] { if b > 0 { *out += &format!("    older than {d} days\tabout {} (`--older-than {d}d`)\n", size_b(b)) } }
                if l.duplicates.groups > 0 { *out += &format!("  duplicates\t{} files in {} groups, {} (stored once in the cloud)\n", l.duplicates.files, l.duplicates.groups, size_b(l.duplicates.bytes)) }
            }
            if !sp.deleted.is_empty() { *out += "\nremoved from the cloud (`quiet sync space purge LIBRARY` deletes one for good):\n" }
            for l in &sp.deleted { *out += &format!("{}\t{}\t{}\tremoved {}\n", l.name, l.id, size_b(l.current.bytes + l.history.bytes), l.deleted.map(fmt_time).unwrap_or_default()) }
            Ok(())
        }
        Some("clear") => {
            let l = find(arg(2, "a library (`quiet sync space`)")?, false)?;
            let mut what = api::ClearHistory { paths: a.all("path").to_vec(), deleted: a.has("deleted"), internal: a.has("internal"), ..Default::default() };
            if let Some(o) = a.get("older-than") {
                if !what.all() { return Err(fail("usage", "--older-than goes alone").hint("clear files' history in a second call")) }
                what.before = Some(fdl_core::remote::cloud::now().saturating_sub(age(o)?));
            }
            let before = sp.libraries.iter().find(|x| x.id == l.id).map_or(0, |x| x.history.bytes);
            let after = ap.clear(&l.id, &what).map_err(|e| noting(home, e))?;
            let now = after.libraries.iter().find(|x| x.id == l.id).map_or(0, |x| x.history.bytes);
            *out += &if json_out { format!("{}\n", json!({ "library": l.id, "cleared": what, "history_before": before, "history_after": now })) }
                else { format!("cleared; {}'s version history is {} now (was {}); the space comes back within a few minutes\n", l.name, size_b(now), size_b(before)) };
            Ok(())
        }
        Some("remove") => {
            let l = find(arg(2, "a library (`quiet sync space`)")?, false)?;
            if home.load().folders.iter().any(|f| f.library == l.id) { return Err(fail("synced_here", format!("{} syncs with a folder on this computer", l.name)).hint("`quiet sync off FOLDER` first")) }
            ap.remove(&l.id).map_err(|e| noting(home, e))?;
            *out += &if json_out { format!("{}\n", json!({ "removed": l.id })) } else { format!("{} is removed from the cloud; it can be brought back for 30 days\n", l.name) };
            Ok(())
        }
        Some("purge") => {
            let l = find(arg(2, "a library removed from the cloud (`quiet sync space`)")?, true)?;
            ap.purge(&l.id).map_err(|e| noting(home, e))?;
            *out += &if json_out { format!("{}\n", json!({ "purged": l.id })) } else { format!("{} is deleted for good\n", l.name) };
            Ok(())
        }
        Some(spec) => {
            let l = find(spec, false)?;
            let list = if a.has("duplicates") { api::SpaceList::Duplicates } else if a.has("history") { api::SpaceList::History } else { api::SpaceList::Files };
            let kind = match a.get("type") {
                None | Some("all") => None,
                Some(t) => Some([api::SpaceType::Documents, api::SpaceType::Pictures, api::SpaceType::Files, api::SpaceType::Tables].into_iter().find(|k| k.key() == t || (t == "attachments" && *k == api::SpaceType::Files))
                    .ok_or_else(|| fail("bad_args", format!("no type {t:?}")).hint("pictures, attachments, documents or tables"))?),
            };
            let sort = match a.get("sort") {
                None => api::SpaceSort::Size,
                Some(t) => [api::SpaceSort::Size, api::SpaceSort::Name, api::SpaceSort::Time, api::SpaceSort::Versions].into_iter().find(|k| k.key() == t)
                    .ok_or_else(|| fail("bad_args", format!("no sort {t:?}")).hint("size, name, time or versions"))?,
            };
            let num = |k: &str, d: u64| a.get(k).map_or(Ok(d), |v| v.parse::<u64>().map_err(|_| fail("bad_args", format!("--{k} takes a number"))));
            let (limit, offset) = (num("limit", 20)?.clamp(1, 200), num("offset", 0)?);
            let got = ap.space_files(&l.id, list, kind, sort, offset, limit).map_err(|e| noting(home, e))?;
            if json_out { *out += &format!("{}\n", json!({ "library": l.id, "list": list, "total": got.total, "items": got.items })); return Ok(()) }
            if got.items.is_empty() { *out += "nothing here\n" }
            for it in &got.items {
                let line = match list {
                    api::SpaceList::Files => format!("{}\t{}\t{}", size_b(it.size), fmt_time(it.time), it.path),
                    api::SpaceList::History => format!("{}\t{} versions\t{}{}", size_b(it.history_bytes), it.versions, it.path, if it.deleted { "\t(deleted)" } else { "" }),
                    api::SpaceList::Duplicates => format!("{}\t{} copies\t{}", size_b(it.size), it.copies, it.path),
                };
                *out += &line; *out += "\n";
            }
            let shown = offset + got.items.len() as u64;
            if shown < got.total { *out += &format!("{} of {}; --offset {shown} shows more\n", shown, got.total) }
            Ok(())
        }
    }
}

/// `30d`, `12h`, `2w`, or days alone, in ms.
fn age(s: &str) -> R<u64> {
    let (n, unit) = s.find(|c: char| !c.is_ascii_digit()).map_or((s, "d"), |i| s.split_at(i));
    let n: u64 = n.parse().map_err(|_| fail("bad_args", format!("--older-than {s:?}")).hint("like 30d, 12h or 2w"))?;
    let h = match unit { "h" => 1, "d" => 24, "w" => 24 * 7, _ => return Err(fail("bad_args", format!("--older-than {s:?}")).hint("like 30d, 12h or 2w")) };
    Ok(n * h * 3_600_000)
}

/// A time (ms since 1970) where the person is: `civil` puts it in the local zone itself.
pub(crate) fn fmt_time(ms: u64) -> String {
    let (y, mo, d, h, mi) = fdl_core::time::civil(ms / 1000);
    format!("{y}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

fn size_b(b: u64) -> String { if b < 1024 { format!("{b} B") } else if b < 1 << 20 { format!("{:.1} KB", b as f64 / 1024.) } else { size(b) } }

fn library(home: &Home, spec: &str) -> R<Library> {
    let mut libs = api(home).libraries().map_err(|e| noting(home, e))?;
    if libs.iter().all(|l| l.id != spec) { home.open_names(&api(home), &mut libs, &mut Default::default()) }
    let hits: Vec<Library> = libs.into_iter().filter(|l| l.id == spec || l.name == spec).collect();
    match hits.len() {
        1 => Ok(hits.into_iter().next().unwrap()),
        0 => Err(fail("not_found", format!("no library {spec:?} in the cloud")).hint("`quiet sync list-remote` lists them")),
        _ => Err(fail("ambiguous", format!("several libraries are called {spec:?}")).hint("pass its id (`quiet sync list-remote`)")),
    }
}

/// A document as the linked folder it is in and its path there: `Folder/a/b.md`, or a path on disk.
fn doc(home: &Home, spec: &str) -> R<(Link, String)> {
    let c = home.load();
    let on_disk = std::path::absolute(spec).ok().filter(|p| p.is_file()).map(|p| p.canonicalize().unwrap_or(p));
    for l in &c.folders {
        let root = l.path.canonicalize().unwrap_or(l.path.clone());
        let rel = match &on_disk {
            Some(p) => p.strip_prefix(&root).ok().map(|r| r.to_string_lossy().replace('\\', "/")),
            None => spec.split_once('/').filter(|(f, _)| name_of(&l.path).eq_ignore_ascii_case(f) || *f == l.key).map(|(_, r)| r.to_string()),
        };
        let Some(rel) = rel else { continue };
        // Extension optional, as elsewhere in the CLI.
        let rel = if l.path.join(&rel).is_file() || on_disk.is_some() { rel } else { ["xml", "md", "excalidraw", "sqlite"].iter().map(|e| format!("{rel}.{e}")).find(|r| l.path.join(r).is_file()).unwrap_or(rel) };
        return Ok((l.clone(), rel));
    }
    Err(fail("not_found", format!("{spec:?} isn't in a synced folder")).hint("write it as FOLDER/path/to/doc.xml, or give its path on disk"))
}

/// Downloads `lib` into `dest` (new or empty), then adds it to the folders Quiet lists and links it: synced
/// first under a stand-in key, so the folder's `.quiet/` is the library's own when Quiet opens it.
fn clone(run: &Run, lib: &Library, dest: &Path, entries: Vec<TopFolderEntry>) -> Result<String, Error> {
    local::empty_dest(dest)?;
    let temp = format!("clone-{}", uuid::Uuid::new_v4().simple());
    let link = Link { key: temp.clone(), path: dest.to_path_buf(), library: lib.id.clone(), merge: false, paused: false, apart: false };
    let first = local::sync_folder(run, &link, &|| false, &|_, d, t, _| if t > 0 { eprintln!("downloading {d}/{t}") });
    if let Err(e) = first { let _ = std::fs::remove_dir_all(run.home.state_dir(&temp)); return Err(e) }
    let mut tops = TopFolders::open_with(entries, false, crate::session::open_top);
    let key = tops.add(dest).map_err(|e| Error::Local(e.to_string()))?;
    let state = run.home.state_dir(&key);
    if let Some(p) = state.parent() { let _ = std::fs::create_dir_all(p); }
    std::fs::rename(run.home.state_dir(&temp), &state).map_err(|e| Error::Local(e.to_string()))?;
    let link = Link { key: key.clone(), ..link };
    run.home.update(|c| { c.folders.retain(|x| x.key != key); c.folders.push(link) })?;
    run.home.set_last_state(&key, &SyncState::Synced { at: fdl_core::remote::cloud::now() });
    Ok(key)
}

/// The status as `quiet sync status --json` and the app show it.
pub fn status(home: &Home) -> CloudStatus {
    let c = home.load();
    let account = match (&c.user, home.token()) {
        (Some(u), Some(_)) if !c.expired => AccountState::SignedIn { email: u.email.clone(), name: u.name.clone(), picture: u.picture.clone() },
        (Some(u), _) => AccountState::Expired { email: u.email.clone() },
        _ => AccountState::SignedOut,
    };
    let signed_in = matches!(account, AccountState::SignedIn { .. });
    let api = api(home);
    let usage = signed_in.then(|| api.me().ok().map(|m| m.usage)).flatten();
    let libs = if signed_in { api.libraries().unwrap_or_default() } else { vec![] };
    let (entries, _) = TopFolders::entries();
    let folders = entries.iter().map(|e| {
        let link = c.link(&e.key);
        let state = match link {
            None if home.other_sync(&e.key) => SyncState::Attention(Reason::OtherSync),
            None => SyncState::Off,
            Some(_) => home.last_state(&e.key).unwrap_or(SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None }),
        };
        FolderSync { key: e.key.clone(), name: name_of(&e.path), library: link.map(|l| l.library.clone()), state, conflicts: home.conflicts(&e.key) }
    }).collect();
    let elsewhere = libs.into_iter().filter(|l| !c.folders.iter().any(|x| x.library == l.id)).collect();
    let server = home.self_hosted().then(|| OwnServer { base: home.base.clone(), info: api.status().ok().and_then(|s| s.server), cloudflare: false });
    CloudStatus { account, usage, folders, elsewhere, server, ..Default::default() }
}

#[cfg(test)]
mod tests {
    /// Local time, once: 07:46 here prints as 07:46, not shifted by the zone a second time.
    #[test]
    fn times_print_in_the_local_zone_once() {
        let t = fdl_core::time::local_to_unix(2026, 12, 5, 7, 46) as u64;
        assert_eq!(super::fmt_time(t * 1000 + 59_999), "2026-12-05 07:46");
    }
}
