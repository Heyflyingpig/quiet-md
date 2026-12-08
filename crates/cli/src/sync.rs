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

fn err(e: Error) -> Fail {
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

fn api(home: &Home) -> Api { home.api(http(home), PLATFORM) }

/// The session's run, or "sign in".
fn run(home: &Home) -> R<Run<'_>> {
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

fn name_of(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string()) }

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
        SyncState::Syncing { phase, done, total, .. } => format!("{} {done}/{total}", match phase { Phase::Checking => "checking", Phase::Uploading | Phase::FirstUpload => "uploading", Phase::Downloading | Phase::FirstDownload => "downloading" }),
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
fn sync_one(run: &Run, link: &Link, out: &mut String) -> R<SyncState> {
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
            let (home, _) = local::connect(http_for(&d.connection.base), &d.connection, PLATFORM).map_err(err)?;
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
            let c = Connection::parse(&text).ok_or_else(|| fail("bad_args", "that isn't a connection link").hint("paste the whole link, https://…/pair#…, or the address and the key"))?;
            let (home, _) = local::connect(http_for(&c.base), &c, PLATFORM).map_err(|e| match e {
                Error::Auth(m) => fail("bad_key", m).hint("the key may have been replaced, or the code used or run out: `quiet sync pair` on a connected device gives a new one"),
                e => err(e),
            })?;
            *out += &if json_out { format!("{}\n", json!({ "server": home.base })) } else { format!("connected to {}; this computer syncs with it from now on (`quiet sync on FOLDER`)\n", local::host(&home.base).replace('_', ":")) };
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
            let v = json!({ "proxy": { "from": from, "proxies": r.proxies, "direct": r.direct }, "quiet": quiet, "google": google });
            if json_out { *out += &format!("{v}\n"); return Ok(()) }
            *out += &format!("proxy: {from}{}\n", if r.proxies.is_empty() { String::new() } else { format!(": {}{}", r.proxies.join(", "), if r.direct { ", then direct" } else { "" }) });
            for (name, x) in [(home.base.split("://").nth(1).unwrap_or(&home.base).to_string(), &v["quiet"]), ("oauth2.googleapis.com (Google sign-in)".into(), &v["google"])] {
                *out += &if x["ok"] == true { format!("{name}: reachable via {} ({} ms)\n", x["via"].as_str().unwrap_or(""), x["ms"]) } else { format!("{name}: can't connect: {}\n", x["error"].as_str().unwrap_or("")) };
            }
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
            let link = local::turn_on(&home, &api, &t.key, &t.path, &name_of(&t.path), a.get("join")).map_err(|e| noting(&home, e))?;
            if !json_out { *out += &format!("{} syncs with the cloud now\n", name_of(&t.path)); }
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
            *out += &if json_out { format!("{}\n", Value::Object(states)) } else { text };
            Ok(())
        }
        "list-remote" | "ls" => {
            run(&home)?;
            let libs = api(&home).libraries().map_err(|e| noting(&home, e))?;
            let c = home.load();
            if json_out { *out += &format!("{}\n", json!({ "libraries": libs })); return Ok(()) }
            if libs.is_empty() { *out += "nothing in the cloud yet\n"; }
            for l in libs {
                let here = c.folders.iter().find(|x| x.library == l.id).map(|x| format!("\there: {}", x.path.display())).unwrap_or_default();
                *out += &format!("{}\t{}\t{} files, {}\t{}{here}\n", l.name, l.id, l.files, size(l.bytes), ago(l.updated));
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
        x => Err(fail("usage", format!("unknown sync command {x:?}")).hint("`quiet help sync` lists them")),
    }
}


/// A time (ms since 1970) where the person is: `civil` puts it in the local zone itself.
fn fmt_time(ms: u64) -> String {
    let (y, mo, d, h, mi) = fdl_core::time::civil(ms / 1000);
    format!("{y}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

fn size_b(b: u64) -> String { if b < 1024 { format!("{b} B") } else if b < 1 << 20 { format!("{:.1} KB", b as f64 / 1024.) } else { size(b) } }

fn library(home: &Home, spec: &str) -> R<Library> {
    let libs = api(home).libraries().map_err(|e| noting(home, e))?;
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
    let link = Link { key: temp.clone(), path: dest.to_path_buf(), library: lib.id.clone(), merge: false, paused: false };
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
    let server = home.self_hosted().then(|| OwnServer { base: home.base.clone(), info: api.status().ok().and_then(|s| s.server) });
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
