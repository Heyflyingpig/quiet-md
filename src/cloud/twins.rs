//! A cloud folder that came down beside a folder of its name as `<name> (2)` (a phone an older
//! build had given a 「Quiet Notes」 of guides showed the account's 「Quiet Notes」 so). When
//! everything in the folder left here is also in the cloud's, byte for byte, or is one of the
//! bundled guides as seeded, the two are one: the folder here is put away where it can be had
//! back (`guides::put_away`) and the cloud's takes its name. Anything else in it, and both stay,
//! with a note saying which is which ([`compare`], `Workspace::merge_cloud_twin`).

use fdl_core::remote::cloud::local::Link;
use fdl_core::vfs::{self, PathExt as _};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What the folder left here holds against the cloud's.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Twin {
    /// Nothing the cloud's lacks: putting it away loses nothing.
    Same,
    /// These (relative paths) are only here, or differ from the cloud's.
    Differs(Vec<String>),
}

/// `<name> (n)` → `<name>`, for a folder named as a cloud folder that found its name taken.
pub(crate) fn base_name(name: &str) -> Option<&str> {
    let (base, n) = name.strip_suffix(')')?.rsplit_once(" (")?;
    (!base.trim().is_empty() && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) && n != "0" && n != "1").then_some(base)
}

/// The cloud folders (of `synced`, every link `links`) that came down as `<name> (n)` beside an
/// unsynced folder `<name>`, `<name>` being the library's own (`names`, by library; not a folder
/// someone named 「… (2)」): (its link, `<name>`, the other folder). Each looked at once (`seen`),
/// and only once the account's folders are known (a library with no name yet waits).
pub(crate) fn pairs(links: &[Link], synced: &[Link], names: &HashMap<String, String>, seen: &mut HashSet<String>) -> Vec<(Link, String, PathBuf)> {
    let mut out = vec![];
    for link in synced {
        let Some(cloud_name) = names.get(&link.library) else { continue };
        if !seen.insert(link.key.clone()) { continue }
        let Some(base) = link.path.file_name().and_then(|n| n.to_str()).and_then(base_name).map(str::to_string) else { continue };
        if cloud_name.trim() != base { continue }
        let other = link.path.with_file_name(&base);
        if !other.fs_is_dir() || links.iter().any(|l| l.path == other) { continue }
        out.push((link.clone(), base, other));
    }
    out
}

/// Whether `rel` (in the folder left here) is the app's own and not anything the person wrote: its
/// records (`.quiet/` but the 回收站 and 评论, which are pages and words), thumbnails, system litter.
fn own(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini" | ".guides-pending") || name.ends_with(".tmp") { return true }
    if rel == ".assets/thumbs" || rel.starts_with(".assets/thumbs/") { return true }
    match rel.strip_prefix(".quiet") {
        // the folder itself is walked: its 回收站 and 评论 count
        Some("") => false,
        Some(r) if r.starts_with('/') => !(r.starts_with("/trash/") || r == "/trash" || r.starts_with("/comments/") || r == "/comments"),
        _ => false,
    }
}

