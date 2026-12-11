//! The web build `quiet mcp --app` serves (PANEL.md), when neither `--web`, `QUIET_WEB_DIR` nor a copy
//! beside the program gives one: fetched once per version from `https://download.quiet.md/web/v<version>/`
//! into the local data folder, as the fonts are (`scripts/publish-downloads.sh --web` puts it there).
//! `quiet-web-<version>.json` lists the files with their SHA-256 and is signed with the update key
//! (packaging/update-key.pub, trusted comment = its name); a file that doesn't match is not kept.
//! About 33 MB, so it isn't in every package: only who opens Quiet in an agent fetches it. The list
//! also gives each file's size and, for most, a brotli copy beside it (`<file>.br`, a third of it: the
//! wasm 26 → 7 MB), fetched instead and unpacked here; several files at once (each request waits a
//! second for its first byte through a proxy far away). Started with the server, so it is usually under
//! way, or done, when the panel opens; the panel shows how far it has got (`status`) and can try again.

use fdl_core::remote::UreqHttp;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

const BASE: &str = "https://download.quiet.md/web/";
const KEY: &str = match option_env!("QUIET_MD_UPDATE_PUBKEY") { Some(k) => k, None => include_str!("../../../../packaging/update-key.pub") };
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Files fetched at once.
const AT_ONCE: usize = 4;

/// Where this version's copy goes.
pub fn cached() -> PathBuf { fdl_core::store::local_data_dir().join("web").join(VERSION) }

/// A folder holding a web build.
pub fn whole(dir: &Path) -> bool { dir.join("quiet_md.js").is_file() && dir.join("quiet_md_bg.wasm").is_file() }

/// The manifest's name, also its signature's trusted comment.
fn manifest_name() -> String { format!("quiet-web-{VERSION}.json") }

