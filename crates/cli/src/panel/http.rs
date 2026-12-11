//! The panel's HTTP server on 127.0.0.1 (integrations/codex/PANEL.md, "HTTP"): std only, one thread
//! per connection, keep-alive. Every route but `/web/*` and `/ping` needs the token; a request
//! from a page must come from an allowed origin, which the answer then names.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::Panel;
use super::mirror::Fail;

const MAX_BODY: usize = 1 << 30;

struct Req { method: String, path: String, query: Vec<(String, String)>, origin: Option<String>, body: Vec<u8>, close: bool, acr_headers: Option<String> }

impl Req {
    fn q(&self, k: &str) -> Option<&str> { self.query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()) }
}

pub struct Reply { status: u16, ctype: &'static str, headers: Vec<(&'static str, String)>, body: Vec<u8> }

fn reply(status: u16, body: impl Into<Vec<u8>>) -> Reply { Reply { status, ctype: "text/plain; charset=utf-8", headers: vec![], body: body.into() } }
fn bytes(body: Vec<u8>, cursor: u64) -> Reply { Reply { status: 200, ctype: "application/octet-stream", headers: vec![("x-cursor", cursor.to_string())], body } }
fn json_reply(v: &Value) -> Reply { Reply { status: 200, ctype: "application/json", headers: vec![], body: v.to_string().into_bytes() } }

fn failed(f: Fail) -> Reply {
    match f {
        Fail::Forbidden => reply(403, "outside the mounts"),
        Fail::NotFound => reply(404, "not found"),
        Fail::Conflict(now) => { let mut r = reply(409, "changed on disk"); r.headers.push(("x-token", now)); r }
        Fail::Bad(why) => reply(400, why),
        Fail::Io(e) => reply(500, e),
    }
}

/// `%xx` decoded (`+` is a plus: the panel encodes with encodeURIComponent).
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && let Some(v) = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) { out.push(v); i += 3; continue; }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether a page at `origin` may call: an MCP Apps host's sandbox (Codex's `https://*.oaiusercontent.com`,
/// Claude's `https://*.claudemcpcontent.com`), this server, `QUIET_PANEL_ORIGINS`.
pub fn allowed(origin: &str, own: &str) -> bool {
    let sandbox = origin.strip_prefix("https://").is_some_and(|h| !h.contains(['/', '@', ':'])
        && [".oaiusercontent.com", ".claudemcpcontent.com"].iter().any(|d| h.ends_with(d) && h.len() > d.len()));
    sandbox || origin == own || std::env::var("QUIET_PANEL_ORIGINS").is_ok_and(|l| l.split(',').any(|o| { let o = o.trim(); !o.is_empty() && o == origin }))
}

pub fn serve(listener: TcpListener, panel: Arc<Panel>) {
    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        let panel = panel.clone();
        std::thread::spawn(move || { let _ = connection(conn, &panel); });
    }
}

fn read_req(r: &mut BufReader<TcpStream>) -> std::io::Result<Option<Req>> {
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 { return Ok(None); }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("/").to_string());
    let http10 = parts.next() == Some("HTTP/1.0");
    let (mut len, mut origin, mut close, mut acr_headers, mut size) = (0usize, None, http10, None, 0usize);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 { return Ok(None); }
        size += h.len();
        if size > 64 * 1024 { return Err(std::io::Error::other("headers too long")); }
        let h = h.trim_end();
        if h.is_empty() { break; }
        let Some((k, v)) = h.split_once(':') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.parse().map_err(|_| std::io::Error::other("bad length"))?,
            "origin" => origin = Some(v.to_string()),
            "connection" => close = v.eq_ignore_ascii_case("close") || (http10 && !v.eq_ignore_ascii_case("keep-alive")),
            "access-control-request-headers" => acr_headers = Some(v.to_string()),
            _ => {}
        }
    }
    if len > MAX_BODY { return Err(std::io::Error::other("body too big")); }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    let (path, qs) = target.split_once('?').unwrap_or((&target, ""));
    let query = qs.split('&').filter(|s| !s.is_empty()).map(|kv| { let (k, v) = kv.split_once('=').unwrap_or((kv, "")); (decode(k), decode(v)) }).collect();
    Ok(Some(Req { method, path: decode(path), query, origin, body, close, acr_headers }))
}

