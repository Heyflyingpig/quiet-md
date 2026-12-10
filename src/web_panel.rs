//! The web build in an agent's side panel (integrations/codex/PANEL.md): the library is the user's
//! real one. `quiet mcp --app` serves it on 127.0.0.1; the memory file system (`fdl_core::vfs`)
//! mirrors it, and every change under it is made there first (sync requests: a vfs call returns
//! when the file is on disk, or fails as a save on the desktop fails when the file changed).
//! Locks are the real ones; what changed meanwhile comes with each lock and through `/changes`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

struct Panel { origin: String, token: String, client: String, mounts: Vec<(PathBuf, bool)> }

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    /// The version token (PANEL.md) of each file as last seen on disk: a change is made only over it.
    static TOKENS: RefCell<HashMap<PathBuf, String>> = RefCell::new(HashMap::new());
    static CURSOR: Cell<u64> = const { Cell::new(0) };
}

/// Set when the server's changes were applied: the windows redraw (the app's own look follows).
pub static CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `window.QUIET_MD_PANEL = { origin, token }`, set by the panel's page.
pub fn config() -> Option<(String, String)> {
    let w = web_sys::window()?;
    let p = js_sys::Reflect::get(&w, &"QUIET_MD_PANEL".into()).ok().filter(|v| v.is_object())?;
    let get = |k: &str| js_sys::Reflect::get(&p, &k.into()).ok().and_then(|v| v.as_string());
    Some((get("origin")?, get("token")?))
}

fn url(route: &str, q: &[(&str, &str)]) -> String {
    PANEL.with(|p| {
        let p = p.borrow();
        let p = p.as_ref().expect("panel");
        let mut u = format!("{}{route}?t={}&c={}", p.origin, p.token, p.client);
        for (k, v) in q { u += &format!("&{k}={}", String::from(js_sys::encode_uri_component(v))); }
        u
    })
}

fn path_str(p: &Path) -> String { p.to_string_lossy().into_owned() }

struct Answer { status: u16, token: Option<String>, cursor: Option<u64>, result: Option<String>, body: Vec<u8> }

/// A blocking request: the vfs call it serves returns only when the file is on disk. The body is
/// `text/plain` (no preflight); the answer's bytes come through `x-user-defined`.
fn sync(route: &str, q: &[(&str, &str)], body: Option<&[u8]>) -> io::Result<Answer> {
    let err = |e: wasm_bindgen::JsValue| io::Error::other(format!("{route}: {e:?}"));
    let x = web_sys::XmlHttpRequest::new().map_err(err)?;
    x.open_with_async("POST", &url(route, q), false).map_err(err)?;
    x.override_mime_type("text/plain; charset=x-user-defined").map_err(err)?;
    x.set_request_header("Content-Type", "text/plain").map_err(err)?;
    match body { Some(b) => x.send_with_opt_u8_array(Some(b)), None => x.send() }.map_err(|e| io::Error::new(io::ErrorKind::NotConnected, format!("{route}: {e:?}")))?;
    let body = x.response_text().ok().flatten().unwrap_or_default().chars().map(|c| c as u32 as u8).collect();
    let header = |k: &str| x.get_response_header(k).ok().flatten();
    Ok(Answer { status: x.status().unwrap_or(0), token: header("x-token"), cursor: header("x-cursor").and_then(|c| c.parse().ok()), result: header("x-result"), body })
}

fn refused(p: &Path, a: &Answer) -> io::Error {
    match a.status {
        409 => io::Error::other(format!("{}: 在别处改过了，没有写入", p.display())),
        403 => io::Error::new(io::ErrorKind::PermissionDenied, format!("{}: not allowed", p.display())),
        404 => io::Error::new(io::ErrorKind::NotFound, format!("{}: not found", p.display())),
        423 => io::Error::new(io::ErrorKind::WouldBlock, format!("{}: locked", p.display())),
        s => io::Error::other(format!("{}: HTTP {s} {}", p.display(), String::from_utf8_lossy(&a.body))),
    }
}

fn token(p: &Path) -> String { TOKENS.with(|t| t.borrow().get(p).cloned()).unwrap_or_else(|| "-".into()) }
fn set_token(p: &Path, t: Option<String>) { TOKENS.with(|m| { let mut m = m.borrow_mut(); match t { Some(t) if t != "-" => { m.insert(p.to_path_buf(), t); } _ => { m.remove(p); } } }) }

fn covers(p: &Path) -> Option<bool> {
    PANEL.with(|x| x.borrow().as_ref()?.mounts.iter().find(|(m, _)| p.starts_with(m)).map(|(_, rw)| *rw))
}

fn put(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let a = sync("/fs/put", &[("p", &path_str(p)), ("base", &token(p))], Some(bytes))?;
    if a.status != 200 { return Err(refused(p, &a)) }
    set_token(p, a.token);
    Ok(())
}

