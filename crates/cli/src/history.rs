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

// ------------------------------------------------------------ log, show, diff, restore --at
// docs/design/history-and-sync.md §4, on a synced folder's cloud history for now.

use fdl_core::file_diff::{FileDiff, Status, file_diff};
use fdl_core::git_export::Commit;
use fdl_core::remote::cloud::local::Link;

/// A synced folder and a path in it ("" for all of it): `FOLDER[/path]`, a path on disk, or
/// `--in FOLDER` (the only synced folder without either).
fn locate(home: &Home, spec: Option<&str>, only: Option<&str>) -> R<(Link, String)> {
    let links = home.load().folders;
    if links.is_empty() { return Err(fail("not_synced", "no folder syncs: history comes from the cloud's").hint("`quiet sync on FOLDER`")) }
    let named = |n: &str| links.iter().find(|l| name_of(&l.path).eq_ignore_ascii_case(n.trim_end_matches(['/', '\\'])) || l.key == n).cloned();
    let Some(spec) = spec else {
        if let Some(o) = only { return named(o).map(|l| (l, String::new())).ok_or_else(|| fail("not_found", format!("{o:?} doesn't sync")).hint("`quiet sync status` lists the synced folders")) }
        if links.len() == 1 { return Ok((links[0].clone(), String::new())) }
        return Err(fail("usage", "say which folder: --in FOLDER, or a path in it").hint("`quiet sync status` lists the synced folders"))
    };
    if let Ok(abs) = std::path::absolute(spec) && abs.exists() {
        let abs = abs.canonicalize().unwrap_or(abs);
        for l in &links {
            let root = l.path.canonicalize().unwrap_or(l.path.clone());
            if let Ok(r) = abs.strip_prefix(&root) { return Ok((l.clone(), r.to_string_lossy().replace('\\', "/"))) }
        }
    }
    let (f, rest) = spec.split_once('/').unwrap_or((spec, ""));
    let l = named(f).or_else(|| only.and_then(named)).ok_or_else(|| fail("not_found", format!("{spec:?} isn't in a synced folder")).hint("write it as FOLDER/path, or give its path on disk"))?;
    let rest = if named(f).is_some() { rest.to_string() } else { spec.to_string() };
    let rest = rest.trim_end_matches('/').to_string();
    // Extension optional, as elsewhere; a file gone since keeps the name given.
    let rest = if rest.is_empty() || l.path.join(&rest).exists() { rest } else { ["xml", "md", "excalidraw", "sqlite"].iter().map(|e| format!("{rest}.{e}")).find(|r| l.path.join(r).exists()).unwrap_or(rest) };
    Ok((l, rest))
}

/// `p` is `rel` or inside it; `rel` without its extension names a page removed since too.
fn under(p: &str, rel: &str) -> bool { rel.is_empty() || p == rel || p.strip_prefix(rel).is_some_and(|r| r.starts_with('/') || [".xml", ".md", ".excalidraw", ".sqlite"].contains(&r)) }

/// Quiet's own files (`.quiet/`: who pinned what, when a page was made) are left out unless --all.
fn shown(a: &Args, p: &str, rel: &str) -> bool { under(p, rel) && (a.has("all") || !p.starts_with(".quiet/")) }

/// A time: `2h`, `30m`, `3d`, `1w` ago, `yesterday`/`昨天`, `15:00` today, or a date (`2026-12-08 15:00`). Milliseconds.
fn when(s: &str) -> R<u64> {
    let now = fdl_core::time::now_ms();
    let s = s.trim();
    let unit = |u: &str| match u { "s" => Some(1_000), "m" | "min" => Some(60_000), "h" => Some(3_600_000), "d" => Some(86_400_000), "w" => Some(7 * 86_400_000), _ => None };
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    if digits > 0 && let (Ok(n), Some(u)) = (s[..digits].parse::<u64>(), unit(s[digits..].trim().trim_end_matches(" ago"))) { return Ok(now.saturating_sub(n * u)) }
    if matches!(s, "yesterday" | "昨天") { return Ok(now - 86_400_000) }
    if let Some((h, m)) = s.split_once(':') && let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>()) && h < 24 && m < 60 {
        let (y, mo, d, _, _) = fdl_core::time::civil(now / 1000);
        return Ok(fdl_core::time::local_to_unix(y, mo, d, h, m) as u64 * 1000)
    }
    fdl_core::time::parse_date(s).map(|t| t * 1000).ok_or_else(|| fail("bad_args", format!("not a time: {s:?}")).hint("2h, 3d, yesterday, 15:00 or 2026-12-08 15:00"))
}

