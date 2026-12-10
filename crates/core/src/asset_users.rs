//! Which documents use a picture or an attachment (云端空间's 用在《…》, docs/design/cloud-space.md):
//! the folder's documents are read once and each listed file is looked for by name, the way
//! `Store::unused_assets_at` matches one (a name, or an attachment's `files/<id>/` id; the ways a name is
//! written down undone first). Only the documents of the folder itself: not its 回收站 or history, which
//! is what keeps a file "in use" there but not what a person means by "used in". Nothing is written.

use crate::vfs::KindExt as _;
use std::collections::BTreeMap;
use std::path::Path;

/// For each of `paths` (relative to `root`, as the cloud lists them), the documents that mention it,
/// relative to `root` and sorted; files no document mentions are left out. A folder that can't be read is skipped.
pub fn asset_users(root: &Path, paths: &[String]) -> BTreeMap<String, Vec<String>> {
    // What a reference holds: an attachment's id, else the file's name.
    let key = |p: &str| -> String {
        let parts: Vec<&str> = p.split('/').collect();
        let n = parts.len();
        if n >= 3 && parts[n - 3] == "files" { parts[n - 2].to_string() } else { parts[n - 1].to_string() }
    };
    let needles: Vec<(String, String)> = paths.iter().map(|p| (p.clone(), key(p))).filter(|(_, k)| k.len() >= 3).collect();
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if needles.is_empty() { return out }
    let mut docs = vec![];
    walk(root, root, &mut docs);
    docs.sort();
    for rel in docs {
        let full = root.join(&rel);
        // A document doesn't use itself.
        let text = if rel.ends_with(".sqlite") { table_text(&full) } else { crate::vfs::read(&full).ok().map(|b| String::from_utf8_lossy(&b).into_owned()) };
        let Some(text) = text else { continue };
        let mut loose: Option<String> = None;
        for (path, name) in &needles {
            if *path == rel { continue }
            let hit = text.contains(name.as_str()) || loose.get_or_insert_with(|| decoded(&text)).contains(name.as_str());
            if hit { out.entry(path.clone()).or_default().push(rel.clone()) }
        }
    }
    out
}

/// The documents under `dir` (relative to `root`): what a folder lists, not `.quiet/`, asset folders or what a scan skips.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = crate::vfs::read_dir(dir) else { return };
    let entries: Vec<_> = rd.flatten().collect();
    let names: Vec<String> = entries.iter().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
    let parent = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    for e in entries {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        let Ok(t) = e.file_type() else { continue };
        if t.fs_is_dir() {
            if name.starts_with('.') || crate::shown::skips_dir(&name, parent, &names) { continue }
            walk(root, &e.path(), out);
        } else if t.fs_is_file() && crate::shown::kind_of_name(&name).is_some() && let Ok(rel) = e.path().strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"))
        }
    }
}

fn table_text(path: &Path) -> Option<String> {
    #[cfg(not(target_family = "wasm"))]
    return crate::table::sqlite::all_text(path).ok();
    #[cfg(target_family = "wasm")]
    { let _ = path; None }
}

