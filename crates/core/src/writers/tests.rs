use super::*;
use crate::model::{Block, Document, RichText};
use crate::provenance::{Actor, ActorKind, as_actor};
use crate::store::Store;

fn ops(list: &[Op2]) -> Vec<(Op2, u64)> { list.iter().cloned().enumerate().map(|(i, o)| (o, i as u64 + 1)).collect() }
fn w(p: &str) -> Op2 { Op2::Write(p.into()) }

#[test]
fn agents_are_noted_and_quiets_own_saves_join_them() {
    let mut n = Notes::new();
    apply(&mut n, &ops(&[w("a.md"), w("b/c.md"), Op2::Rename("b".into(), "d".into())]), Some(("Codex", "r1")));
    assert_eq!(n["a.md"].by, "Codex");
    assert!(n["b"].gone && !n["d"].gone && n.contains_key("d/c.md") && !n.contains_key("b/c.md"));
    apply(&mut n, &ops(&[w("a.md"), w("mine.md"), Op2::Rename("d".into(), "e".into())]), None);
    assert!(n["a.md"].yours && n["a.md"].by == "Codex", "your save over an agent's change: both wrote it");
    assert!(!n.contains_key("mine.md"), "a file only you wrote isn't noted");
    assert!(n.contains_key("e/c.md") && n.contains_key("e") && !n.contains_key("d"), "a rename of yours carries the agent's notes along");
    apply(&mut n, &ops(&[Op2::Remove("e".into())]), Some(("Claude Code", "r2")));
    assert!(n["e"].gone && !n.contains_key("e/c.md"));
}

#[test]
fn the_trailer_names_each_writer_and_batch_and_reads_back() {
    let mut n = Notes::new();
    apply(&mut n, &ops(&[w("x y.md"), w("z.md")]), Some(("Claude Code", "r1")));
    apply(&mut n, &ops(&[w("q.md")]), Some(("Codex", "r2")));
    apply(&mut n, &ops(&[Op2::Rename("old".into(), "dir".into())]), Some(("Codex", "r2")));
    let paths: Vec<String> = ["x y.md", "z.md", "q.md", "dir/in.md", "mine.md"].map(String::from).to_vec();
    let t = trailer(&n, &paths);
    assert_eq!(t, "Quiet-By: Claude Code\tr1\tx y.md\tz.md\nQuiet-By: Codex\tr2\tq.md\tdir/in.md\n");
    let back = parse(&format!("周报\n\n{t}"));
    assert_eq!(back[0], ("Claude Code".into(), "r1".into(), vec!["x y.md".into(), "z.md".into()]));
    assert_eq!(crate::remote::cloud::history::by(&t), "Claude Code");
    forget(&mut n, &paths, 1);
    assert!(n.contains_key("z.md") && !n.contains_key("x y.md"), "a note made after the commit began stays");
    forget(&mut n, &paths, u64::MAX);
    assert!(n.keys().all(|k| k == "old"), "{n:?}");
}

#[test]
fn notes_have_a_ceiling() {
    let mut n = Notes::new();
    let many: Vec<Op2> = (0..MAX + 5).map(|i| w(&format!("f{i}.md"))).collect();
    apply(&mut n, &ops(&many), Some(("Codex", "")));
    assert_eq!(n.len(), MAX);
    assert!(!n.contains_key("f0.md") && n.contains_key(&format!("f{}.md", MAX + 4)));
}

/// A big move past the ceiling is cut down in one go, not one search per note.
#[test]
fn thirty_thousand_notes_are_cut_to_the_ceiling_at_once() {
    let mut n = Notes::new();
    let many: Vec<Op2> = (0..30_000).map(|i| w(&format!("d/f{i}.md"))).collect();
    let started = std::time::Instant::now();
    apply(&mut n, &ops(&many), Some(("Codex", "")));
    apply(&mut n, &ops(&[Op2::Rename("d".into(), "e".into())]), Some(("Codex", "")));
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    assert_eq!(n.len(), MAX);
    assert!(n.keys().filter(|k| k.starts_with("e/")).count() >= MAX - 2, "the move carried them");
}

/// What Quiet's own saves change: a noted file, or a folder holding one; nothing else.
#[test]
fn quiets_own_saves_affect_only_noted_files() {
    let mut n = Notes::new();
    apply(&mut n, &ops(&[w("a.md"), w("b/c.md"), w("bb.md")]), Some(("Codex", "")));
    let mine = |o: Op2| affects(&n, &[(o, 9)]);
    assert!(mine(w("a.md")) && mine(Op2::Remove("b".into())) && mine(Op2::Rename("b/c.md".into(), "x.md".into())));
    assert!(!mine(w("z.md")) && !mine(Op2::Remove("b/d".into())) && !mine(Op2::Rename("bbb".into(), "y".into())) && !mine(Op2::Remove("a".into())));
    apply(&mut n, &ops(&[w("a.md")]), None);
    assert!(!affects(&n, &[(w("a.md"), 9)]), "marked yours already");
}

