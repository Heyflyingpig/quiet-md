//! A folder's history as Git (docs/design/history-and-sync.md §6):
//! `quiet export --git DEST [--in FOLDER]`. A synced folder exports the cloud's
//! history (the whole of it the service keeps); local history for folders that
//! don't sync comes with §5. Run again on the same DEST, it appends what is new.

use std::path::{Path, PathBuf};

use fdl_core::git_export::{self, Options, Source};
use fdl_core::git_push::Pushed;
use fdl_core::mirror;
use fdl_core::remote::cloud::history::CloudHistory;
use fdl_core::remote::cloud::local::{self, Home};
use fdl_core::top_folders::TopFolders;
use serde_json::{Value, json};

use crate::Args;
use crate::fail::{R, fail};
use crate::sync::{api, name_of, run};

fn io(e: anyhow::Error) -> crate::fail::Fail { fail("io", format!("{e:#}")) }

/// A folder's history ("cloud"): the cloud's, for now the only one (a local one for unsynced folders comes with history-and-sync.md §5).
fn source_for(home: &Home, key: &str, path: &Path) -> R<(&'static str, Box<dyn Source>)> {
    let Some(l) = home.load().folders.into_iter().find(|l| l.key == key) else {
        return Err(fail("no_history", format!("{} keeps no history yet: it doesn't sync", name_of(path))).hint("`quiet sync on FOLDER` syncs it; its history starts then"))
    };
    let r = run(home)?;
    Ok(("cloud", Box::new(CloudHistory::new(&r, api(home), &l.library, Some(l.path.clone())))))
}

fn export_one(home: &Home, key: &str, path: &Path, dest: &Path) -> R<Value> {
    let (from, src) = source_for(home, key, path)?;
    let o = git_export::export(&*src, dest, &Options::default()).map_err(io)?;
    Ok(json!({ "folder": name_of(path), "from": from, "to": dest, "added": o.added, "incomplete": o.incomplete.len(), "head": o.head, "kept": o.kept }))
}

/// The top-level folders `--in` names (all without it): (key, path).
fn picked(only: Option<&str>) -> R<Vec<(String, PathBuf)>> {
    let (entries, _) = TopFolders::entries();
    let v: Vec<(String, PathBuf)> = entries.into_iter().filter(|e| only.is_none_or(|o| e.key == o || name_of(&e.path).eq_ignore_ascii_case(o.trim_end_matches(['/', '\\'])))).map(|e| (e.key, e.path)).collect();
    if v.is_empty() { return Err(fail("not_found", format!("no folder {:?}", only.unwrap_or(""))).hint("`quiet folders` lists them")) }
    Ok(v)
}

fn place(home: &Home) -> mirror::Place { mirror::place_in(&home.dir(), home.keychain()) }

/// Push `key`'s mirror now; a line for the output.
fn mirror_one(home: &Home, key: &str, path: &Path, force: bool) -> R<Value> {
    let p = place(home);
    let m = p.get(key).ok_or_else(|| fail("not_found", format!("{} has no mirror", name_of(path))).hint("`quiet sync mirror URL --in FOLDER` sets one"))?;
    let (_, src) = source_for(home, key, path)?;
    let http = local::http_for(&m.url, None);
    let r = p.run(key, &*src, &*http, force).map_err(|e| {
        if e.downcast_ref::<fdl_core::git_push::Diverged>().is_some() { fail("diverged", format!("{e}")).hint("someone else pushed to that branch: `--branch NAME` mirrors to another one, `--force` overwrites it") } else if e.downcast_ref::<fdl_core::git_export::OtherHistory>().is_some() { fail("other_history", format!("{} now has another history than the one mirrored ({e})", name_of(path))).hint("`--force` starts the mirror over and overwrites the remote branch; `--branch NAME` mirrors to another one") } else { io(e) }
    })?;
    let pushed = match &r.pushed { Pushed::UpToDate => json!("up to date"), Pushed::Moved { objects, bytes, .. } => json!({ "objects": objects, "bytes": bytes }) };
    Ok(json!({ "folder": name_of(path), "url": m.url, "branch": m.branch, "added": r.added, "incomplete": r.incomplete, "too_big": r.too_big, "pushed": pushed }))
}

fn mirror_line(v: &Value) -> String {
    let mut s = format!("{}\t{} ({})\t", v["folder"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""), v["branch"].as_str().unwrap_or(""));
    s += &match &v["pushed"] { Value::String(t) => t.clone(), p => if v["added"].as_u64().unwrap_or(0) > 0 { format!("pushed {} new commits ({} objects)", v["added"], p["objects"]) } else { format!("pushed ({} objects)", p["objects"]) } };
    s += "\n";
    for b in v["too_big"].as_array().into_iter().flatten() { s += &format!("  left out (over 100 MB): {}\n", b[0].as_str().unwrap_or("")); }
    s
}

/// After `quiet sync now`: each synced folder with a mirror pushes, at most every 10 seconds.
pub fn mirror_after_sync(home: &Home, keys: &[String], out: &mut String) {
    let p = place(home);
    for (key, path) in picked(None).unwrap_or_default() {
        if !keys.contains(&key) { continue }
        let Some(m) = p.get(&key) else { continue };
        if fdl_core::time::now_ms().saturating_sub(m.pushed_at) < mirror::MIN_INTERVAL_MS { continue }
        match mirror_one(home, &key, &path, false) {
            Ok(v) => *out += &mirror_line(&v),
            Err(f) => *out += &format!("{}\tmirror: {}\n", name_of(&path), f.message),
        }
    }
}