#[derive(Clone, Default)]
enum Phase { #[default] Idle, Fetching, Ready(PathBuf), Failed(String) }

/// How the fetch goes: bytes so far of each file (what came, of the copy fetched), and of all.
#[derive(Default)]
struct Progress { phase: Phase, got: Vec<u64>, total: u64, files: usize, done: usize, started: Option<Instant> }

static STATE: Mutex<Progress> = Mutex::new(Progress { phase: Phase::Idle, got: vec![], total: 0, files: 0, done: 0, started: None });
static SETTLED: Condvar = Condvar::new();

fn state() -> std::sync::MutexGuard<'static, Progress> { STATE.lock().unwrap_or_else(|e| e.into_inner()) }

/// The copy, if it is here.
pub fn ready() -> Option<PathBuf> {
    let mut s = state();
    if let Phase::Ready(d) = &s.phase { return Some(d.clone()) }
    let dir = cached();
    if !matches!(s.phase, Phase::Fetching) && whole(&dir) { s.phase = Phase::Ready(dir.clone()); return Some(dir) }
    None
}

/// Fetch it in the background unless it is here or under way (again after a failure).
pub fn start() {
    if ready().is_some() { return }
    let mut s = state();
    if matches!(s.phase, Phase::Fetching) { return }
    *s = Progress { phase: Phase::Fetching, started: Some(Instant::now()), ..Progress::default() };
    drop(s);
    std::thread::spawn(|| {
        let r = fetch_now();
        if let Err(e) = &r { eprintln!("quiet: the panel's web build: {e}") }
        let mut s = state();
        s.phase = match r { Ok(d) => Phase::Ready(d), Err(e) => Phase::Failed(e) };
        SETTLED.notify_all();
    });
}

/// This version's web build, waiting for it to be fetched if it isn't here (`quiet mcp --fetch-web`).
/// `tick`: called now and then with the status while it comes.
pub fn fetch(tick: &dyn Fn(&Value)) -> Result<PathBuf, String> {
    start();
    let mut s = state();
    loop {
        match &s.phase {
            Phase::Ready(d) => return Ok(d.clone()),
            Phase::Failed(e) => return Err(e.clone()),
            _ => {}
        }
        drop(s);
        tick(&status());
        s = SETTLED.wait_timeout(state(), std::time::Duration::from_millis(500)).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// For the panel (`/web/status`): `{ state: "fetching", got, total, files, done, eta }` (bytes, seconds;
/// `total` 0 until the list says), `{ state: "ready" }` or `{ state: "failed", error }`.
pub fn status() -> Value {
    if ready().is_some() { return json!({ "state": "ready" }) }
    let s = state();
    match &s.phase {
        Phase::Failed(e) => json!({ "state": "failed", "error": e }),
        Phase::Idle => json!({ "state": "idle" }),
        _ => {
            let got: u64 = s.got.iter().sum();
            let secs = s.started.map_or(0., |t| t.elapsed().as_secs_f64());
            // from the bytes so far, after a second of them (the first ones wait for the connections)
            let eta = (s.total > got && got > 0 && secs > 1.).then(|| ((s.total - got) as f64 * secs / got as f64).ceil());
            json!({ "state": "fetching", "got": got, "total": s.total, "files": s.files, "done": s.done, "eta": eta })
        }
    }
}

/// One file of the list: its path, SHA-256, size, and the size of its brotli copy if there is one.
struct Item { file: String, sum: String, size: u64, br: Option<u64> }

fn fetch_now() -> Result<PathBuf, String> {
    let dir = cached();
    if whole(&dir) { return Ok(dir) }
    let base = std::env::var("QUIET_WEB_URL").unwrap_or_else(|_| format!("{BASE}v{VERSION}/"));
    // a test server on this computer may be plain http
    let http = if base.starts_with("http://127.0.0.1:") || base.starts_with("http://localhost:") { UreqHttp::local() } else { UreqHttp::new(None) };
    let get = |name: &str, got: &dyn Fn(u64)| -> Result<Vec<u8>, String> {
        let r = http.get_counted(&format!("{base}{name}"), got).map_err(|e| format!("{name}: {e}"))?;
        if r.status != 200 { return Err(format!("{name}: HTTP {}", r.status)) }
        Ok(r.body)
    };
    let name = manifest_name();
    let (manifest, sig) = std::thread::scope(|sc| {
        let sig = sc.spawn(|| get(&format!("{name}.minisig"), &|_| {}));
        (get(&name, &|_| {}), sig.join().unwrap_or_else(|_| Err("signature: the fetch stopped".into())))
    });
    let (manifest, sig) = (manifest?, String::from_utf8(sig?).map_err(|_| "signature: not text".to_string())?);
    let key = minisign_verify::PublicKey::decode(KEY.trim()).or_else(|_| minisign_verify::PublicKey::from_base64(KEY.trim())).map_err(|e| format!("key: {e}"))?;
    let ok = minisign_verify::Signature::decode(&sig).is_ok_and(|s| s.trusted_comment() == name && key.verify(&manifest, &s, false).is_ok());
    if !ok { return Err(format!("{name}: the signature doesn't match")) }
    let mut items = items_of(&manifest)?;
    // the biggest first: the wasm sets how long it all takes
    items.sort_by_key(|i| std::cmp::Reverse(i.br.unwrap_or(i.size)));
    {
        let mut s = state();
        s.files = items.len();
        s.got = vec![0; items.len()];
        s.total = if items.iter().all(|i| i.size > 0) { items.iter().map(|i| i.br.unwrap_or(i.size)).sum() } else { 0 };
    }
    let part = dir.with_extension(format!("part-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&part);
    let next = Arc::new(Mutex::new(0usize));
    let one = |n: usize| -> Result<(), String> {
        let it = &items[n];
        let counted = |b: u64| { if let Some(g) = state().got.get_mut(n) { *g = b } };
        let bytes = match it.br {
            Some(_) => match get(&format!("{}.br", it.file), &counted) {
                Ok(packed) => {
                    let mut out = Vec::with_capacity(it.size as usize);
                    brotli_decompressor::Decompressor::new(&packed[..], 64 * 1024).read_to_end(&mut out).map_err(|e| format!("{}.br: {e}", it.file))?;
                    out
                }
                Err(_) => get(&it.file, &counted)?,
            },
            None => get(&it.file, &counted)?,
        };
        if hex(&Sha256::digest(&bytes)) != it.sum { return Err(format!("{}: not the file the list names", it.file)) }
        let to = part.join(&it.file);
        if let Some(d) = to.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        state().done += 1;
        Ok(())
    };
    let failed: Mutex<Option<String>> = Mutex::new(None);
    let count = items.len();
    std::thread::scope(|sc| for _ in 0..AT_ONCE.min(count) {
        let (next, failed, one) = (next.clone(), &failed, &one);
        sc.spawn(move || loop {
            if failed.lock().unwrap_or_else(|e| e.into_inner()).is_some() { return }
            let n = { let mut x = next.lock().unwrap_or_else(|e| e.into_inner()); let n = *x; *x += 1; n };
            if n >= count { return }
            if let Err(e) = one(n) { failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e); return }
        });
    });
    let r = match failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        Some(e) => Err(e),
        None if !whole(&part) => Err(format!("{name}: no quiet_md.js / quiet_md_bg.wasm")),
        None => { let _ = std::fs::remove_dir_all(&dir); std::fs::rename(&part, &dir).map_err(|e| format!("{}: {e}", dir.display())) }
    };
    if r.is_err() { let _ = std::fs::remove_dir_all(&part); }
    r.map(|_| dir)
}

/// The manifest's `files`: relative paths (no `..`, nothing rooted) with their SHA-256 in hex; with their
/// sizes (`sizes`, 0 when not given) and those of their brotli copies (`br`) when the list has them.
fn items_of(manifest: &[u8]) -> Result<Vec<Item>, String> {
    let v: Value = serde_json::from_slice(manifest).map_err(|e| format!("list: {e}"))?;
    let files = v.get("files").and_then(Value::as_object).ok_or("list: no files")?;
    let n = |k: &str, f: &str| v.get(k).and_then(|m| m.get(f)).and_then(Value::as_u64);
    files.iter().map(|(k, h)| {
        let safe = !k.is_empty() && !k.starts_with('/') && k.split(['/', '\\']).all(|s| !s.is_empty() && s != ".." && s != "." && !s.contains(':'));
        let h = h.as_str().filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(format!("list: {k}"))?;
        if safe { Ok(Item { file: k.clone(), sum: h.to_ascii_lowercase(), size: n("sizes", k).unwrap_or(0), br: n("br", k) }) } else { Err(format!("list: {k}")) }
    }).collect()
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_files_inside() {
        let h = "a".repeat(64);
        let items = items_of(format!(r#"{{"files":{{"quiet_md.js":"{h}","fonts/Inter.ttf":"{h}"}},"sizes":{{"quiet_md.js":10}},"br":{{"quiet_md.js":4}}}}"#).as_bytes()).unwrap();
        assert_eq!(items.len(), 2);
        let js = items.iter().find(|i| i.file == "quiet_md.js").unwrap();
        assert_eq!((js.size, js.br), (10, Some(4)));
        assert_eq!(items.iter().find(|i| i.file == "fonts/Inter.ttf").unwrap().br, None);
        for bad in ["../x", "/etc/x", "fonts//x", "C:x", "./x"] {
            assert!(items_of(format!(r#"{{"files":{{"{bad}":"{h}"}}}}"#).as_bytes()).is_err(), "{bad}");
        }
        assert!(items_of(br#"{"files":{"quiet_md.js":"short"}}"#).is_err());
    }
}