/// What a save in Quiet costs with 20,000 notes kept (`cargo test --release -- --ignored --nocapture writers_flush_cost`).
#[test]
#[ignore]
fn writers_flush_cost() {
    let dir = crate::vfs::temp_dir().join(format!("quiet-writers-cost-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = format!("cost-{}", uuid::Uuid::new_v4().simple());
    let mut n = Notes::new();
    apply(&mut n, &ops(&(0..MAX).map(|i| w(&format!("项目/文档 {i}.xml"))).collect::<Vec<_>>()), Some(("Claude Code", "abc123def456")));
    save(&lib, n);
    watch(&dir, &lib);
    let page = dir.join("我的页面.xml");
    let round = || { crate::vfs::write(&page, "<p/>").unwrap(); flush(&dir); };
    round();
    let k = 200;
    let t = std::time::Instant::now();
    for _ in 0..k { round() }
    let with = t.elapsed() / k;
    let bare = std::time::Instant::now();
    for _ in 0..k { unrecorded(|| crate::vfs::write(&page, "<p/>")).unwrap(); }
    let bare = bare.elapsed() / k;
    // As it was: the whole file read and parsed, copied and compared each save.
    let t = std::time::Instant::now();
    for _ in 0..20 { let a: Notes = serde_json::from_slice(&std::fs::read(file(&lib)).unwrap()).unwrap(); let b = a.clone(); assert_eq!(a, b); }
    let old = t.elapsed() / 20;
    eprintln!("save with {MAX} notes: {with:?} (write alone {bare:?}); reading them each time took {old:?}");
    ROOTS.lock().unwrap().retain(|r| r.dir != dir);
    let _ = std::fs::remove_file(file(&lib));
    let _ = std::fs::remove_dir_all(&dir);
}

fn doc(title: &str, text: &str) -> Document { Document { title: RichText::plain(title), blocks: vec![Block::text(text)], ..Default::default() } }

/// Through the library: making, renaming, moving and saving as an agent are noted
/// under its name; Quiet's own save takes the note away.
#[test]
fn a_librarys_writes_are_noted_by_who_made_them() {
    let dir = crate::vfs::temp_dir().join(format!("quiet-writers-{}", uuid::Uuid::new_v4()));
    let mut s = Store::open_at(dir.clone()).unwrap();
    let lib = s.library_id();
    let agent = || Actor::new(ActorKind::Cli, "Claude Code");
    let a = as_actor(agent(), || s.create_from(&doc("周报", "一"))).unwrap();
    let rel = |s: &Store, id: &str| s.file_path(id).unwrap().strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
    let r1 = rel(&s, &a);
    let n = load(&lib);
    assert_eq!(n.get(&r1).map(|n| (n.by.as_str(), n.gone)), Some(("Claude Code", false)), "{n:?}");
    assert!(n.keys().all(|k| !k.starts_with(".quiet") && !k.ends_with(".tmp")), "{n:?}");
    as_actor(agent(), || s.rename(&a, "月报")).unwrap();
    let r2 = rel(&s, &a);
    let n = load(&lib);
    assert!(n[&r1].gone && !n[&r2].gone && r1 != r2, "{n:?}");
    let f = as_actor(agent(), || s.create_folder("项目", None)).unwrap();
    as_actor(agent(), || s.set_parent(&a, Some(&f))).unwrap();
    let r3 = rel(&s, &a);
    let n = load(&lib);
    assert_eq!(note_for(&n, &r3).map(|n| (n.by.as_str(), n.gone)), Some(("Claude Code", false)), "{r3}: {n:?}");
    // Your save over it: yours too, and no longer the agent's alone (`last_writer`); an agent's save makes it theirs again.
    s.save_editor(&a, &doc("月报", "你写的")).unwrap();
    assert!(load(&lib)[&r3].yours && last_writer(&lib, &r3).is_none(), "{:?}", load(&lib));
    assert_eq!(parse(&trailer(&load(&lib), std::slice::from_ref(&r3))).into_iter().map(|l| l.0).collect::<Vec<_>>(), ["Claude Code", "你"]);
    as_actor(Actor::new(ActorKind::Mcp, "Codex"), || s.save_editor(&a, &doc("月报", "Codex 写的"))).unwrap();
    assert_eq!(last_writer(&lib, &r3).as_deref(), Some("Codex"));
    let t = trailer(&load(&lib), std::slice::from_ref(&r3));
    assert!(t.starts_with("Quiet-By: Codex\t"), "{t}");
    // A data table SQLite writes itself (past vfs) is noted too.
    let tb = as_actor(agent(), || s.create_table_in("清单", &crate::table::Base::blank_seeded(0, 1), None)).unwrap();
    let rt = rel(&s, &tb);
    assert_eq!(last_writer(&lib, &rt).as_deref(), Some("Claude Code"), "{rt}: {:?}", load(&lib));
    // Sync's writes say nothing.
    let other = dir.join("from another device.md");
    unrecorded(|| crate::vfs::write(&other, "x")).unwrap();
    as_actor(agent(), || s.save_editor(&a, &doc("月报", "再改"))).unwrap();
    assert!(!load(&lib).contains_key("from another device.md"));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(file(&lib));
}
