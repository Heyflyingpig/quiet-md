//! `quiet mcp --app`: Quiet itself in an agent's side panel (Codex's MCP App), integrations/codex/PANEL.md.
//! The MCP side adds the app's tools and `ui://` resource; an HTTP server on 127.0.0.1 (a random
//! port: one process per thread) serves the web build and is the panel's file system (`mirror`).

mod http;
mod mirror;
mod web;

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fdl_core::store::Store;
use fdl_core::top_folders::TopFolders;
use serde_json::{Value, json};

use crate::{Input, execute};

const URI: &str = "ui://quiet/panel";
const MIME: &str = "text/html;profile=mcp-app";
const DOC: &str = "quiet://doc/";
/// The page (written with the web build): `{{ORIGIN}}` and `{{TOKEN}}` filled in.
const PAGE: &str = include_str!("panel.html");

pub struct Panel {
    pub origin: String,
    token: String,
    web: Option<PathBuf>,
    mirror: Arc<mirror::Mirror>,
    /// (key, folder) of every top-level folder.
    tops: Vec<(String, PathBuf)>,
    /// The document `open_quiet` named last, for the next `/boot`.
    open: Mutex<Option<String>>,
    library: Vec<String>,
}

/// 122 random bits as hex, from the system's generator (uuid v4).
fn token() -> String { uuid::Uuid::new_v4().simple().to_string() }

/// Start the HTTP server and the rescans. `args`: `quiet mcp`'s; `library`: its `--library DIR` for every call.
pub fn start(args: &[String], library: &[String]) -> std::io::Result<Arc<Panel>> {
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    // Given, or beside the program (a Mac app's Resources, `web` next to quiet.exe or in an AppImage's tree; the
    // ~/.local/bin link followed); else fetched once per version (web.rs), started now so the panel finds it ready.
    let beside = std::env::current_exe().ok().map(|e| e.canonicalize().unwrap_or(e)).and_then(|e| {
        let d = e.parent()?.to_path_buf();
        [d.join("../Resources/web"), d.join("web"), d.join("../share/quiet/web")].into_iter().find(|w| web::whole(w))
    });
    let web = opt("--web").map(PathBuf::from).or_else(|| std::env::var_os("QUIET_WEB_DIR").map(PathBuf::from)).or(beside);
    if web.is_none() { web::start(); }
    // As `Session::open` finds them: `--library DIR` alone, else the app's list (`QUIET_MD_HOME`, `QUIET_MD_FOLDERS`).
    let tops: Vec<(String, PathBuf)> = match library.get(1) {
        Some(d) => vec![("library".into(), std::path::absolute(d).unwrap_or_else(|_| PathBuf::from(d)))],
        None => TopFolders::entries().0.into_iter().filter(|e| e.path.is_dir()).map(|e| (e.key, e.path)).collect(),
    };
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let origin = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let mirror = Arc::new(mirror::Mirror::new(&tops, fdl_core::store::local_data_dir(), Store::settings_dir()));
    let panel = Arc::new(Panel { origin, token: token(), web, mirror: mirror.clone(), tops, open: Mutex::new(None), library: library.to_vec() });
    let p = panel.clone();
    std::thread::spawn(move || http::serve(listener, p));
    let trace = std::env::var_os("QUIET_PANEL_TRACE").is_some();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let t = std::time::Instant::now();
        mirror.rescan();
        if trace { eprintln!("[panel] rescan {:.1} ms", t.elapsed().as_secs_f64() * 1e3); }
    });
    Ok(panel)
}

/// The panel's web build, fetched now if it isn't here (`quiet mcp --fetch-web`); `tick` sees how far it has got.
pub fn fetch_web(tick: &dyn Fn(&Value)) -> Result<PathBuf, String> { web::fetch(tick) }

/// A path for a `quiet://doc/` URI: `%`-encoded but for `/`.
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn text(t: impl Into<String>, data: Value, failed: bool) -> Value { json!({ "content": [{ "type": "text", "text": t.into() }], "structuredContent": data, "isError": failed }) }