fn mkdir(p: &Path) -> io::Result<()> {
    let a = sync("/fs/mkdir", &[("p", &path_str(p))], None)?;
    if a.status == 200 { Ok(()) } else { Err(refused(p, &a)) }
}

fn remove(p: &Path) -> io::Result<()> {
    let a = sync("/fs/remove", &[("p", &path_str(p)), ("base", &token(p))], None)?;
    if a.status != 200 { return Err(refused(p, &a)) }
    set_token(p, None);
    Ok(())
}

fn rmdir(p: &Path, all: bool) -> io::Result<()> {
    let a = sync("/fs/rmdir", &[("p", &path_str(p)), ("all", if all { "1" } else { "0" })], None)?;
    if a.status != 200 { return Err(refused(p, &a)) }
    TOKENS.with(|t| t.borrow_mut().retain(|k, _| !k.starts_with(p)));
    Ok(())
}

fn rename(from: &Path, to: &Path, dir: bool) -> io::Result<()> {
    let base = if dir { "*".to_string() } else { token(to) };
    let a = sync("/fs/rename", &[("from", &path_str(from)), ("to", &path_str(to)), ("base", &base)], None)?;
    if a.status != 200 { return Err(refused(to, &a)) }
    TOKENS.with(|t| {
        let mut t = t.borrow_mut();
        let moved: Vec<(PathBuf, String)> = t.iter().filter(|(k, _)| k.starts_with(from)).map(|(k, v)| (k.clone(), v.clone())).collect();
        for (k, v) in moved { t.remove(&k); t.insert(to.join(k.strip_prefix(from).unwrap()), v); }
        if !dir && let Some(tok) = a.token { t.insert(to.to_path_buf(), tok); }
    });
    Ok(())
}

fn read(p: &Path) -> io::Result<Vec<u8>> {
    let a = sync("/fs/read", &[("p", &path_str(p))], None)?;
    if a.status == 200 { Ok(a.body) } else { Err(refused(p, &a)) }
}

/// The real lock; the disk as it is now comes with it, so what the store reads under it is current.
fn lock(p: &Path) -> io::Result<()> {
    let since = CURSOR.with(Cell::get).to_string();
    let a = sync("/fs/lock", &[("p", &path_str(p)), ("since", &since)], None)?;
    if a.status != 200 { return Err(refused(p, &a)) }
    take(&a.body, a.cursor);
    Ok(())
}

fn unlock(p: &Path) { let _ = sync("/fs/unlock", &[("p", &path_str(p))], None); }

/// A 数据表 call (`fdl_core::table::sqlite`, the web build's): the server does it on the real file.
/// A change answers the file's record, taken in as the change itself is (its token and size are
/// the client's), and its count.
fn table(op: &str, p: &Path, q: &[(&str, &str)], body: &[u8]) -> Result<Vec<u8>, (u16, String)> {
    let at = path_str(p);
    let mut all = vec![("p", at.as_str())];
    all.extend_from_slice(q);
    let a = sync(&format!("/table/{op}"), &all, (!body.is_empty()).then_some(body)).map_err(|e| (0, e.to_string()))?;
    match a.status {
        200 => {}
        409 => return Err((409, a.token.unwrap_or_default())),
        s => return Err((s, refused(p, &a).to_string())),
    }
    if !matches!(op, "save" | "create" | "rewrite" | "replace") { return Ok(a.body) }
    if let Err(e) = apply(&a.body) { log::warn!("{op}: {e}"); }
    Ok(a.result.unwrap_or_default().into_bytes())
}

/// Records (PANEL.md) into the memory, not sent back; false if they don't parse.
fn apply(bytes: &[u8]) -> Result<usize, String> {
    let mut at = 0usize;
    let take = |n: usize, at: &mut usize| -> Result<&[u8], String> { let r = bytes.get(*at..*at + n).ok_or("truncated records")?; *at += n; Ok(r) };
    let u32_at = |at: &mut usize| -> Result<usize, String> { Ok(u32::from_le_bytes(take(4, at)?.try_into().unwrap()) as usize) };
    let u64_at = |at: &mut usize| -> Result<u64, String> { Ok(u64::from_le_bytes(take(8, at)?.try_into().unwrap())) };
    let mut out = vec![];
    while at < bytes.len() {
        let kind = take(1, &mut at)?[0];
        let n = u32_at(&mut at)?;
        let path = PathBuf::from(std::str::from_utf8(take(n, &mut at)?).map_err(|_| "bad path")?);
        let n = u32_at(&mut at)?;
        let tok = String::from_utf8_lossy(take(n, &mut at)?).into_owned();
        let size = u64_at(&mut at)?;
        let ms = u64_at(&mut at)?;
        let data = if kind == 1 { Some(take(size as usize, &mut at)?.to_vec()) } else { None };
        out.push((kind, path, tok, size, ms, data));
    }
    let n = out.len();
    fdl_core::vfs::apply_quietly(|| for (kind, path, tok, size, ms, data) in out {
        if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) { continue }
        match kind {
            0 => { let _ = fdl_core::vfs::create_dir_all(&path); }
            1 => { fdl_core::vfs::seed(&path, data.unwrap_or_default()); set_token(&path, Some(tok)); }
            2 => { fdl_core::vfs::seed_remote(&path, size, web_time::UNIX_EPOCH + std::time::Duration::from_millis(ms)); set_token(&path, Some(tok)); }
            _ => {
                if fdl_core::vfs::metadata(&path).is_ok_and(|m| m.is_dir()) { let _ = fdl_core::vfs::remove_dir_all(&path); } else { let _ = fdl_core::vfs::remove_file(&path); }
                TOKENS.with(|t| t.borrow_mut().retain(|k, _| !k.starts_with(&path)));
            }
        }
    });
    Ok(n)
}