/// `quiet sync mirror [URL] [--in FOLDER] [--branch B] [--token -] [--now] [--off] [--force]`.
pub fn mirror(home: &Home, a: &Args, out: &mut String) -> R<()> {
    let p = place(home);
    let json_out = a.has("json");
    let url = a.pos.get(1);
    if a.has("off") {
        let mut gone = vec![];
        for (key, path) in picked(a.get("in"))? { if p.get(&key).is_some() { p.remove(&key).map_err(io)?; gone.push(name_of(&path)) } }
        *out += &if json_out { format!("{}\n", json!({ "off": gone })) } else if gone.is_empty() { "no mirror to turn off\n".into() } else { format!("stopped mirroring {} (the remote is left as it is)\n", gone.join(", ")) };
        return Ok(())
    }
    if let Some(url) = url {
        let url = mirror::normalize(url).map_err(|e| fail("bad_args", e.to_string()))?;
        let folders = picked(a.get("in"))?;
        if folders.len() > 1 { return Err(fail("usage", "say which folder: --in FOLDER").hint("one remote repository per folder")) }
        let (key, path) = &folders[0];
        // The token: from stdin (`--token -`) or QUIET_MIRROR_TOKEN, never on the command line.
        let token = match a.get("token") {
            Some("-") => { let mut t = String::new(); std::io::stdin().read_line(&mut t).map_err(|e| fail("io", e.to_string()))?; Some(t.trim().to_string()) }
            Some(_) => return Err(fail("bad_args", "--token takes - (read it from stdin), not the token itself").hint("echo \"$TOKEN\" | quiet sync mirror URL --token -, or set QUIET_MIRROR_TOKEN")),
            None => std::env::var("QUIET_MIRROR_TOKEN").ok().filter(|t| !t.is_empty()),
        };
        if let Some(t) = token { p.set_token(&url, &t).map_err(io)?; }
        let branch = a.get("branch").unwrap_or("main").to_string();
        let old = p.get(key);
        let keep = old.as_ref().is_some_and(|o| o.url == url && o.branch == branch);
        if !keep { let _ = std::fs::remove_dir_all(home.dir().join("mirrors").join(key).join("repo.git")); }
        p.save(key, &mirror::Mirror { url: url.clone(), branch, ..old.filter(|_| keep).unwrap_or_default() }).map_err(io)?;
        let v = mirror_one(home, key, path, a.has("force"))?;
        *out += &if json_out { format!("{v}\n") } else { mirror_line(&v) };
        return Ok(())
    }
    if a.has("now") {
        let mut all = vec![];
        for (key, path) in picked(a.get("in"))? { if p.get(&key).is_some() { all.push(mirror_one(home, &key, &path, a.has("force"))?) } }
        *out += &if json_out { format!("{}\n", json!(all)) } else if all.is_empty() { "no folder has a mirror (`quiet sync mirror URL --in FOLDER`)\n".into() } else { all.iter().map(mirror_line).collect() };
        return Ok(())
    }
    let names: std::collections::HashMap<String, String> = picked(None).unwrap_or_default().into_iter().map(|(k, p)| (k, name_of(&p))).collect();
    let list: Vec<Value> = p.all().into_iter().map(|(k, m)| json!({ "folder": names.get(&k).cloned().unwrap_or(k), "url": m.url, "branch": m.branch, "pushed_at": m.pushed_at, "head": m.head })).collect();
    if json_out { *out += &format!("{}\n", json!(list)); return Ok(()) }
    if list.is_empty() { *out += "no folder has a mirror (`quiet sync mirror URL --in FOLDER`)\n"; }
    for v in list { *out += &format!("{}\t{} ({})\n", v["folder"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""), v["branch"].as_str().unwrap_or("")); }
    Ok(())
}

pub fn export_git(a: &Args, out: &mut String) -> R<()> {
    let dest = PathBuf::from(a.get("git").unwrap_or_default());
    let dest = std::path::absolute(&dest).map_err(|e| fail("bad_args", e.to_string()))?;
    let home = Home::new();
    let picked = picked(a.get("in"))?;
    // One folder: DEST is its repository; several: one repository each, DEST/<name>.
    let mut done = vec![];
    let mut failed = vec![];
    for (key, path) in &picked {
        let to = if picked.len() == 1 { dest.clone() } else { dest.join(name_of(path)) };
        match export_one(&home, key, path, &to) {
            Ok(v) => done.push(v),
            Err(f) if picked.len() > 1 => failed.push(json!({ "folder": name_of(path), "error": f.message })),
            Err(f) => return Err(f),
        }
    }
    if a.has("json") { *out += &format!("{}\n", json!({ "exported": done, "failed": failed })); return Ok(()) }
    for v in &done {
        let skipped = v["incomplete"].as_u64().unwrap_or(0);
        *out += &format!("{}\t{}\t{} new commits{}\n", v["folder"].as_str().unwrap_or(""), v["to"].as_str().unwrap_or(""), v["added"], if skipped > 0 { format!(" ({skipped} older versions left out: their contents are gone)") } else { String::new() });
        for k in v["kept"].as_array().into_iter().flatten() { *out += &format!("  kept as you changed it: {}\n", k.as_str().unwrap_or("")); }
    }
    for f in &failed { *out += &format!("{}\tnot exported: {}\n", f["folder"].as_str().unwrap_or(""), f["error"].as_str().unwrap_or("")); }
    Ok(())
}