fn connection(conn: TcpStream, panel: &Panel) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(120)))?;
    let mut w = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    let trace = std::env::var_os("QUIET_PANEL_TRACE").is_some();
    while let Some(req) = read_req(&mut r)? {
        let t = std::time::Instant::now();
        let ok_origin = req.origin.as_deref().is_none_or(|o| allowed(o, &panel.origin));
        let mut rep = if !ok_origin { reply(403, "origin not allowed") }
            else if req.method == "OPTIONS" { let mut r = reply(204, ""); r.headers.push(("access-control-allow-methods", "GET, POST, OPTIONS".into())); r.headers.push(("access-control-allow-headers", req.acr_headers.clone().unwrap_or_else(|| "content-type".into()))); r.headers.push(("access-control-allow-private-network", "true".into())); r.headers.push(("access-control-max-age", "600".into())); r }
            else { route(panel, &req) };
        if ok_origin && let Some(o) = &req.origin { rep.headers.push(("access-control-allow-origin", o.clone())); rep.headers.push(("vary", "Origin".into())); }
        rep.headers.push(("access-control-expose-headers", "x-cursor, x-token, x-result, x-stamp".into()));
        rep.headers.push(("cross-origin-resource-policy", "cross-origin".into()));
        let mut head = format!("HTTP/1.1 {} {}\r\ncontent-type: {}\r\ncontent-length: {}\r\ncache-control: no-store\r\n", rep.status, status_text(rep.status), rep.ctype, rep.body.len());
        for (k, v) in &rep.headers { head += &format!("{k}: {v}\r\n"); }
        if req.close { head += "connection: close\r\n"; }
        head += "\r\n";
        w.write_all(head.as_bytes())?;
        w.write_all(&rep.body)?;
        w.flush()?;
        // `QUIET_PANEL_TRACE=1`: each request, its answer and how long it took, on stderr.
        if trace { eprintln!("[panel] {} {} {} {} B {:.1} ms", req.method, req.path, rep.status, rep.body.len(), t.elapsed().as_secs_f64() * 1e3); }
        if req.close { break; }
    }
    Ok(())
}

fn status_text(s: u16) -> &'static str {
    match s { 200 => "OK", 204 => "No Content", 400 => "Bad Request", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed", 409 => "Conflict", 423 => "Locked", _ => "Internal Server Error" }
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("js" | "mjs") => "text/javascript", Some("wasm") => "application/wasm", Some("html") => "text/html; charset=utf-8", Some("css") => "text/css",
        Some("json") => "application/json", Some("ttf") => "font/ttf", Some("otf") => "font/otf", Some("woff2") => "font/woff2", Some("woff") => "font/woff",
        Some("png") => "image/png", Some("jpg" | "jpeg") => "image/jpeg", Some("svg") => "image/svg+xml", Some("webp") => "image/webp", _ => "application/octet-stream",
    }
}

fn route(panel: &Panel, req: &Req) -> Reply {
    let p = req.path.as_str();
    if p == "/ping" { return reply(200, "pong"); }
    if let Some(rest) = p.strip_prefix("/web/") {
        // not here yet: the page waits for it (`/web-status`) rather than this request
        let dir = match panel.web.clone().or_else(super::web::ready) { Some(d) => d, None => { super::web::start(); return reply(503, "the web build is being fetched: /web-status") } };
        if rest.split(['/', '\\']).any(|s| s == ".." || s.is_empty() || s.contains(':')) { return reply(403, "no"); }
        return match std::fs::read(dir.join(rest)) { Ok(b) => Reply { status: 200, ctype: content_type(rest), headers: vec![], body: b }, Err(_) => reply(404, "not found") };
    }
    if req.q("t") != Some(panel.token.as_str()) { return reply(403, "token"); }
    let m = &panel.mirror;
    let c = req.q("c").unwrap_or("");
    let need = |k: &str| req.q(k).ok_or_else(|| Fail::Bad(format!("{k}: missing")));
    let since = req.q("since").and_then(|n| n.parse().ok()).unwrap_or(0);
    let r: Result<Reply, Fail> = (|| Ok(match p {
        "/boot" => json_reply(&panel.boot()),
        // the web build being fetched (web.rs): how far it has got; `/web-retry` after a failure
        "/web-status" => json_reply(&if panel.web.is_some() { json!({ "state": "ready" }) } else { super::web::status() }),
        "/web-retry" => { super::web::start(); json_reply(&super::web::status()) }
        "/snapshot" => { let (b, n) = m.snapshot(); bytes(b, n) }
        "/changes" => { let (b, n) = m.changes(c, since, Duration::from_secs(25)); bytes(b, n) }
        "/fs/read" => Reply { status: 200, ctype: "application/octet-stream", headers: vec![], body: m.read(need("p")?)? },
        _ if p.starts_with("/table/") => table(m, c, p, req, need("p")?)?,
        _ if req.method != "POST" => reply(405, "POST"),
        "/fs/put" => { let t = m.put(c, need("p")?, req.q("base"), &req.body)?; let mut r = reply(200, ""); r.headers.push(("x-token", t)); r }
        "/fs/mkdir" => { m.mkdir(c, need("p")?)?; reply(200, "") }
        "/fs/remove" => { m.remove(c, need("p")?, req.q("base"))?; reply(200, "") }
        "/fs/rmdir" => { m.rmdir(c, need("p")?, req.q("all") == Some("1"))?; reply(200, "") }
        "/fs/rename" => { let t = m.rename(c, need("from")?, need("to")?, req.q("base"))?; let mut r = reply(200, ""); r.headers.push(("x-token", t)); r }
        "/fs/lock" => match m.lock(c, need("p")?, since, Duration::from_secs(15))? { Some((b, n)) => bytes(b, n), None => reply(423, "locked elsewhere") },
        "/fs/unlock" => { m.unlock(c, need("p")?); reply(200, "") }
        "/tool" => {
            let args: Value = if req.body.is_empty() { json!({}) } else { serde_json::from_slice(&req.body).map_err(|e| Fail::Bad(format!("arguments: {e}")))? };
            match panel.call(need("name")?, &args) { Some(v) => json_reply(&v), None => reply(404, "no such tool") }
        }
        _ => reply(404, "not found"),
    }))();
    r.unwrap_or_else(failed)
}