struct Hist { src: CloudHistory, link: Link, commits: Vec<Commit> }

fn open(home: &Home, link: Link) -> R<Hist> {
    let r = run(home)?;
    let src = CloudHistory::new(&r, api(home), &link.library, Some(link.path.clone()));
    let commits = src.commits().map_err(io)?;
    if commits.is_empty() { return Err(fail("no_history", format!("{} has no history in the cloud yet", name_of(&link.path)))) }
    Ok(Hist { src, link, commits })
}

impl Hist {
    /// A commit: an id or its start, `@0` the newest, `@1` the one before …, or a time (the last one by then).
    fn find(&self, r: &str) -> R<usize> {
        if let Some(n) = r.strip_prefix('@').and_then(|n| n.parse::<usize>().ok()) {
            return self.commits.len().checked_sub(n + 1).ok_or_else(|| fail("not_found", format!("the history has {} changes", self.commits.len())))
        }
        if r.len() >= 4 && r.chars().all(|c| c.is_ascii_hexdigit()) {
            let hits: Vec<usize> = (0..self.commits.len()).filter(|&i| self.commits[i].id.starts_with(r)).collect();
            match hits.len() { 1 => return Ok(hits[0]), 0 => {} _ => return Err(fail("ambiguous", format!("{r} starts more than one change")).hint("give more of it")) }
        }
        let t = when(r).map_err(|_| fail("not_found", format!("no change {r:?}")).hint("an id from `quiet log`, @1 for the one before the last, or a time"))?;
        self.at(t)
    }

    /// The last commit made by `t`.
    fn at(&self, t: u64) -> R<usize> {
        self.commits.iter().rposition(|c| c.time_ms <= t).ok_or_else(|| fail("not_found", format!("the history starts later ({})", crate::sync::fmt_time(self.commits[0].time_ms))))
    }

    fn parent(&self, i: usize) -> Option<&str> { i.checked_sub(1).map(|p| self.commits[p].id.as_str()) }

    fn changed(&self, i: usize) -> R<Vec<String>> { self.src.changed(self.parent(i), &self.commits[i].id).map_err(io) }

    fn bytes(&self, commit: Option<&str>, path: &str) -> R<Option<Vec<u8>>> {
        let Some(c) = commit else { return Ok(None) };
        match self.src.blob_at(c, path).map_err(io)? { Some(sha) => self.src.blob(&sha).map_err(io), None => Ok(None) }
    }
}

fn first_line(m: &str) -> &str { m.lines().find(|l| !l.trim().is_empty()).unwrap_or("") }

fn commit_json(c: &Commit, files: &[String]) -> Value {
    let by: Vec<Value> = fdl_core::writers::parse(&c.message).into_iter().map(|(who, batch, paths)| json!({ "who": who, "batch": batch, "paths": paths })).collect();
    json!({ "commit": c.id, "time": c.time_ms, "device": c.device_name, "by": by, "message": first_line(&c.message), "files": files })
}

fn who_line(c: &Commit) -> String {
    let mut who: Vec<String> = fdl_core::writers::parse(&c.message).into_iter().map(|l| l.0).collect();
    who.dedup();
    if who.is_empty() { c.device_name.clone() } else { format!("{} · {}", who.join("、"), c.device_name) }
}

