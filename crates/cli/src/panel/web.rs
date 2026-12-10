//! The web build `quiet mcp --app` serves (PANEL.md), when neither `--web`, `QUIET_WEB_DIR` nor a copy
//! beside the program gives one: fetched once per version from `https://download.quiet.md/web/v<version>/`
//! into the local data folder, as the fonts are (`scripts/publish-downloads.sh --web` puts it there).
//! `quiet-web-<version>.json` lists the files with their SHA-256 and is signed with the update key
//! (packaging/update-key.pub, trusted comment = its name); a file that doesn't match is not kept.
//! About 20 MB, so it isn't in every package: only who opens Quiet in an agent fetches it.

use fdl_core::remote::{Http, Request, UreqHttp};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const BASE: &str = "https://download.quiet.md/web/";
const KEY: &str = match option_env!("QUIET_MD_UPDATE_PUBKEY") { Some(k) => k, None => include_str!("../../../../packaging/update-key.pub") };
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where this version's copy goes.
pub fn cached() -> PathBuf { fdl_core::store::local_data_dir().join("web").join(VERSION) }

/// A folder holding a web build.
pub fn whole(dir: &Path) -> bool { dir.join("quiet_md.js").is_file() && dir.join("quiet_md_bg.wasm").is_file() }

/// The manifest's name, also its signature's trusted comment.
fn manifest_name() -> String { format!("quiet-web-{VERSION}.json") }

/// This version's web build, fetched and checked if it isn't here yet (one fetch at a time; the
/// others wait for it). `QUIET_WEB_URL` points elsewhere (a test server).
pub fn fetch() -> Result<PathBuf, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = cached();
    if whole(&dir) { return Ok(dir) }
    let base = std::env::var("QUIET_WEB_URL").unwrap_or_else(|_| format!("{BASE}v{VERSION}/"));
    // a test server on this computer may be plain http
    let http = if base.starts_with("http://127.0.0.1:") || base.starts_with("http://localhost:") { UreqHttp::local() } else { UreqHttp::new(None) };
    let get = |name: &str| -> Result<Vec<u8>, String> {
        let r = http.send(Request { method: "GET".into(), url: format!("{base}{name}"), headers: vec![], body: None }).map_err(|e| format!("{name}: {e}"))?;
        if r.status != 200 { return Err(format!("{name}: HTTP {}", r.status)) }
        Ok(r.body)
    };
    let name = manifest_name();
    let manifest = get(&name)?;
    let sig = String::from_utf8(get(&format!("{name}.minisig"))?).map_err(|_| "signature: not text".to_string())?;
    let key = minisign_verify::PublicKey::decode(KEY.trim()).or_else(|_| minisign_verify::PublicKey::from_base64(KEY.trim())).map_err(|e| format!("key: {e}"))?;
    let ok = minisign_verify::Signature::decode(&sig).is_ok_and(|s| s.trusted_comment() == name && key.verify(&manifest, &s, false).is_ok());
    if !ok { return Err(format!("{name}: the signature doesn't match")) }
    let files = files_of(&manifest)?;
    let part = dir.with_extension(format!("part-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&part);
    let r = (|| {
        for (file, sum) in &files {
            let bytes = get(file)?;
            if hex(&Sha256::digest(&bytes)) != *sum { return Err(format!("{file}: not the file the list names")) }
            let to = part.join(file);
            if let Some(d) = to.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
            std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        if !whole(&part) { return Err(format!("{name}: no quiet_md.js / quiet_md_bg.wasm")) }
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&part, &dir).map_err(|e| format!("{}: {e}", dir.display()))
    })();
    if r.is_err() { let _ = std::fs::remove_dir_all(&part); }
    r.map(|_| dir)
}

/// The manifest's `files`: relative paths (no `..`, nothing rooted) with their SHA-256 in hex.
fn files_of(manifest: &[u8]) -> Result<Vec<(String, String)>, String> {
    let v: Value = serde_json::from_slice(manifest).map_err(|e| format!("list: {e}"))?;
    let files = v.get("files").and_then(Value::as_object).ok_or("list: no files")?;
    files.iter().map(|(k, h)| {
        let safe = !k.is_empty() && !k.starts_with('/') && k.split(['/', '\\']).all(|s| !s.is_empty() && s != ".." && s != "." && !s.contains(':'));
        let h = h.as_str().filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or(format!("list: {k}"))?;
        if safe { Ok((k.clone(), h.to_ascii_lowercase())) } else { Err(format!("list: {k}")) }
    }).collect()
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_files_inside() {
        let h = "a".repeat(64);
        assert_eq!(files_of(format!(r#"{{"files":{{"quiet_md.js":"{h}","fonts/Inter.ttf":"{h}"}}}}"#).as_bytes()).unwrap().len(), 2);
        for bad in ["../x", "/etc/x", "fonts//x", "C:x", "./x"] {
            assert!(files_of(format!(r#"{{"files":{{"{bad}":"{h}"}}}}"#).as_bytes()).is_err(), "{bad}");
        }
        assert!(files_of(br#"{"files":{"quiet_md.js":"short"}}"#).is_err());
    }
}