/// [`Twin`] of `local` against `cloud`: each file of `local` (but [`own`]'s) is in `cloud` at the
/// same place with the same bytes, or is a bundled guide (either language) as this build seeds
/// it; each empty folder is in `cloud` too. A file that can't be read counts as differing.
pub(crate) fn compare(local: &Path, cloud: &Path) -> Twin {
    let mut bundle: std::collections::HashMap<&str, Vec<std::borrow::Cow<'static, [u8]>>> = Default::default();
    for (n, b) in crate::guides::import_files(false).into_iter().chain(crate::guides::import_files(true)) { bundle.entry(n).or_default().push(b) }
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf, bool)>) {
        let Ok(rd) = vfs::read_dir(dir) else { out.push((rel.to_string(), dir.to_path_buf(), false)); return };
        let mut any = false;
        for e in rd.flatten() {
            any = true;
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if own(&r) { continue }
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_symlink()) { out.push((r, p, false)); continue }
            if p.fs_is_dir() { walk(&p, &r, out) } else { out.push((r, p, false)) }
        }
        // an empty folder of the person's: the cloud's must have it too
        if !any && !rel.is_empty() && !rel.split('/').any(|p| p.starts_with('.')) { out.push((rel.to_string(), dir.to_path_buf(), true)) }
    }
    let mut found = vec![];
    walk(local, "", &mut found);
    let mut differs = vec![];
    for (rel, path, empty_dir) in found {
        let theirs = cloud.join(&rel);
        let same = if empty_dir { theirs.fs_is_dir() } else {
            match vfs::read(&path) {
                Ok(mine) => vfs::read(&theirs).is_ok_and(|t| t == mine) || bundle.get(rel.as_str()).is_some_and(|v| v.iter().any(|g| **g == *mine)),
                Err(_) => false,
            }
        };
        if !same { differs.push(rel) }
    }
    if differs.is_empty() { Twin::Same } else { Twin::Differs(differs) }
}

/// Pairs told about already (both kept, the folders differ): the note comes once for what
/// differs, and again only if that changes. `<cloud data>/cloud/twins.json`.
fn told_file() -> PathBuf { fdl_core::remote::cloud::local::Home::new().data.join("cloud").join("twins.json") }

fn stamp(local: &Path, cloud: &Path, differs: &[String]) -> String { format!("{}\n{}\n{}", local.display(), cloud.display(), differs.join("\n")) }

pub(crate) fn told(local: &Path, cloud: &Path, differs: &[String]) -> bool {
    let s = stamp(local, cloud, differs);
    vfs::read(told_file()).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok()).is_some_and(|v| v.contains(&s))
}