/// `quiet log [PATH] [--in FOLDER] [--by WHO] [--since TIME] [--limit N]`.
pub fn log(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let (link, rel) = locate(&home, a.pos.first().map(String::as_str), a.get("in"))?;
    let h = open(&home, link)?;
    let limit = a.get("limit").and_then(|n| n.parse().ok()).unwrap_or(20usize);
    let since = a.get("since").map(when).transpose()?;
    let by = a.get("by").map(str::to_lowercase);
    let mut list = vec![];
    for i in (0..h.commits.len()).rev() {
        let c = &h.commits[i];
        if since.is_some_and(|s| c.time_ms < s) || list.len() >= limit { break }
        if let Some(b) = &by && !who_line(c).to_lowercase().contains(b.as_str()) { continue }
        let files: Vec<String> = h.changed(i)?.into_iter().filter(|p| shown(a, p, &rel)).collect();
        if files.is_empty() && !rel.is_empty() { continue }
        list.push((c, files));
    }
    if a.has("json") { *out += &format!("{}\n", json!(list.iter().map(|(c, f)| commit_json(c, f)).collect::<Vec<_>>())); return Ok(()) }
    if list.is_empty() { *out += "no changes\n"; }
    for (c, files) in &list {
        *out += &format!("{}  {}  {}  {}\n", &c.id[..12], crate::sync::fmt_time(c.time_ms), who_line(c), first_line(&c.message));
        for f in files.iter().take(8) { *out += &format!("    {f}\n"); }
        if files.len() > 8 { *out += &format!("    … {} more\n", files.len() - 8); }
    }
    Ok(())
}

fn cut(s: &str) -> String { let s = s.replace('\n', " "); if s.chars().count() > 160 { format!("{}…", s.chars().take(160).collect::<String>()) } else { s } }

fn diff_text(d: &FileDiff) -> String {
    let mut s = format!("{} {}\n", match d.status { Status::Added => "+", Status::Removed => "-", Status::Changed => "~" }, d.path);
    for b in &d.blocks {
        s += &match b {
            fdl_core::changes::Hunk::Added { text, .. } => format!("    + {}\n", cut(text)),
            fdl_core::changes::Hunk::Removed { text, .. } => format!("    - {}\n", cut(text)),
            fdl_core::changes::Hunk::Changed { before, after, .. } => format!("    ~ {}\n      → {}\n", cut(before), cut(after)),
        };
    }
    for l in d.lines.iter().take(200) { s += &format!("    {}\n", cut(l)); }
    if let Some((x, y)) = d.sizes { s += &format!("    {x} → {y} bytes\n"); }
    s
}

/// `quiet show CHANGE [PATH] [--in FOLDER]`: what one change did, block by block.
pub fn show(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let which = a.pos.first().ok_or_else(|| fail("usage", "quiet show CHANGE [PATH]").hint("CHANGE: an id from `quiet log`, @0 for the last"))?;
    let (link, rel) = locate(&home, a.pos.get(1).map(String::as_str), a.get("in"))?;
    let h = open(&home, link)?;
    let i = h.find(which)?;
    let c = &h.commits[i];
    let files: Vec<String> = h.changed(i)?.into_iter().filter(|p| shown(a, p, &rel)).collect();
    let mut diffs = vec![];
    for f in &files { diffs.push(file_diff(f, h.bytes(h.parent(i), f)?.as_deref(), h.bytes(Some(&c.id), f)?.as_deref())); }
    if a.has("json") { let mut v = commit_json(c, &files); v["diff"] = json!(diffs); *out += &format!("{v}\n"); return Ok(()) }
    *out += &format!("{}  {}  {}\n{}\n\n", c.id, crate::sync::fmt_time(c.time_ms), who_line(c), first_line(&c.message));
    for d in &diffs { *out += &diff_text(d); }
    Ok(())
}

/// The folder's files now (path → blob id), as the history names them.
fn on_disk(root: &Path, rel: &str) -> std::collections::BTreeMap<String, String> {
    let dir = fdl_core::remote::engine::Dir(root.to_path_buf());
    let list = fdl_core::remote::engine::Folder::list(&dir).unwrap_or_default();
    list.into_iter().filter(|l| fdl_core::remote::engine::synced(&l.path) && under(&l.path, rel))
        .filter_map(|l| std::fs::read(root.join(&l.path)).ok().map(|b| (l.path, fdl_core::sync_base::blob_sha(&b)))).collect()
}