/// A document's text with Markdown's percent-encoding and backslashes and DocxXML's entities undone (as `store`'s own).
fn decoded(text: &str) -> String {
    let unescaped = text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let b = unescaped.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |at: usize| b.get(at).and_then(|&c| (c as char).to_digit(16)).map(|d| d as u8);
        match (b[i], hex(i + 1), hex(i + 2), b.get(i + 1)) {
            (b'%', Some(h), Some(l), _) => { out.push(h << 4 | l); i += 3 }
            (b'\\', _, _, Some(&c)) if c.is_ascii_punctuation() => { out.push(c); i += 2 }
            (c, ..) => { out.push(c); i += 1 }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One file of a top-level folder's asset folder (#586, 图片与附件): `name` as `Store::unused_assets_at`
/// lists it (`a.png`, or an attachment's `files/<id>/<name>`), where it is, its size and last change.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetFile { pub name: String, pub path: std::path::PathBuf, pub bytes: u64, pub modified: u64 }

/// What `root`'s asset folder holds, the newest first: its pictures and the attachments in `files/<id>/`;
/// not the 数据表 kept beside them nor SQLite's or the system's own files. Nothing is written.
pub fn asset_files(root: &Path) -> Vec<AssetFile> {
    let dir = crate::store::Store::assets_in(root);
    let mut out = vec![];
    // by path: the web's entries are its own type, not std's
    let mut take = |name: String, path: std::path::PathBuf| {
        let Ok(m) = crate::vfs::metadata(&path) else { return };
        let modified = crate::vfs::file_times(&path).map_or(0, |(_, changed)| changed);
        out.push(AssetFile { name, path, bytes: m.len(), modified });
    };
    let Ok(rd) = crate::vfs::read_dir(&dir) else { return vec![] };
    for e in rd.flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        let Ok(t) = e.file_type() else { continue };
        if name == "files" && t.fs_is_dir() {
            for d in crate::vfs::read_dir(e.path()).into_iter().flatten().flatten() {
                let Some(id) = d.file_name().to_str().map(str::to_string) else { continue };
                if id.starts_with('.') || !d.file_type().is_ok_and(|t| t.fs_is_dir()) { continue }
                for f in crate::vfs::read_dir(d.path()).into_iter().flatten().flatten() {
                    let Some(n) = f.file_name().to_str().map(str::to_string) else { continue };
                    if !n.starts_with('.') && f.file_type().is_ok_and(|t| t.fs_is_file()) { take(format!("files/{id}/{n}"), f.path()) }
                }
            }
        } else if t.fs_is_file() && !name.starts_with('.') && !name.ends_with(".sqlite") && !["-journal", "-wal", "-shm"].iter().any(|s| name.ends_with(s)) {
            take(name, e.path())
        }
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_documents_that_name_a_file() {
        let d = std::env::temp_dir().join(format!("fdl-test-asset-users-{}", uuid::Uuid::new_v4()));
        let r = d.as_path();
        std::fs::create_dir_all(r.join(".assets/files/abc123")).unwrap();
        std::fs::create_dir_all(r.join("方案")).unwrap();
        std::fs::create_dir_all(r.join(".quiet/trash")).unwrap();
        std::fs::write(r.join("a.md"), "![](.assets/6191bdf9-atlas%20map.png)").unwrap();
        std::fs::write(r.join("方案/b.xml"), "<img src=\"../.assets/files/abc123/r&amp;d.pdf\"/>").unwrap();
        std::fs::write(r.join(".quiet/trash/c.md"), "6191bdf9-atlas map.png").unwrap();
        std::fs::write(r.join("notes.txt"), "6191bdf9-atlas map.png").unwrap();
        let got = asset_users(r, &[".assets/6191bdf9-atlas map.png".into(), ".assets/files/abc123/r&d.pdf".into(), ".assets/none.png".into()]);
        assert_eq!(got.get(".assets/6191bdf9-atlas map.png"), Some(&vec!["a.md".to_string()]));
        assert_eq!(got.get(".assets/files/abc123/r&d.pdf"), Some(&vec!["方案/b.xml".to_string()]));
        assert!(!got.contains_key(".assets/none.png"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #586: the pictures and attachments, newest first, as the sweep names them; not a 数据表 or what SQLite or the system keeps.
    #[test]
    fn a_folder_lists_its_pictures_and_attachments() {
        let root = std::env::temp_dir().join(format!("quiet-assets-{}", std::process::id()));
        let assets = crate::store::Store::assets_in(&root);
        std::fs::create_dir_all(assets.join("files/abc123")).unwrap();
        for (n, b) in [("a.png", 3), ("t.sqlite", 1), ("t.sqlite-wal", 1), (".DS_Store", 1), ("files/abc123/report.pdf", 5), ("files/abc123/.hidden", 1)] {
            std::fs::write(assets.join(n), vec![0u8; b]).unwrap();
        }
        let names: Vec<(String, u64)> = super::asset_files(&root).into_iter().map(|f| (f.name, f.bytes)).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, vec![("a.png".to_string(), 3), ("files/abc123/report.pdf".to_string(), 5)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
