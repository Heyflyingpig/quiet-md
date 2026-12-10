use super::*;
use std::cell::RefCell;

/// A history in memory: (commit, files as path → contents; None contents = gone from the source).
#[derive(Default)]
pub(crate) struct Fake { commits: RefCell<Vec<(Commit, BTreeMap<String, Option<Vec<u8>>>)>> }

impl Fake {
    pub(crate) fn add(&self, id: &str, files: &[(&str, Option<&str>)]) {
        let c = Commit { id: id.into(), time_ms: 1_765_000_000_000 + self.commits.borrow().len() as u64 * 60_000, author: "Claude Code".into(), device: "dev1".into(), device_name: "公司电脑".into(), message: format!("改 {id}") };
        self.commits.borrow_mut().push((c, files.iter().map(|(p, b)| (p.to_string(), b.map(|s| s.as_bytes().to_vec()))).collect()));
    }
}

fn sha(b: &[u8]) -> String { crate::sync_base::blob_sha(b) }

impl Source for Fake {
    fn commits(&self) -> Result<Vec<Commit>> { Ok(self.commits.borrow().iter().map(|c| c.0.clone()).collect()) }
    fn files(&self, commit: &str) -> Result<BTreeMap<String, String>> {
        let all = self.commits.borrow();
        let (_, f) = all.iter().find(|c| c.0.id == commit).unwrap();
        // A gone file still has its id: the fake names it by a stand-in content.
        Ok(f.iter().map(|(p, b)| (p.clone(), if p.ends_with('/') { String::new() } else { sha(b.as_deref().unwrap_or(format!("gone {p}").as_bytes())) })).collect())
    }
    fn blobs(&self, shas: &[String]) -> Result<HashMap<String, Vec<u8>>> {
        let mut out = HashMap::new();
        for (_, f) in self.commits.borrow().iter() { for b in f.values().flatten() { if shas.contains(&sha(b)) { out.insert(sha(b), b.clone()); } } }
        Ok(out)
    }
}

fn log(dest: &Path) -> Vec<(String, String, String)> {
    let repo = gix::open(dest).unwrap();
    let mut id = repo.find_reference("refs/heads/main").unwrap().into_fully_peeled_id().unwrap().detach();
    let mut out = vec![];
    loop {
        let c = repo.find_commit(id).unwrap();
        let msg = c.message_raw_sloppy().to_string();
        out.push((source_of(&msg).unwrap().to_string(), c.author().unwrap().name.to_string(), c.committer().unwrap().name.to_string()));
        match c.parent_ids().next() { Some(p) => id = p.detach(), None => break }
    }
    out
}

#[test]
fn a_history_becomes_git_commits_and_a_working_tree() {
    let f = Fake::default();
    f.add("c1", &[("周报.md", Some("一")), ("资料/空/", None)]);
    f.add("c2", &[("周报.md", Some("一\n二")), ("资料/图.txt", Some("x"))]);
    let dir = crate::vfs::temp_dir().join(format!("quiet-export-{}", uuid::Uuid::new_v4().simple()));
    let o = export(&f, &dir, &Options::default()).unwrap();
    assert_eq!(o.added, 2);
    assert_eq!(log(&dir), vec![("c2".into(), "Claude Code".into(), "公司电脑".into()), ("c1".into(), "Claude Code".into(), "公司电脑".into())]);
    assert_eq!(std::fs::read_to_string(dir.join("周报.md")).unwrap(), "一\n二");
    assert_eq!(std::fs::read_to_string(dir.join("资料/图.txt")).unwrap(), "x");
    assert!(dir.join(".git/index").exists());
    assert_eq!(std::fs::read_to_string(dir.join(".git/HEAD")).unwrap().trim(), "ref: refs/heads/main");
    // The first commit had the empty folder, kept by a `.gitkeep`.
    let repo = gix::open(&dir).unwrap();
    let first = repo.find_commit(repo.find_reference("refs/heads/main").unwrap().into_fully_peeled_id().unwrap().detach()).unwrap().parent_ids().next().unwrap().detach();
    assert!(flatten(&repo, repo.find_commit(first).unwrap().tree_id().unwrap().detach()).unwrap().contains_key("资料/空/.gitkeep"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_later_export_appends_and_leaves_local_changes() {
    let f = Fake::default();
    f.add("c1", &[("a.md", Some("1")), ("b.md", Some("1"))]);
    let dir = crate::vfs::temp_dir().join(format!("quiet-export-{}", uuid::Uuid::new_v4().simple()));
    export(&f, &dir, &Options::default()).unwrap();
    std::fs::write(dir.join("b.md"), "mine").unwrap();
    f.add("c2", &[("a.md", Some("2")), ("b.md", Some("2"))]);
    let o = export(&f, &dir, &Options::default()).unwrap();
    assert_eq!(o.added, 1);
    assert_eq!(o.kept, vec!["b.md".to_string()]);
    assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "2");
    assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(), "mine");
    assert_eq!(export(&f, &dir, &Options::default()).unwrap().added, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_exports_of_one_history_make_the_same_commits() {
    let f = Fake::default();
    f.add("c1", &[("a.md", Some("1"))]);
    f.add("c2", &[("a.md", Some("2")), ("gone.png", None)]);
    f.add("c3", &[("a.md", Some("3"))]);
    let base = crate::vfs::temp_dir().join(format!("quiet-export-{}", uuid::Uuid::new_v4().simple()));
    let bare = Options { checkout: false, ..Options::default() };
    let x = export(&f, &base.join("x.git"), &bare).unwrap();
    let y = export(&f, &base.join("y"), &Options::default()).unwrap();
    assert_eq!(x.head, y.head);
    // c2 lost a file's contents: left out, c3 follows c1.
    assert_eq!(x.incomplete, vec!["c2".to_string()]);
    assert_eq!(log(&base.join("x.git")).iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["c3", "c1"]);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn big_files_can_stay_out() {
    let f = Fake::default();
    f.add("c1", &[("a.md", Some("small")), ("big.bin", Some("0123456789"))]);
    let dir = crate::vfs::temp_dir().join(format!("quiet-export-{}", uuid::Uuid::new_v4().simple()));
    let o = export(&f, &dir, &Options { max_file: Some(8), checkout: false, ..Options::default() }).unwrap();
    assert_eq!(o.too_big, vec![("big.bin".to_string(), 10)]);
    let repo = gix::open(&dir).unwrap();
    let t = repo.find_commit(ObjectId::from_hex(o.head.unwrap().as_bytes()).unwrap()).unwrap().tree_id().unwrap().detach();
    assert_eq!(flatten(&repo, t).unwrap().keys().collect::<Vec<_>>(), ["a.md"]);
    let _ = std::fs::remove_dir_all(&dir);
}