/// `quiet diff [PATH] [FROM [TO]]`: from a change or time (the last change without it) to another, or to the files as they are now.
pub fn diff(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let (link, rel) = locate(&home, a.pos.first().map(String::as_str), a.get("in"))?;
    let h = open(&home, link)?;
    let from = match a.pos.get(1) { Some(r) => h.find(r)?, None => h.commits.len() - 1 };
    let to = a.pos.get(2).map(|r| h.find(r)).transpose()?;
    let pick = |m: std::collections::BTreeMap<String, String>| -> std::collections::BTreeMap<String, String> { m.into_iter().filter(|(p, _)| shown(a, p, &rel)).collect() };
    let before = pick(h.src.files(&h.commits[from].id).map_err(io)?);
    let after = match to { Some(t) => pick(h.src.files(&h.commits[t].id).map_err(io)?), None => pick(on_disk(&h.link.path, &rel)) };
    let mut diffs = vec![];
    for p in fdl_core::file_diff::changed_paths(&before, &after) {
        let b = h.bytes(Some(&h.commits[from].id), &p)?;
        let n = match to { Some(t) => h.bytes(Some(&h.commits[t].id), &p)?, None => std::fs::read(h.link.path.join(&p)).ok() };
        diffs.push(file_diff(&p, b.as_deref(), n.as_deref()));
    }
    if a.has("json") { *out += &format!("{}\n", json!({ "from": h.commits[from].id, "to": to.map(|t| h.commits[t].id.clone()), "diff": diffs })); return Ok(()) }
    if diffs.is_empty() { *out += "no differences\n"; }
    for d in &diffs { *out += &diff_text(d); }
    Ok(())
}

/// `quiet restore PATH --at TIME [--exact] [--dry-run]`: a file or folder as it was then, files
/// removed since included; files made since stay unless --exact. The restoring goes up as a new change.
pub fn restore_at(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let at = a.get("at").unwrap_or_default();
    let (link, rel) = locate(&home, a.pos.first().map(String::as_str), a.get("in"))?;
    let h = open(&home, link)?;
    let i = h.find(at)?;
    let c = &h.commits[i];
    let then: std::collections::BTreeMap<String, String> = h.src.files(&c.id).map_err(io)?.into_iter().filter(|(p, _)| !p.ends_with('/') && shown(a, p, &rel)).collect();
    if then.is_empty() && !rel.is_empty() { return Err(fail("not_found", format!("{rel} wasn't there at {}", crate::sync::fmt_time(c.time_ms))).hint("`quiet log PATH` shows when it was")) }
    let now: std::collections::BTreeMap<String, String> = on_disk(&h.link.path, &rel).into_iter().filter(|(p, _)| shown(a, p, &rel)).collect();
    let back: Vec<&String> = then.iter().filter(|(p, s)| now.get(*p) != Some(s)).map(|(p, _)| p).collect();
    let gone: Vec<&String> = if a.has("exact") { now.keys().filter(|p| !then.contains_key(*p)).collect() } else { vec![] };
    let dry = a.has("dry-run");
    if !dry {
        // Who restored goes up with it (`writers`).
        if let Some(l) = fdl_core::writers::library_of(&h.link.path) { fdl_core::writers::watch(&h.link.path, &l) }
        let dir = fdl_core::remote::engine::Dir(h.link.path.clone());
        let blobs = h.src.blobs(&back.iter().map(|p| then[*p].clone()).collect::<Vec<_>>()).map_err(io)?;
        for p in &back {
            let b = blobs.get(&then[*p]).ok_or_else(|| fail("gone", format!("{p}: its contents then are no longer kept")).hint("an earlier or later time may have them"))?;
            fdl_core::remote::engine::Folder::write(&dir, p, b).map_err(crate::sync::err)?;
        }
        for p in &gone { fdl_core::remote::engine::Folder::remove(&dir, p).map_err(crate::sync::err)?; }
        fdl_core::writers::flush(&h.link.path);
        if !back.is_empty() || !gone.is_empty() { let r = run(&home)?; let mut t = String::new(); crate::sync::sync_one(&r, &h.link, &mut t)?; }
    }
    if a.has("json") { *out += &format!("{}\n", json!({ "commit": c.id, "time": c.time_ms, "restored": back, "removed": gone, "dry_run": dry })); return Ok(()) }
    if back.is_empty() && gone.is_empty() { *out += &format!("already as it was at {}\n", crate::sync::fmt_time(c.time_ms)); return Ok(()) }
    let verb = if dry { "would put back" } else { "put back" };
    for p in &back { *out += &format!("{verb}\t{p}\n"); }
    for p in &gone { *out += &format!("{}\t{p}\n", if dry { "would remove" } else { "removed" }); }
    if !dry { *out += &format!("as it was at {} ({}); the change went up as a new version\n", crate::sync::fmt_time(c.time_ms), &c.id[..12]); }
    Ok(())
}