/// `/table/*` (PANEL.md, "数据表"): the web build has no SQLite, so a 数据表 is read and written here,
/// on the real file, with the desktop's own code. A change is a client's like any other (`Mirror::change`):
/// it answers the file's record (the client keeps its token) with `x-result` (a count) and `x-stamp`.
fn table(m: &super::mirror::Mirror, c: &str, route: &str, req: &Req, p: &str) -> Result<Reply, Fail> {
    use fdl_core::table::{sqlite, wire};
    let failed = |e: anyhow::Error| Fail::Io(format!("{e:#}"));
    let stamp = |real: &std::path::Path| sqlite::stamp(real).map_or_else(|| "-".to_string(), |s| s.to_string());
    let read = |real: &std::path::Path| if real.is_file() { Ok(()) } else { Err(Fail::NotFound) };
    let done = |(n, rec): (usize, Vec<u8>), real: std::path::PathBuf| Reply { status: 200, ctype: "application/octet-stream", headers: vec![("x-result", n.to_string()), ("x-stamp", stamp(&real))], body: rec };
    match route {
        "/table/load" => { let real = m.real(p)?; read(&real)?; let (base, dirty) = sqlite::load_marked(&real).map_err(failed)?; return Ok(Reply { status: 200, ctype: "application/json", headers: vec![], body: wire::encode(&base, &dirty) }) }
        "/table/stamp" => { let real = m.real(p)?; read(&real)?; return Ok(reply(200, stamp(&real))) }
        "/table/is" => { let real = m.real(p)?; return Ok(reply(200, if sqlite::is_table_file(&real) { "1" } else { "0" })) }
        "/table/text" => { let real = m.real(p)?; read(&real)?; return Ok(reply(200, sqlite::all_text(&real).map_err(failed)?)) }
        // the 笔记 cells' paths, for the client to map (`rewrite_notes`'s closure): nothing is written
        "/table/notes" => {
            let real = m.real(p)?;
            read(&real)?;
            let seen = std::cell::RefCell::new(std::collections::BTreeSet::new());
            sqlite::rewrite_notes(&real, |h| { seen.borrow_mut().insert(h.to_string()); None }).map_err(failed)?;
            return Ok(json_reply(&json!(seen.into_inner())))
        }
        _ if req.method != "POST" => return Ok(reply(405, "POST")),
        _ => {}
    }
    let real = m.real(p)?;
    Ok(match route {
        // over the stamp the client read (`base`; `*`: whatever is there, row by row as the desktop writes)
        "/table/save" => {
            let (base, dirty) = wire::decode(&req.body).map_err(|e| Fail::Bad(format!("{e:#}")))?;
            let seen = req.q("base").unwrap_or("*");
            done(m.change(c, p, |real| {
                if !real.is_file() { return Err(Fail::NotFound) }
                if seen != "*" && seen != stamp(real) { return Err(Fail::Conflict(stamp(real))) }
                sqlite::save(real, &base, &dirty).map(|_| 0).map_err(failed)
            })?, real)
        }
        "/table/create" => {
            let (base, _) = wire::decode(&req.body).map_err(|e| Fail::Bad(format!("{e:#}")))?;
            done(m.change(c, p, |real| sqlite::create(real, &base).map(|_| 0).map_err(failed))?, real)
        }
        "/table/rewrite" => {
            let map: std::collections::HashMap<String, String> = serde_json::from_slice(&req.body).map_err(|e| Fail::Bad(format!("map: {e}")))?;
            done(m.change(c, p, |real| { read(real)?; sqlite::rewrite_notes(real, |h| map.get(h).cloned()).map_err(failed) })?, real)
        }
        "/table/replace" => {
            let (from, to) = (req.q("from").ok_or_else(|| Fail::Bad("from: missing".into()))?, req.q("to").unwrap_or(""));
            done(m.change(c, p, |real| { read(real)?; sqlite::replace_text(real, from, to).map_err(failed) })?, real)
        }
        _ => reply(404, "not found"),
    })
}