pub(crate) fn set_told(local: &Path, cloud: &Path, differs: &[String]) {
    let p = told_file();
    let mut v: Vec<String> = vfs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let prefix = format!("{}\n{}\n", local.display(), cloud.display());
    v.retain(|s| !s.starts_with(&prefix));
    v.push(stamp(local, cloud, differs));
    if let Some(d) = p.parent() { let _ = vfs::create_dir_all(d); }
    let _ = vfs::write(&p, serde_json::to_vec(&v).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(what: &str) -> PathBuf {
        let p = vfs::temp_dir().join(format!("qmd-twins-{what}-{}", uuid::Uuid::new_v4()));
        vfs::create_dir_all(&p).unwrap();
        p
    }
    fn w(root: &Path, rel: &str, b: &[u8]) { let p = root.join(rel); vfs::create_dir_all(p.parent().unwrap()).unwrap(); vfs::write(p, b).unwrap(); }

    #[test]
    fn names_a_cloud_folder_takes_when_its_own_is_taken() {
        assert_eq!(base_name("Quiet Notes (2)"), Some("Quiet Notes"));
        assert_eq!(base_name("笔记 (12)"), Some("笔记"));
        for n in ["Quiet Notes", "Quiet Notes (1)", "Quiet Notes (x)", " (2)", "Notes ()", "Notes(2)"] { assert_eq!(base_name(n), None, "{n}") }
    }

    /// Only `X (2)` beside an unsynced `X`, X the library's name, once each, once its name is known.
    #[test]
    fn a_cloud_folder_beside_its_namesake_is_looked_at_once() {
        let docs = temp("docs");
        for d in ["Quiet Notes", "Quiet Notes (2)", "Work", "Work (2)", "Mine (2)", "Mine", "Gone (2)"] { vfs::create_dir_all(docs.join(d)).unwrap() }
        let link = |k: &str, d: &str, lib: &str| Link { key: k.into(), path: docs.join(d), library: lib.into(), merge: false, paused: false, apart: false };
        let links = vec![link("a", "Quiet Notes (2)", "L1"), link("b", "Work (2)", "L2"), link("c", "Work", "L3"), link("d", "Mine (2)", "L4"), link("e", "Gone (2)", "L5")];
        let names: HashMap<String, String> = [("L1", "Quiet Notes"), ("L2", "Work"), ("L3", "Work"), ("L4", "Mine (2)"), ("L5", "Gone")].into_iter().map(|(a, b)| (a.into(), b.into())).collect();
        let mut seen = HashSet::new();
        // Not known yet: waits, not marked seen.
        assert!(pairs(&links, &links[..1], &HashMap::new(), &mut seen).is_empty());
        assert!(seen.is_empty());
        let got = pairs(&links, &links, &names, &mut seen);
        // Work (2): its namesake syncs (another library); Mine (2): the library is named so; Gone (2): no namesake.
        assert_eq!(got.iter().map(|(l, b, o)| (l.key.as_str(), b.as_str(), o.clone())).collect::<Vec<_>>(), [("a", "Quiet Notes", docs.join("Quiet Notes"))]);
        assert!(pairs(&links, &links, &names, &mut seen).is_empty(), "once a run");
        let _ = vfs::remove_dir_all(docs);
    }

    /// Only a folder whose every file the cloud's has as it is (or a guide as seeded) is the same;
    /// a word changed, a file or an empty folder only here, a page in its 回收站: both stay.
    #[test]
    fn a_folder_is_the_cloud_ones_only_when_nothing_would_be_lost() {
        let (here, cloud) = (temp("here"), temp("cloud"));
        // The guides as seeded here (the cloud has none of them), and the person's notes in both.
        crate::guides::initialize(&here, false).unwrap();
        for root in [&here, &cloud] {
            w(root, "周报.md", b"same");
            w(root, ".assets/p.png", b"\x89PNG");
            vfs::create_dir_all(root.join("空")).unwrap();
        }
        // The app's own: its records, thumbnails, litter.
        w(&here, ".quiet/meta/dev/07.json", b"{}");
        w(&here, ".assets/thumbs/a/b.png", b"t");
        w(&here, ".DS_Store", b"x");
        vfs::create_dir_all(here.join(".quiet/trash")).unwrap();
        assert_eq!(compare(&here, &cloud), Twin::Same);
        // A word changed.
        w(&here, "周报.md", b"same, edited");
        assert_eq!(compare(&here, &cloud), Twin::Differs(vec!["周报.md".into()]));
        w(&here, "周报.md", b"same");
        // A guide edited here: the person's words now.
        let guide = vfs::read_dir(&here).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "xml")).expect("a guide");
        let was = vfs::read(&guide).unwrap();
        vfs::write(&guide, [was.as_slice(), b" "].concat()).unwrap();
        assert!(matches!(compare(&here, &cloud), Twin::Differs(v) if v.len() == 1));
        vfs::write(&guide, &was).unwrap();
        // A file only here; an empty folder only here; a page in the 回收站.
        w(&here, "新.md", b"n");
        assert_eq!(compare(&here, &cloud), Twin::Differs(vec!["新.md".into()]));
        vfs::remove_file(here.join("新.md")).unwrap();
        vfs::create_dir_all(here.join("只在这里")).unwrap();
        assert_eq!(compare(&here, &cloud), Twin::Differs(vec!["只在这里".into()]));
        vfs::remove_dir_all(here.join("只在这里")).unwrap();
        w(&here, ".quiet/trash/x/old.md", b"deleted page");
        assert_eq!(compare(&here, &cloud), Twin::Differs(vec![".quiet/trash/x/old.md".into()]));
        // The cloud's 回收站 has it too: nothing lost.
        w(&cloud, ".quiet/trash/x/old.md", b"deleted page");
        assert_eq!(compare(&here, &cloud), Twin::Same);
        for d in [here, cloud] { let _ = vfs::remove_dir_all(d); }
    }
}