impl Panel {
    fn boot(&self) -> Value {
        let tops: Vec<Value> = self.tops.iter().map(|(k, p)| json!({ "key": k, "path": mirror::virt_of(p), "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() })).collect();
        let mounts: Vec<Value> = self.mirror.mounts.iter().map(|m| json!({ "path": m.virt, "mode": if m.rw { "rw" } else { "ro" } })).collect();
        json!({ "client": uuid::Uuid::new_v4().simple().to_string()[..12], "cursor": self.mirror.cursor(), "tops": tops, "mounts": mounts, "local": "/tmp/quiet-md", "settings": "/quiet-settings",
            "open": *self.open.lock().unwrap_or_else(|e| e.into_inner()), "lang": Value::Null, "platform": std::env::consts::OS })
    }

    /// A `quiet` command line with `--json`: its parsed output, or the error's text.
    fn quiet(&self, args: &[&str]) -> Result<Value, String> {
        let mut raw = self.library.clone();
        raw.extend(args.iter().map(|s| s.to_string()));
        raw.push("--json".into());
        let mut out = String::new();
        match execute(raw, Input(Some(String::new())), &mut out) {
            Ok(()) => serde_json::from_str(out.trim()).map_err(|e| format!("{e}: {out}")),
            Err(e) => Err(e.text()),
        }
    }

    pub fn tools(&self) -> Vec<Value> {
        let s = |d: &str| json!({ "type": "string", "description": d });
        vec![
            json!({ "name": "open_quiet", "title": "Open Quiet", "description": "Open Quiet beside the conversation: the user's notes library, to read and edit. Give `path` (a document path or title, as `quiet` takes it) to show that document.",
                "inputSchema": { "type": "object", "properties": { "path": s("A document to show (optional)") } },
                "annotations": { "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
                "_meta": { "ui": { "resourceUri": URI }, "ui/resourceUri": URI, "openai/ui": { "entrypoints": [{ "type": "thread" }, { "type": "global" }] } } }),
            json!({ "name": "open_in_quiet", "title": "Open in Quiet", "description": "Show a document (optionally at a block, DOC#REF) or a folder in the Quiet desktop app. It only navigates.",
                "inputSchema": { "type": "object", "properties": { "path": s("Document path, DOC#REF, or a folder"), "folder": { "type": "boolean" } }, "required": ["path"] },
                "annotations": { "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
                "_meta": { "ui": { "resourceUri": URI, "visibility": ["model", "app"] }, "ui/resourceUri": URI } }),
            json!({ "name": "search_notes", "title": "Search notes", "description": "Documents in the Quiet library holding these words, best first, as links (quiet://doc/PATH, readable as Markdown).",
                "inputSchema": { "type": "object", "properties": { "query": s("Words to find (empty: recent documents)") }, "required": ["query"] },
                "annotations": { "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
                "_meta": { "ui": { "resourceUri": URI, "visibility": ["model", "app"] }, "ui/resourceUri": URI } }),
        ]
    }

    /// A panel tool's MCP result; None for a tool that isn't one.
    pub fn call(&self, name: &str, args: &Value) -> Option<Value> {
        let path = args.get("path").and_then(Value::as_str).filter(|s| !s.is_empty());
        Some(match name {
            "open_quiet" => {
                *self.open.lock().unwrap_or_else(|e| e.into_inner()) = path.map(str::to_string);
                text(path.map_or("Quiet opened.".into(), |p| format!("Quiet opened at {p}.")), json!({ "path": path }), false)
            }
            "open_in_quiet" => {
                let Some(p) = path else { return Some(text("path: a document or folder", json!({}), true)) };
                let r = if args.get("folder").and_then(Value::as_bool) == Some(true) { self.quiet(&["open", "--folder", p]) } else { self.quiet(&["open", p]) };
                match r { Ok(v) => text(format!("Opened {p} in Quiet."), v, false), Err(e) => text(e, json!({}), true) }
            }
            "search_notes" => match self.search(args.get("query").and_then(Value::as_str).unwrap_or("")) {
                Ok(items) => {
                    let lines: Vec<String> = items.iter().map(|i| format!("{} — {}", i["title"].as_str().unwrap_or(""), i["uri"].as_str().unwrap_or(""))).collect();
                    text(if lines.is_empty() { "no documents".into() } else { lines.join("\n") }, json!({ "items": items }), false)
                }
                Err(e) => text(e, json!({ "items": [] }), true),
            },
            _ => return None,
        })
    }

    /// Mention search: documents holding every word, best first; no words: the latest changed.
    fn search(&self, query: &str) -> Result<Vec<Value>, String> {
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut hits: Vec<(String, String)> = if words.is_empty() {
            let v = self.quiet(&["ls", "--recursive"])?;
            let mut docs: Vec<&Value> = v.as_array().map(|a| a.iter().filter(|e| e["kind"] != "folder").collect()).unwrap_or_default();
            docs.sort_by(|a, b| b["modified"].as_str().cmp(&a["modified"].as_str()));
            docs.iter().map(|e| (e["path"].as_str().unwrap_or("").to_string(), e["title"].as_str().unwrap_or("").to_string())).collect()
        } else {
            let mut args = vec!["find"];
            args.extend(&words);
            args.extend(["--limit", "20"]);
            let v = self.quiet(&args)?;
            v["results"].as_array().map(|a| a.iter().map(|e| (e["path"].as_str().unwrap_or("").to_string(), e["title"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default()
        };
        hits.truncate(20);
        Ok(hits.into_iter().filter(|(p, _)| !p.is_empty()).map(|(p, t)| {
            let name = if t.is_empty() { p.rsplit('/').next().unwrap_or(&p).to_string() } else { t.clone() };
            json!({ "type": "resource_link", "uri": format!("{DOC}{}", encode(&p)), "name": name, "title": name, "description": p, "mimeType": "text/markdown" })
        }).collect())
    }

    pub fn resources(&self) -> Value { json!([{ "uri": URI, "name": "Quiet", "title": "Quiet", "mimeType": MIME }]) }

    pub fn templates(&self) -> Value { json!([{ "uriTemplate": format!("{DOC}{{path}}"), "name": "Quiet document", "description": "A document of the Quiet library as Markdown", "mimeType": "text/markdown" }]) }

    /// `resources/read`: the page, or a document as Markdown.
    pub fn read(&self, uri: &str) -> Result<Value, String> {
        if uri == URI {
            let html = PAGE.replace("{{ORIGIN}}", &self.origin).replace("{{TOKEN}}", &self.token);
            let o = [self.origin.as_str()];
            return Ok(json!({ "contents": [{ "uri": URI, "mimeType": MIME, "text": html, "_meta": {
                "ui": { "prefersBorder": false, "csp": { "connectDomains": o, "resourceDomains": o } },
                "openai/ui": { "preferredDisplayMode": "fullscreen", "availableDisplayModes": ["inline", "fullscreen"] } } }] }));
        }
        let path = uri.strip_prefix(DOC).map(fdl_core::markdown::percent_decode).ok_or_else(|| format!("no resource {uri}"))?;
        let v = self.quiet(&["read", &path, "--as", "md", "--max-chars", "200000"])?;
        Ok(json!({ "contents": [{ "uri": uri, "mimeType": "text/markdown", "text": v["text"].as_str().unwrap_or("") }] }))
    }
}