/// Changes up to `cursor`, unless newer ones are in already (a lock brought them).
fn take(body: &[u8], cursor: Option<u64>) {
    let Some(c) = cursor else { return };
    if c < CURSOR.with(Cell::get) { return }
    match apply(body) {
        Ok(n) => { CURSOR.with(|x| x.set(c)); if n > 0 { CHANGED.store(true, std::sync::atomic::Ordering::Relaxed); } }
        Err(e) => log::warn!("changes: {e}"),
    }
}

async fn get(route: &str, q: &[(&str, &str)]) -> Result<web_sys::Response, String> {
    let u = url(route, q);
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(&u)).await.map_err(|e| format!("{route}: {e:?}"))?.dyn_into().map_err(|_| "not a response")?;
    if !resp.ok() { return Err(format!("{route}: HTTP {}", resp.status())) }
    Ok(resp)
}

async fn bytes(r: &web_sys::Response) -> Result<Vec<u8>, String> {
    let buf = JsFuture::from(r.array_buffer().map_err(|e| format!("{e:?}"))?).await.map_err(|e| format!("{e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

fn cursor_of(r: &web_sys::Response) -> Option<u64> { r.headers().get("x-cursor").ok().flatten().and_then(|c| c.parse().ok()) }

#[derive(serde::Deserialize)]
struct Boot { client: String, tops: Vec<Top>, mounts: Vec<Mount>, settings: String, #[serde(default)] platform: String }
#[derive(serde::Deserialize)]
struct Top { key: String, path: String }
#[derive(serde::Deserialize)]
struct Mount { path: String, mode: String }

/// The library from the server: its top-level folders, every file under them (small ones with
/// their bytes, the rest read on first use), and the backend for changes. Then the changes it
/// sees, for as long as the page is open.
pub async fn boot(origin: String, token: String) -> Result<usize, String> {
    PANEL.with(|p| *p.borrow_mut() = Some(Panel { origin, token, client: String::new(), mounts: vec![] }));
    let boot: Boot = serde_json::from_slice(&bytes(&get("/boot", &[]).await?).await?).map_err(|e| format!("boot: {e}"))?;
    PANEL.with(|p| { let mut p = p.borrow_mut(); let p = p.as_mut().unwrap(); p.client = boot.client; p.mounts = boot.mounts.iter().map(|m| (PathBuf::from(&m.path), m.mode == "rw")).collect(); });
    fdl_core::top_folders::TopFolders::set_web(boot.tops.iter().map(|t| fdl_core::top_folders::TopFolderEntry { key: t.key.clone(), path: PathBuf::from(&t.path), bookmark: None, added: 0 }).collect());
    fdl_core::store::Store::set_web_settings_dir(PathBuf::from(&boot.settings));
    fdl_core::store::set_device_platform(&boot.platform);
    let snap = get("/snapshot", &[]).await?;
    let cursor = cursor_of(&snap).unwrap_or(0);
    let n = apply(&bytes(&snap).await?)?;
    CURSOR.with(|c| c.set(cursor));
    fdl_core::vfs::set_backend(fdl_core::vfs::Backend { covers, put, mkdir, remove, rmdir, rename, read, lock, unlock });
    fdl_core::table::sqlite::set_remote(fdl_core::table::sqlite::Remote { call: table });
    wasm_bindgen_futures::spawn_local(follow());
    Ok(n)
}

async fn follow() {
    loop {
        let since = CURSOR.with(Cell::get).to_string();
        match get("/changes", &[("since", &since)]).await {
            Ok(r) => match bytes(&r).await { Ok(b) => take(&b, cursor_of(&r)), Err(e) => { log::warn!("changes: {e}"); sleep(2000).await } },
            Err(e) => { log::warn!("changes: {e}"); sleep(2000).await }
        }
    }
}

async fn sleep(ms: i32) {
    let p = js_sys::Promise::new(&mut |done, _| { if let Some(w) = web_sys::window() { let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms); } });
    let _ = JsFuture::from(p).await;
}