/// Who made change `c` to `path`: the agents its `Quiet-By:` lines name for it, else the device.
fn who_of(c: &Commit, path: &str) -> String {
    let mut who: Vec<String> = fdl_core::writers::parse(&c.message).into_iter().filter(|l| l.2.iter().any(|p| p == path || under(path, p))).map(|l| l.0).collect();
    who.dedup();
    if who.is_empty() { c.device_name.clone() } else { format!("{} · {}", who.join("、"), c.device_name) }
}

/// `quiet blame DOC [--limit N]`: who last changed each block, from which device, when.
pub fn blame(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let (link, rel) = locate(&home, a.pos.first().map(String::as_str), a.get("in"))?;
    if rel.is_empty() || link.path.join(&rel).is_dir() { return Err(fail("usage", "quiet blame DOC: a page, not a folder")) }
    let h = open(&home, link)?;
    let mut vs = api(&home).history(&h.link.library, &rel).map_err(crate::sync::err)?;
    // Since it was last made again after a removal, the newest N.
    if let Some(i) = vs.iter().position(|v| v.sha.is_none()) { vs.truncate(i) }
    vs.truncate(a.get("limit").and_then(|n| n.parse().ok()).unwrap_or(60usize));
    vs.reverse();
    let by_id: std::collections::HashMap<&str, &Commit> = h.commits.iter().map(|c| (c.id.as_str(), c)).collect();
    let mut docs = vec![];
    let mut labels = vec![];
    for v in &vs {
        let Some(sha) = &v.sha else { continue };
        let Some(bytes) = h.src.blob(sha).map_err(io)? else { continue };
        let Some(d) = fdl_core::file_diff::page(&rel, &bytes) else { return Err(fail("usage", format!("{rel} isn't a page: blame reads pages (DocxXML, Markdown)"))) };
        docs.push(d);
        let who = by_id.get(v.commit.as_str()).map(|c| who_of(c, &rel)).unwrap_or_else(|| v.device_name.clone());
        labels.push(json!({ "commit": v.commit, "time": v.time, "who": who }));
    }
    // What is on disk and not in the cloud yet.
    if let Ok(now) = std::fs::read(h.link.path.join(&rel)) && vs.last().and_then(|v| v.sha.as_deref()) != Some(fdl_core::sync_base::blob_sha(&now).as_str()) && let Some(d) = fdl_core::file_diff::page(&rel, &now) {
        docs.push(d);
        labels.push(json!({ "commit": null, "time": fdl_core::time::now_ms(), "who": "not synced yet" }));
    }
    if docs.is_empty() { return Err(fail("no_history", format!("{rel} has no versions in the cloud yet"))) }
    let rows = fdl_core::changes::blame(&docs);
    if a.has("json") {
        *out += &format!("{}\n", json!({ "path": rel, "blocks": rows.iter().map(|(t, v)| json!({ "text": t, "change": labels[*v] })).collect::<Vec<_>>() }));
        return Ok(())
    }
    for (t, v) in &rows {
        let l = &labels[*v];
        let id = l["commit"].as_str().map_or("············".to_string(), |c| c[..12].to_string());
        *out += &format!("{id}  {}  {:<20} │ {}\n", crate::sync::fmt_time(l["time"].as_u64().unwrap_or(0)), l["who"].as_str().unwrap_or(""), cut(t));
    }
    Ok(())
}

