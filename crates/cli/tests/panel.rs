//! `quiet mcp --app`: its MCP side on stdio and its HTTP side (integrations/codex/PANEL.md) over real TCP,
//! against a library in a temporary folder (`QUIET_MD_HOME`).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use fdl_core::model::{Document, RichText};
use fdl_core::store::Store;
use serde_json::{Value, json};

struct App { child: Child, input: ChildStdin, output: BufReader<ChildStdout>, origin: String, token: String, lib: PathBuf, n: u64 }

impl Drop for App {
    fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); let _ = std::fs::remove_dir_all(&self.lib); }
}

impl App {
    fn start(name: &str) -> App {
        let lib = std::env::temp_dir().join(format!("quiet-panel-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let mut store = Store::open_at(lib.clone()).unwrap();
        let blocks = fdl_core::paste::markdown_to_blocks("# Goals\nShip the panel.", fdl_core::paste::Off { file: true, ..Default::default() });
        store.create_from(&Document { title: RichText::plain("Plan"), blocks, ..Default::default() }).unwrap();
        drop(store);
        let web = lib.join("web-build");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(web.join("quiet_md.js"), "export default 1").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_quiet")).env("QUIET_NO_TELEMETRY", "1").env("QUIET_MD_HOME", &lib).env_remove("QUIET_MD_FOLDERS").env("QUIET_MD_OPEN_LOG", lib.join("open.log"))
            .args(["mcp", "--app", "--web"]).arg(&web).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (input, output) = (child.stdin.take().unwrap(), BufReader::new(child.stdout.take().unwrap()));
        let mut app = App { child, input, output, origin: String::new(), token: String::new(), lib, n: 0 };
        let page = app.rpc("resources/read", json!({ "uri": "ui://quiet/panel" }));
        let c = &page["result"]["contents"][0];
        app.origin = c["_meta"]["ui"]["csp"]["connectDomains"][0].as_str().unwrap().to_string();
        let html = c["text"].as_str().unwrap();
        assert!(html.contains(&app.origin) && !html.contains("{{TOKEN}}"), "{html}");
        // The token: the one 32-hex-digit word in the page.
        app.token = html.split(|c: char| !c.is_ascii_hexdigit()).find(|w| w.len() == 32).expect("a token in the page").to_string();
        app
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.n += 1;
        writeln!(self.input, "{}", json!({ "jsonrpc": "2.0", "id": self.n, "method": method, "params": params })).unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    /// The library as the panel names it (`virt_of`: as is on unix, `/C:/…` on Windows).
    fn top(&self) -> String { let s = self.lib.display().to_string(); if cfg!(windows) { format!("/{}", s.replace('\\', "/")) } else { s } }
    fn v(&self, rel: &str) -> String { format!("{}/{rel}", self.top()) }
}

struct Res { status: u16, headers: HashMap<String, String>, body: Vec<u8> }

/// One request on its own connection; `q` with `t=` added (when `token`).
fn http(app: &App, method: &str, route: &str, q: &[(&str, &str)], origin: Option<&str>, body: &[u8], token: bool) -> Res {
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let mut qs: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
    if token { qs.push(format!("t={}", app.token)); }
    let addr = app.origin.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(addr).unwrap();
    let mut head = format!("{method} {route}?{} HTTP/1.1\r\nhost: {addr}\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n", qs.join("&"), body.len());
    if let Some(o) = origin { head += &format!("origin: {o}\r\n"); }
    s.write_all(format!("{head}\r\n").as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut all = vec![];
    s.read_to_end(&mut all).unwrap();
    let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let text = String::from_utf8_lossy(&all[..split]).to_string();
    let mut lines = text.lines();
    let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    Res { status, headers, body: all[split + 4..].to_vec() }
}

fn get(app: &App, route: &str, q: &[(&str, &str)]) -> Res { http(app, "GET", route, q, None, b"", true) }
fn post(app: &App, route: &str, q: &[(&str, &str)], body: &[u8]) -> Res { http(app, "POST", route, q, None, body, true) }

#[derive(Debug)]
struct Rec { kind: u8, path: String, token: String, size: u64, bytes: Vec<u8> }

fn records(mut b: &[u8]) -> Vec<Rec> {
    let mut out = vec![];
    let take = |b: &mut &[u8], n: usize| { let (a, r) = b.split_at(n); *b = r; a.to_vec() };
    while !b.is_empty() {
        let kind = take(&mut b, 1)[0];
        let n = u32::from_le_bytes(take(&mut b, 4).try_into().unwrap()) as usize;
        let path = String::from_utf8(take(&mut b, n)).unwrap();
        let n = u32::from_le_bytes(take(&mut b, 4).try_into().unwrap()) as usize;
        let token = String::from_utf8(take(&mut b, n)).unwrap();
        let size = u64::from_le_bytes(take(&mut b, 8).try_into().unwrap());
        let _mtime = u64::from_le_bytes(take(&mut b, 8).try_into().unwrap());
        let bytes = if kind == 1 { take(&mut b, size as usize) } else { vec![] };
        out.push(Rec { kind, path, token, size, bytes });
    }
    out
}

fn boot(app: &App) -> (String, u64, Value) {
    let r = get(app, "/boot", &[]);
    assert_eq!(r.status, 200);
    let v: Value = serde_json::from_slice(&r.body).unwrap();
    (v["client"].as_str().unwrap().to_string(), v["cursor"].as_u64().unwrap(), v)
}

#[test]
fn serves_the_panel_over_mcp() {
    let mut app = App::start("mcp");
    let init = app.rpc("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {} }));
    assert_eq!(init["result"]["capabilities"]["extensions"]["openai/mentions"]["searchTool"], "search_notes", "{init}");
    assert!(init["result"]["capabilities"]["resources"].is_object());
    let tools = app.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["quiet", "quiet_run", "open_quiet", "open_in_quiet", "search_notes"]);
    assert_eq!(tools["result"]["tools"][2]["_meta"]["openai/ui"]["entrypoints"][0]["type"], "thread");
    let listed = app.rpc("resources/list", json!({}));
    assert_eq!(listed["result"]["resources"][0]["mimeType"], "text/html;profile=mcp-app");
    let page = app.rpc("resources/read", json!({ "uri": "ui://quiet/panel" }));
    assert_eq!(page["result"]["contents"][0]["_meta"]["openai/ui"]["preferredDisplayMode"], "fullscreen");
    // open_quiet tells the next boot what to show.
    let opened = app.rpc("tools/call", json!({ "name": "open_quiet", "arguments": { "path": "Plan" } }));
    assert_eq!(opened["result"]["structuredContent"]["path"], "Plan");
    assert_eq!(boot(&app).2["open"], "Plan");
    let found = app.rpc("tools/call", json!({ "name": "search_notes", "arguments": { "query": "ship panel" } }));
    let item = &found["result"]["structuredContent"]["items"][0];
    assert_eq!((item["type"].as_str(), item["name"].as_str()), (Some("resource_link"), Some("Plan")), "{found}");
    let uri = item["uri"].as_str().unwrap().to_string();
    assert!(uri.starts_with("quiet://doc/"));
    let doc = app.rpc("resources/read", json!({ "uri": uri }));
    assert!(doc["result"]["contents"][0]["text"].as_str().unwrap().contains("Ship the panel."), "{doc}");
    assert!(app.rpc("tools/call", json!({ "name": "search_notes", "arguments": { "query": "" } }))["result"]["structuredContent"]["items"][0]["name"] == "Plan");
    // open_in_quiet hands a quietmd:// link over (here: to the log).
    let shown = app.rpc("tools/call", json!({ "name": "open_in_quiet", "arguments": { "path": "Plan" } }));
    assert_eq!(shown["result"]["isError"], false, "{shown}");
    assert!(std::fs::read_to_string(app.lib.join("open.log")).unwrap().starts_with("quietmd://"));
    // The app's tools through HTTP too.
    let r = post(&app, "/tool", &[("name", "search_notes")], br#"{"query":"goals"}"#);
    assert_eq!(r.status, 200);
    assert!(serde_json::from_slice::<Value>(&r.body).unwrap()["structuredContent"]["items"][0]["uri"].as_str().unwrap().starts_with("quiet://doc/"));
}

#[test]
fn guards_every_route() {
    let app = App::start("guards");
    let ping = http(&app, "GET", "/ping", &[], None, b"", false);
    assert_eq!((ping.status, ping.body.as_slice()), (200, b"pong".as_slice()));
    assert_eq!(http(&app, "GET", "/web/quiet_md.js", &[], None, b"", false).headers["content-type"], "text/javascript");
    assert_eq!(http(&app, "GET", "/web/../Plan.xml", &[], None, b"", false).status, 403);
    assert_eq!(http(&app, "GET", "/boot", &[], None, b"", false).status, 403, "no token");
    assert_eq!(http(&app, "GET", "/boot", &[("t", "0123")], None, b"", false).status, 403, "a wrong token");
    assert_eq!(http(&app, "GET", "/boot", &[], Some("https://evil.example"), b"", true).status, 403);
    assert_eq!(http(&app, "GET", "/boot", &[], Some("https://x.oaiusercontent.com.evil.example"), b"", true).status, 403);
    let ok = http(&app, "GET", "/boot", &[], Some("https://abc123.oaiusercontent.com"), b"", true);
    assert_eq!((ok.status, ok.headers["access-control-allow-origin"].as_str()), (200, "https://abc123.oaiusercontent.com"));
    assert!(ok.headers["access-control-expose-headers"].contains("x-token"));
    assert_eq!(http(&app, "OPTIONS", "/fs/put", &[], Some(&app.origin), b"", false).status, 204);
    let (c, _, b) = boot(&app);
    assert_eq!(b["platform"], std::env::consts::OS);
    assert_eq!(b["tops"][0]["path"], app.top());
    assert!(b["mounts"].as_array().unwrap().iter().any(|m| m["path"] == "/quiet-settings" && m["mode"] == "ro"));
    let dots = app.v("../outside.txt");
    assert_eq!(post(&app, "/fs/put", &[("c", &c), ("p", &dots), ("base", "-")], b"x").status, 403);
    assert_eq!(get(&app, "/fs/read", &[("p", "/etc/hosts")]).status, 403);
    assert_eq!(post(&app, "/fs/put", &[("c", &c), ("p", "/quiet-settings/x.json"), ("base", "-")], b"{}").status, 403, "settings are read-only");
    assert!(!app.lib.parent().unwrap().join("outside.txt").exists());
}

#[test]
fn mirrors_and_writes_files() {
    let app = App::start("files");
    let (c, _, _) = boot(&app);
    let snap = get(&app, "/snapshot", &[]);
    assert!(snap.headers.contains_key("x-cursor"));
    let recs = records(&snap.body);
    let top = recs.iter().position(|r| r.path == app.top()).unwrap();
    assert_eq!(recs[top].kind, 0);
    let plan = recs.iter().position(|r| r.path == app.v("Plan.xml")).unwrap();
    assert!(top < plan, "parents first");
    assert_eq!((recs[plan].kind, &recs[plan].bytes), (1, &std::fs::read(app.lib.join("Plan.xml")).unwrap()));
    assert!(!recs[plan].token.is_empty());
    assert!(recs.iter().any(|r| r.path.starts_with("/quiet-settings")));
    // put: new (base -), then a stale base is refused with the token now.
    let p = app.v("a.txt");
    let r = post(&app, "/fs/put", &[("c", &c), ("p", &p), ("base", "-")], b"one");
    assert_eq!(r.status, 200);
    let t1 = r.headers["x-token"].clone();
    let r = post(&app, "/fs/put", &[("c", &c), ("p", &p), ("base", "-")], b"two");
    assert_eq!((r.status, r.headers["x-token"].as_str()), (409, t1.as_str()));
    let r = post(&app, "/fs/put", &[("c", &c), ("p", &p), ("base", &t1)], b"three");
    assert_eq!(r.status, 200);
    assert_eq!(std::fs::read_to_string(app.lib.join("a.txt")).unwrap(), "three");
    let t2 = r.headers["x-token"].clone();
    assert_eq!(get(&app, "/fs/read", &[("p", &p)]).body, b"three");
    // Saved as the desktop saves: a temporary file renamed over the real one.
    let tmp = app.v(".a.txt.tmp");
    assert_eq!(post(&app, "/fs/put", &[("c", &c), ("p", &tmp), ("base", "-")], b"four").status, 200);
    assert_eq!(post(&app, "/fs/rename", &[("c", &c), ("from", &tmp), ("to", &p), ("base", "1-1")], b"").status, 409);
    let r = post(&app, "/fs/rename", &[("c", &c), ("from", &tmp), ("to", &p), ("base", &t2)], b"");
    assert_eq!(r.status, 200);
    assert!(!app.lib.join(".a.txt.tmp").exists());
    assert_eq!(std::fs::read_to_string(app.lib.join("a.txt")).unwrap(), "four");
    // Folders: made, renamed unchecked, removed with what is in them.
    assert_eq!(post(&app, "/fs/mkdir", &[("c", &c), ("p", &app.v("D"))], b"").status, 200);
    assert_eq!(post(&app, "/fs/put", &[("c", &c), ("p", &app.v("D/x.md")), ("base", "-")], b"# x").status, 200);
    assert_eq!(post(&app, "/fs/rename", &[("c", &c), ("from", &app.v("D")), ("to", &app.v("E")), ("base", "*")], b"").status, 200);
    assert!(app.lib.join("E/x.md").exists());
    assert_ne!(post(&app, "/fs/rmdir", &[("c", &c), ("p", &app.v("E")), ("all", "0")], b"").status, 200, "not empty");
    assert_eq!(post(&app, "/fs/rmdir", &[("c", &c), ("p", &app.v("E")), ("all", "1")], b"").status, 200);
    assert!(!app.lib.join("E").exists());
    let tok = r.headers["x-token"].clone();
    assert_eq!(post(&app, "/fs/remove", &[("c", &c), ("p", &p), ("base", "-")], b"").status, 409);
    assert_eq!(post(&app, "/fs/remove", &[("c", &c), ("p", &p), ("base", &tok)], b"").status, 200);
    assert!(!app.lib.join("a.txt").exists());
}

#[test]
fn long_polls_changes_but_not_ones_own() {
    let app = App::start("changes");
    let (a, since, _) = boot(&app);
    let (b, _, _) = boot(&app);
    assert_eq!(post(&app, "/fs/put", &[("c", &a), ("p", &app.v("own.txt")), ("base", "-")], b"mine").status, 200);
    // Written by someone else, seen by the next look (within a second).
    std::fs::write(app.lib.join("ext.txt"), "theirs").unwrap();
    let r = get(&app, "/changes", &[("c", &a), ("since", &since.to_string())]);
    let recs = records(&r.body);
    let ext = recs.iter().find(|r| r.path == app.v("ext.txt")).unwrap_or_else(|| panic!("{recs:?}"));
    assert_eq!((ext.kind, ext.bytes.as_slice()), (1, b"theirs".as_slice()));
    assert!(!recs.iter().any(|r| r.path == app.v("own.txt")), "not echoed to its writer: {recs:?}");
    let cursor: u64 = r.headers["x-cursor"].parse().unwrap();
    assert!(cursor > since);
    let theirs = records(&get(&app, "/changes", &[("c", &b), ("since", &since.to_string())]).body);
    assert!(theirs.iter().any(|r| r.path == app.v("own.txt")), "another client sees it");
    // Removed on disk: a removal.
    std::fs::remove_file(app.lib.join("ext.txt")).unwrap();
    let recs = records(&get(&app, "/changes", &[("c", &a), ("since", &cursor.to_string())]).body);
    assert!(recs.iter().any(|r| r.path == app.v("ext.txt") && r.kind == 3 && r.size == 0), "{recs:?}");
    // Its own new file moved the folder's time too: not news to it either.
    std::fs::create_dir(app.lib.join("sub")).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    let cursor: u64 = get(&app, "/snapshot", &[]).headers["x-cursor"].parse().unwrap();
    assert_eq!(post(&app, "/fs/put", &[("c", &a), ("p", &app.v("own2.txt")), ("base", "-")], b"mine").status, 200);
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(app.lib.join("sub/ext2.txt"), "theirs").unwrap();
    let recs = records(&get(&app, "/changes", &[("c", &a), ("since", &cursor.to_string())]).body);
    let mut paths: Vec<&str> = recs.iter().map(|r| r.path.as_str()).collect();
    // NTFS doesn't always show a new file in its folder's time by the next look (CI): there the folder's own record may not come.
    if cfg!(windows) { paths.retain(|p| *p != app.v("sub")) }
    let want = if cfg!(windows) { vec![app.v("sub/ext2.txt")] } else { vec![app.v("sub"), app.v("sub/ext2.txt")] };
    assert_eq!(paths, want, "{recs:?}");
}

#[test]
fn locks_the_real_lock_file() {
    let app = std::sync::Arc::new(App::start("lock"));
    let (a, since, _) = boot(&app);
    let (b, _, _) = boot(&app);
    // The server runs with QUIET_MD_HOME: its local data is that home's temporary one (`local_data_dir` there).
    let home = app.lib.canonicalize().unwrap_or_else(|_| app.lib.clone());
    let local = std::env::temp_dir().join("quiet-md-local").join("homes").join(fdl_core::store::library_key(&home));
    let real = local.join("locks").join(format!("panel-test-{}.lock", std::process::id()));
    let p = format!("/tmp/quiet-md/locks/{}", real.file_name().unwrap().to_string_lossy());
    std::fs::write(app.lib.join("before.txt"), "x").unwrap();
    let r = post(&app, "/fs/lock", &[("c", &a), ("p", &p), ("since", &since.to_string())], b"");
    assert_eq!(r.status, 200);
    assert!(records(&r.body).iter().any(|r| r.path == app.v("before.txt")), "the lock looks at the disk first");
    // The desktop and the CLI lock the same file: they wait meanwhile.
    let f = std::fs::OpenOptions::new().write(true).open(&real).unwrap();
    assert!(matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
    let (app2, p2) = (app.clone(), p.clone());
    let t0 = Instant::now();
    let other = std::thread::spawn(move || post(&app2, "/fs/lock", &[("c", &b), ("p", &p2), ("since", "0")], b"").status);
    std::thread::sleep(Duration::from_millis(600));
    assert!(!other.is_finished(), "another client waits");
    assert_eq!(post(&app, "/fs/unlock", &[("c", &a), ("p", &p)], b"").status, 200);
    assert_eq!(other.join().unwrap(), 200);
    assert!(t0.elapsed() >= Duration::from_millis(600));
    assert!(matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)), "b holds it now");
    drop(f);
    let _ = std::fs::remove_file(Path::new(&real));
}

/// 数据表 (`/table/*`): the web build has no SQLite, so the server reads and writes the real file with the
/// desktop's code; a write is a client's like any other (its record back, the others told), and a save
/// made over a stamp the file no longer has is refused.
#[test]
fn reads_and_writes_tables() {
    use fdl_core::table::{Dirty, Doc, Op, Value, sample, sqlite, wire};
    let app = App::start("tables");
    let (a, since, _) = boot(&app);
    let (b, _, _) = boot(&app);
    let real = app.lib.join("书单.sqlite");
    sqlite::create(&real, &sample::demo(fdl_core::table::field::now())).unwrap();
    let p = app.v("书单.sqlite");
    // read: the base as the file holds it, its stamp, its kind
    let r = post(&app, "/table/load", &[("c", &a), ("p", &p)], b"");
    assert_eq!(r.status, 200);
    let (base, _) = wire::decode(&r.body).unwrap();
    assert_eq!(Doc::new(base.clone()).base, Doc::new(sqlite::load(&real).unwrap()).base);
    let stamp = String::from_utf8(post(&app, "/table/stamp", &[("c", &a), ("p", &p)], b"").body).unwrap();
    assert_eq!(stamp, sqlite::stamp(&real).unwrap().to_string());
    assert_eq!(post(&app, "/table/is", &[("c", &a), ("p", &p)], b"").body, b"1");
    assert_eq!(post(&app, "/table/is", &[("c", &a), ("p", &app.v("Plan.xml"))], b"").body, b"0");
    assert_eq!(post(&app, "/table/load", &[("c", &a), ("p", &app.v("没有.sqlite"))], b"").status, 404);
    assert_eq!(post(&app, "/table/load", &[("c", &a), ("p", "/etc/x.sqlite")], b"").status, 403);
    assert_eq!(get(&app, "/table/save", &[("c", &a), ("p", &p)]).status, 405);
    // save over the stamp read: written, the file's record back, the new stamp
    let mut doc = Doc::new(base);
    let (t, rec, f) = { let t = &doc.base.tables[0]; (t.id, t.records[0].id, t.fields[0].id) };
    doc.run_in(t, vec![Op::SetCells(vec![(rec, f, Value::Text("三体".into()))])]);
    let r = post(&app, "/table/save", &[("c", &a), ("p", &p), ("base", &stamp)], &wire::encode(&doc.base, &doc.dirty));
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let now = sqlite::load(&real).unwrap();
    assert_eq!(now.tables[0].record(rec).unwrap().get(f), &Value::Text("三体".into()));
    assert_eq!(r.headers["x-stamp"], sqlite::stamp(&real).unwrap().to_string());
    let recs = records(&r.body);
    assert_eq!((recs.len(), recs[0].kind, recs[0].path.as_str()), (1, 2, p.as_str()), "{recs:?}");
    // the other client hears of it; the writer doesn't
    let theirs = records(&get(&app, "/changes", &[("c", &b), ("since", &since.to_string())]).body);
    assert!(theirs.iter().any(|r| r.path == p), "{theirs:?}");
    let mine = records(&get(&app, "/changes", &[("c", &a), ("since", &since.to_string())]).body);
    assert!(!mine.iter().any(|r| r.path == p), "{mine:?}");
    // a stale stamp: 409 with the stamp now, the file untouched; `*` writes row by row
    doc.dirty = Dirty::default();
    doc.run_in(t, vec![Op::SetCells(vec![(rec, f, Value::Text("球状闪电".into()))])]);
    let body = wire::encode(&doc.base, &doc.dirty);
    let r = post(&app, "/table/save", &[("c", &a), ("p", &p), ("base", &stamp)], &body);
    assert_eq!((r.status, r.headers["x-token"].clone()), (409, sqlite::stamp(&real).unwrap().to_string()));
    assert_eq!(sqlite::load(&real).unwrap().tables[0].record(rec).unwrap().get(f), &Value::Text("三体".into()));
    assert_eq!(post(&app, "/table/save", &[("c", &a), ("p", &p), ("base", "*")], &body).status, 200);
    assert_eq!(sqlite::load(&real).unwrap().tables[0].record(rec).unwrap().get(f), &Value::Text("球状闪电".into()));
    // create: a new file (not over one), the text of all cells
    let p2 = app.v(".assets/新表.sqlite");
    let blank = wire::encode(&fdl_core::table::sample::demo(0), &Dirty::default());
    let r = post(&app, "/table/create", &[("c", &a), ("p", &p2)], &blank);
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    assert!(sqlite::is_table_file(&app.lib.join(".assets/新表.sqlite")));
    assert_ne!(post(&app, "/table/create", &[("c", &a), ("p", &p2)], &blank).status, 200, "never over a file");
    assert!(String::from_utf8(post(&app, "/table/text", &[("c", &a), ("p", &p)], b"").body).unwrap().contains("球状闪电"));
    // replace: cells' text, counted
    let r = post(&app, "/table/replace", &[("c", &a), ("p", &p), ("from", "球状闪电"), ("to", "流浪地球")], b"");
    assert_eq!((r.status, r.headers["x-result"].as_str()), (200, "1"));
    assert_eq!(sqlite::load(&real).unwrap().tables[0].record(rec).unwrap().get(f), &Value::Text("流浪地球".into()));
    // notes: the 笔记 cells' paths, then the new ones for some
    let hrefs: Vec<String> = serde_json::from_slice(&post(&app, "/table/notes", &[("c", &a), ("p", &p)], b"").body).unwrap();
    let r = post(&app, "/table/rewrite", &[("c", &a), ("p", &p)], &serde_json::to_vec(&json!({})).unwrap());
    assert_eq!((r.status, r.headers["x-result"].as_str()), (200, "0"));
    if let Some(h) = hrefs.first() {
        let r = post(&app, "/table/rewrite", &[("c", &a), ("p", &p)], &serde_json::to_vec(&json!({ h: "别处/笔记.xml" })).unwrap());
        assert_eq!(r.status, 200);
        assert!(r.headers["x-result"].parse::<usize>().unwrap() >= 1);
    }
    assert_eq!(post(&app, "/table/save", &[("c", &a), ("p", "/quiet-settings/x.sqlite"), ("base", "*")], &body).status, 403, "read-only mount");
}