/// `quiet revert CHANGE [PATH] [--take PATH]… [--dry-run]` or `quiet revert --batch ID`: undo a change, or every
/// change an agent's round (its `Quiet-By:` batch) made, as a new change. A file changed since is merged
/// block by block (a page); where that can't be done it is listed and left, unless --take names it.
pub fn revert(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let batch = a.get("batch");
    let spec = if batch.is_some() { a.pos.first() } else { a.pos.get(1) };
    let (link, rel) = locate(&home, spec.map(String::as_str), a.get("in"))?;
    let h = open(&home, link)?;
    // The commits, oldest first, and the files to put back.
    let (first, last, files): (usize, usize, Vec<String>) = match batch {
        Some(b) => {
            let hits: Vec<usize> = (0..h.commits.len()).filter(|&i| fdl_core::writers::parse(&h.commits[i].message).iter().any(|l| l.1 == b)).collect();
            let (Some(&f), Some(&l)) = (hits.first(), hits.last()) else { return Err(fail("not_found", format!("no change of batch {b:?}")).hint("`quiet log --json` shows each change's batches")) };
            let mut files: Vec<String> = hits.iter().flat_map(|&i| fdl_core::writers::parse(&h.commits[i].message).into_iter().filter(|l| l.1 == b).flat_map(|l| l.2)).collect();
            files.sort();
            files.dedup();
            (f, l, files)
        }
        None => {
            let which = a.pos.first().ok_or_else(|| fail("usage", "quiet revert CHANGE [PATH] | quiet revert --batch ID").hint("CHANGE: an id from `quiet log`, @0 for the last"))?;
            let i = h.find(which)?;
            (i, i, h.changed(i)?)
        }
    };
    let files: Vec<String> = files.into_iter().filter(|p| shown(a, p, &rel)).collect();
    let (before_c, after_c) = (h.parent(first).map(str::to_string), h.commits[last].id.clone());
    let take: Vec<&String> = a.all("take").iter().collect();
    let taken = |p: &str| take.iter().any(|t| p == t.as_str() || under(p, t));
    let (mut put, mut left) = (vec![], vec![]);
    let mut writes: Vec<(String, Option<Vec<u8>>)> = vec![];
    for p in &files {
        let (before, after) = (h.bytes(before_c.as_deref(), p)?, h.bytes(Some(&after_c), p)?);
        let now = std::fs::read(h.link.path.join(p)).ok();
        if now == before { continue }
        if now == after || taken(p) { writes.push((p.clone(), before)); put.push(p.clone()); continue }
        // Changed since: a DocxXML page merges block by block (the change's own blocks undone, later edits kept).
        let merged = match (p.ends_with(".xml"), &before, &after, &now) {
            (true, Some(b), Some(x), Some(n)) => match (fdl_core::file_diff::page(p, x), fdl_core::file_diff::page(p, n), fdl_core::file_diff::page(p, b)) {
                (Some(base), Some(ours), Some(theirs)) => match fdl_core::merge::merge3(&base, &ours, &theirs) { fdl_core::merge::Merge::Clean(d) => Some(fdl_core::docxml::serialize(&d).into_bytes()), _ => None },
                _ => None,
            },
            _ => None,
        };
        match merged { Some(m) => { writes.push((p.clone(), Some(m))); put.push(p.clone()) } None => left.push(p.clone()) }
    }
    let dry = a.has("dry-run");
    if !dry && !writes.is_empty() {
        if let Some(l) = fdl_core::writers::library_of(&h.link.path) { fdl_core::writers::watch(&h.link.path, &l) }
        let dir = fdl_core::remote::engine::Dir(h.link.path.clone());
        for (p, b) in &writes {
            match b { Some(b) => fdl_core::remote::engine::Folder::write(&dir, p, b), None => fdl_core::remote::engine::Folder::remove(&dir, p) }.map_err(crate::sync::err)?;
        }
        fdl_core::writers::flush(&h.link.path);
        let r = run(&home)?;
        let mut t = String::new();
        crate::sync::sync_one(&r, &h.link, &mut t)?;
    }
    let range = if first == last { h.commits[last].id[..12].to_string() } else { format!("{}..{}", &h.commits[first].id[..12], &h.commits[last].id[..12]) };
    if a.has("json") { *out += &format!("{}\n", json!({ "reverted": range, "put_back": put, "changed_since": left, "dry_run": dry })); return Ok(()) }
    if put.is_empty() && left.is_empty() { *out += &format!("nothing to undo: {range} is undone already\n"); return Ok(()) }
    for p in &put { *out += &format!("{}\t{p}\n", if dry { "would undo" } else { "undid" }); }
    for p in &left { *out += &format!("changed since, left as it is\t{p}\n"); }
    if !left.is_empty() { *out += "hint: --take PATH undoes one anyway (the later changes to it are lost; they stay in the history)\n"; }
    if !dry && !put.is_empty() { *out += &format!("undid {range}; the undoing went up as a new change\n"); }
    Ok(())
}
