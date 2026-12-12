//! Child pages (#357) without a second kind of tree: a folder holding a
//! document of its own name (`方案/方案.xml`) is that document with the
//! rest of the folder as its child pages. Only documents take child pages: a
//! Markdown file is a file of its own, so `方案/方案.md` is a plain file in a
//! plain folder. One more file is its folder's own: a 数据表 with 笔记 columns
//! lives with its notes (`书单/书单.sqlite`, `Store::table_folder`), and shows
//! as the table with the notes under it; where a folder holds both, the
//! document is the one. The rule is read
//! from the disk only, nothing about it is kept in the index, so a library
//! moved there by v0.1.11 (`migrate::pages_to_folders`), copied in from
//! elsewhere or made by hand reads the same way. 新建子文档 under a document
//! that is not one yet puts it in a folder of its name first.

use super::*;
use crate::model::{BlockId, BlockKind};

fn promotion_path_free(path: &Path) -> std::io::Result<bool> {
    match path.fs_symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

/// A rollback journal or WAL belongs to the database at its original path.
fn check_table_sidecars(path: &Path) -> Result<()> {
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        anyhow::ensure!(promotion_path_free(Path::new(&sidecar))?, "数据库正在使用或有未恢复的日志：{}", path.display());
    }
    Ok(())
}

/// Whether `m` sits in a folder named like itself: a document (not a
/// Markdown file or a 画板) in the library, `X/X.xml`, or a 数据表, `X/X.sqlite`.
pub(super) fn note_shape(m: &Meta) -> bool {
    if m.folder.is_some() || m.local() || m.markdown || !(m.kind.is_doc() || m.kind == DocKind::Table) { return false; }
    let dir = parent_rel(&m.rel);
    !dir.is_empty() && stem_of(base_name(&m.rel)) == base_name(dir)
}

/// The listed folders get their 正文: its id, and its title, icon and last
/// change, which are the folder's on screen.
pub(super) fn mark_notes(notes: &HashMap<String, String>, out: &mut [Entry]) {
    if notes.is_empty() { return; }
    let by_id: HashMap<&str, usize> = out.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let picks: Vec<(usize, usize)> = notes.iter().filter_map(|(f, n)| Some((*by_id.get(f.as_str())?, *by_id.get(n.as_str())?))).collect();
    for (f, n) in picks {
        let (title, icon, modified, id, kind) = (out[n].title.clone(), out[n].icon.clone(), out[n].meta.modified, out[n].id.clone(), out[n].meta.kind);
        let e = &mut out[f];
        e.note = Some(id);
        // a table's folder is listed as the table (its glyph, named by its file)
        e.meta.kind = kind;
        e.title = title;
        e.icon = icon;
        e.meta.modified = e.meta.modified.max(modified);
    }
}

impl Store {
    /// Every folder's 正文 (folder id → document id).
    pub(super) fn folder_notes(&self) -> HashMap<String, String> {
        let mut out: HashMap<String, String> = HashMap::new();
        if self.flat { return HashMap::new(); }
        let dirs: HashMap<&str, &str> = self.index.iter().filter(|(_, m)| m.folder.is_some() && !m.local()).map(|(k, m)| (m.rel.as_str(), k.as_str())).collect();
        for (k, m) in &self.index {
            if !note_shape(m) { continue; }
            let Some(f) = dirs.get(parent_rel(&m.rel)) else { continue };
            if out.get(*f).is_none_or(|other| self.note_rank(k) < self.note_rank(other)) { out.insert(f.to_string(), k.clone()); }
        }
        out
    }

    /// Which of a folder's candidates is its 正文: the document before the 数据表, then by id.
    fn note_rank<'a>(&self, id: &'a str) -> (bool, &'a str) { (self.index.get(id).is_some_and(|m| !m.kind.is_doc()), id) }

    /// Folder `id`'s 正文, if it has one.
    pub fn note_of(&self, id: &str) -> Option<String> {
        let f = self.index.get(id).filter(|m| m.folder.is_some() && !m.local() && !self.flat)?;
        self.index.iter().filter(|(_, m)| m.parent.as_deref() == Some(id) && note_shape(m) && parent_rel(&m.rel) == f.rel).map(|(k, _)| k).min_by_key(|k| self.note_rank(k)).cloned()
    }

    /// The folder 数据表 `id` keeps its notes in, the table itself moved into
    /// one of its name first (`书单.sqlite` → `书单/书单.sqlite`) when it has
    /// none yet: its first 笔记 column asks for this. The folder takes the
    /// table's place and shows as the table; the move is recorded for 撤销.
    pub fn table_folder(&mut self, id: &str) -> Result<String> {
        anyhow::ensure!(!self.flat && self.index.get(id).is_some_and(|m| m.folder.is_none() && !m.local() && m.kind == DocKind::Table), "不是文档库里的数据库");
        match self.folder_of_note(id) { Some(f) => Ok(f), None => self.wrap_in_folder(id) }
    }

    /// The folder document `id` is the 正文 of.
    pub fn folder_of_note(&self, id: &str) -> Option<String> {
        let parent = self.index.get(id).filter(|m| note_shape(m))?.parent.clone()?;
        (self.note_of(&parent).as_deref() == Some(id)).then_some(parent)
    }

    /// Whether 新建子文档 can be offered under `id`: a document in the library
    /// (not a Markdown file, a 画板, a 数据表 or a 本机文件), or a folder with a 正文.
    pub fn can_have_children(&self, id: &str) -> bool {
        if self.flat { return false; }
        match self.index.get(id) {
            Some(m) if m.folder.is_some() => self.note_of(id).is_some(),
            Some(m) => !m.local() && m.kind.is_doc() && !m.markdown && !m.rel.is_empty(),
            None => false,
        }
    }

    /// 新建子文档: `doc` saved as a new child page of document `id` (or of
    /// the folder whose 正文 it is), the last one. A document without children
    /// is first moved into a folder of its own name, which takes its place.
    /// Returns the new document's id; the steps are recorded for 撤销.
    pub fn create_child(&mut self, id: &str, doc: &Document) -> Result<String> {
        anyhow::ensure!(self.can_have_children(id), "不能在这里新建子文档");
        let folder = match self.index.get(id) {
            Some(m) if m.folder.is_some() => id.to_string(),
            _ => match self.folder_of_note(id) { Some(f) => f, None => self.wrap_in_folder(id)? },
        };
        self.create_from_in(doc, Some(&folder))
    }

    /// Move a page's embedded SQLite file to a real child page. The caller
    /// must flush its table views and save `doc` before calling. Block ids are
    /// editor-local, so match the saved document under the library write lock
    /// before using `block_id` to select the file. Rebind views to the returned
    /// document; its block ids can differ after moving the parent page.
    pub fn promote_table_asset(&mut self, page_id: &str, doc: &Document, block_id: BlockId) -> Result<(String, Document)> {
        // The metadata write must finish here so an error can roll the move back.
        anyhow::ensure!(self.batch.lock.is_none(), "请先完成批量写入");
        let _lock = self.begin_write()?;
        let m = self.index.get(page_id).filter(|m| m.folder.is_none() && self.can_have_children(page_id) && !m.read_only_file())
            .context("不能在这里新建子文档")?;
        let was = m.rel.clone();
        self.check_promotion_path(&self.path(page_id))?;
        let disk = self.read_doc_text(page_id)?;
        let saved = self.parse_doc(page_id, &disk)?;
        anyhow::ensure!(self.serialize_doc(page_id, &saved, Some(&disk)) == self.serialize_doc(page_id, doc, Some(&disk)),
            "页面已改变，请保存或重新载入后再试");
        let mut selected = None;
        doc.for_each_block(|b| if b.id == block_id && let BlockKind::DataTable(t) = &b.kind { selected = Some(t.clone()); });
        let t = selected.filter(|t| t.doc_id.is_none()).context("这个块没有页面自己的数据库")?;
        let from = crate::paths::resolve(&t.src, &self.top_dir);
        let rel = crate::paths::portable_in(&from, &self.top_dir)
            .filter(|rel| rel.starts_with(&format!("{ASSETS}/")) && table_file(Path::new(rel)))
            .context("这个块没有页面自己的数据库")?;
        self.check_promotion_path(&from)?;
        anyhow::ensure!(from.fs_symlink_metadata()?.fs_is_file(), "找不到页面的数据库：{rel}");
        anyhow::ensure!(crate::table::sqlite::available(), "此处无法读取数据库");
        check_table_sidecars(&from)?;
        anyhow::ensure!(crate::table::sqlite::is_table_file(&from), "不是 Quiet 数据库：{rel}");
        let base = crate::table::sqlite::load(&from)?;
        let title = t.table.as_deref().and_then(|name| base.table_named(name)).or(base.tables.first())
            .map(|table| table.name.as_str()).context("数据库中没有可显示的数据表")?;
        let name = file_name_for(title);
        let users = crate::asset_users::asset_users(&self.top_dir, std::slice::from_ref(&rel));
        anyhow::ensure!(users.get(&rel).is_none_or(|users| users.iter().all(|user| user == &was)),
            "其他页面也使用了这个数据库：{rel}");

        let existing = self.folder_of_note(page_id);
        let (folder, dir) = if let Some(folder) = &existing {
            let dir = self.index[folder].rel.clone();
            self.check_promotion_path(&self.abs(&dir))?;
            (folder.clone(), dir)
        } else { (uuid::Uuid::new_v4().to_string(), self.wrap_rel(m)) };
        let ext = DocKind::Table.ext(false);
        // A same-stem table would itself be shaped like a folder's 正文.
        let file = if name.to_lowercase() == base_name(&dir).to_lowercase() {
            let mut n = 2;
            loop {
                let numbered = layout::numbered(&name, n);
                let file = self.free_name(&dir, &numbered, Some(ext), None);
                if stem_of(&file) == numbered { break file; }
                n += 1;
            }
        } else { self.free_name(&dir, &name, Some(ext), None) };
        let to_rel = join_rel(&dir, &file);
        let to = self.abs(&to_rel);
        let canonical = from.fs_canonicalize()?;
        let id = uuid::Uuid::new_v4().to_string();
        let previous = self.index.clone();
        let baseline = self.loaded.borrow().get(page_id).cloned();
        let mut moved = false;
        let mut replacement = None;
        let result = (|| -> Result<Document> {
            if existing.is_none() { self.wrap_in_folder_at(page_id, &folder, &dir)?; }
            // Wrapping may have rebased links in the page.
            let before = self.read_doc_text(page_id)?;
            let mut updated = if before == disk { doc.clone() } else { self.parse_doc(page_id, &before)? };
            let mut rewritten = false;
            updated.for_each_block_mut(|b| {
                let BlockKind::DataTable(t) = &mut b.kind else { return };
                if t.doc_id.is_some() { return }
                let at = crate::paths::resolve(&t.src, &self.top_dir);
                if at == from || at.fs_canonicalize().is_ok_and(|p| p == canonical) {
                    t.src = to_rel.clone();
                    t.doc_id = Some(id.clone());
                    rewritten = true;
                }
            });
            anyhow::ensure!(rewritten, "页面已改变，请重新载入后再试");
            check_table_sidecars(&from)?;
            check_table_sidecars(&to)?;
            anyhow::ensure!(promotion_path_free(&to)?, "已存在同名文件：{to_rel}");
            // Moving the file itself keeps SQLite objects that Base cannot model.
            crate::vfs::rename(&from, &to)?;
            moved = true;
            let t = now();
            let order = if self.place_by_hand {
                self.index.values().filter(|m| m.parent.as_deref() == Some(&folder)).map(|m| m.order).max().unwrap_or(0).saturating_add(1)
            } else { 0 };
            self.index.insert(id.clone(), Meta { rel: to_rel.clone(), created: t, modified: t, order, ..Default::default() });
            derive_tree(&mut self.index);
            self.index.get_mut(page_id).unwrap().modified = t;
            self.update_table_refs(&mut updated);
            let text = self.serialize_doc(page_id, &updated, Some(&before));
            let (_, text) = replacement.insert((before, text));
            self.write_file(&self.path(page_id), text.as_bytes())?;
            #[cfg(unix)]
            crate::vfs::sync_all(&crate::vfs::File::open(from.parent().unwrap())?)?;
            self.save_index()?;
            // A Note cell in an imported asset can name a page relative to the
            // table file. This SQLite transaction is the last fallible step.
            crate::table::sqlite::rewrite_notes(&to, |href| {
                let target = layout::resolve(parent_rel(&rel), href)?;
                let target = if target == was { &self.index[page_id].rel } else if target == rel { &to_rel } else { &target };
                let new = layout::relative(&dir, target);
                (new != href).then_some(new)
            })?;
            Ok(updated)
        })();

        let updated = match result {
            Ok(updated) => updated,
            Err(error) => {
                let rollback = (|| -> Result<()> {
                    // The atomic write can report a directory-sync error after
                    // replacing the file. Keep any intervening external edit.
                    if let Some((before, text)) = &replacement {
                        let current = self.read_doc_text(page_id)?;
                        if &current == text { self.write_file(&self.path(page_id), before.as_bytes())?; }
                        else { anyhow::ensure!(&current == before, "页面已在别处修改"); }
                    }
                    if moved {
                        anyhow::ensure!(promotion_path_free(&from)?, "数据库原路径已被占用：{rel}");
                        crate::vfs::rename(&to, &from)?;
                        self.index.remove(&id);
                    }
                    if existing.is_none() && self.index.contains_key(&folder) {
                        if self.index[page_id].rel != was {
                            self.relocate(&[(page_id.to_string(), was.clone())])?;
                            if self.read_doc_text(page_id)? != disk { self.write_file(&self.path(page_id), disk.as_bytes())?; }
                        }
                        crate::vfs::remove_dir(self.abs(&dir))?;
                    }
                    self.index = previous;
                    self.parsed.remove(page_id);
                    if let Some(baseline) = baseline { self.loaded.borrow_mut().insert(page_id.to_string(), baseline); }
                    self.save_index()
                })();
                if let Err(rollback) = rollback {
                    anyhow::bail!("{error:#}；恢复数据库迁移失败：{rollback:#}（{rel}，{to_rel}）");
                }
                return Err(error);
            }
        };
        let (_, text) = replacement.unwrap();
        self.keep_version(page_id, &disk, true, true);
        self.parsed.remove(page_id);
        self.note_file(page_id);
        self.note_file(&id);
        self.loaded.borrow_mut().insert(page_id.to_string(), text);
        self.written.borrow_mut().insert(page_id.to_string(), true);
        // FileChanges' generic create undo would trash the database and leave
        // the current page pointing into the trash. This operation has no such undo.
        Ok((id, updated))
    }

    /// The page, its folder and the asset must be real paths in this library.
    fn check_promotion_path(&self, path: &Path) -> Result<()> {
        let inside = path.strip_prefix(&self.top_dir).context("路径不在文档库内")?;
        let mut at = self.top_dir.clone();
        for part in inside.components() {
            anyhow::ensure!(matches!(part, std::path::Component::Normal(_)), "无效的文档库路径");
            at.push(part);
            anyhow::ensure!(!at.fs_symlink_metadata()?.file_type().is_symlink(), "不能移动符号链接中的数据库");
        }
        let root = crate::vfs::canonicalize(&self.top_dir)?;
        anyhow::ensure!(crate::vfs::canonicalize(path)?.starts_with(root), "路径不在文档库内");
        Ok(())
    }

    /// Put document `id` in a new folder named like its file, as its 正文
    /// (first inside); the folder takes the document's place.
    fn wrap_in_folder(&mut self, id: &str) -> Result<String> {
        let _lock = self.begin_write()?;
        let m = self.index.get(id).filter(|m| m.folder.is_none() && !m.local() && !m.markdown && (m.kind.is_doc() || m.kind == DocKind::Table)).context("文档不存在")?;
        let previous = self.index.clone();
        let rel = self.wrap_rel(m);
        let folder = uuid::Uuid::new_v4().to_string();
        self.wrap_in_folder_at(id, &folder, &rel)?;
        self.record_tree_changes(&previous);
        Ok(folder)
    }

    fn wrap_rel(&self, m: &Meta) -> String {
        let dir = parent_rel(&m.rel);
        join_rel(dir, &self.free_name(dir, stem_of(base_name(&m.rel)), None, None))
    }

    /// The caller holds the library write lock and has picked a free path.
    fn wrap_in_folder_at(&mut self, id: &str, folder: &str, rel: &str) -> Result<()> {
        let m = &self.index[id];
        let to = join_rel(rel, &format!("{}.{}", base_name(rel), ext_of(m)));
        crate::vfs::create_dir(self.abs(rel))?;
        // The folder sorts where the document did: its place by hand, else its last change (`Meta::place`).
        self.index.insert(folder.to_string(), Meta { folder: Some(String::new()), rel: rel.to_string(), created: m.created, modified: m.modified, order: m.order, top_order: m.top_order, ..Default::default() });
        derive_tree(&mut self.index);
        if let Err(e) = self.relocate(&[(id.to_string(), to.clone())]) {
            // relocate may have moved the file before its metadata write failed.
            if self.index[id].rel != to {
                self.index.remove(folder);
                derive_tree(&mut self.index);
                let _ = crate::vfs::remove_dir(self.abs(rel));
            }
            return Err(e);
        }
        if let Some(d) = self.index.get_mut(id) { d.order = 1; d.top_order = None; }
        self.save_index()
    }

    /// A 正文's title changed (`base`: the title as a name): the folder is
    /// renamed after it and the file after the folder, so the two keep the
    /// same name. A child page already holding that name inside makes way.
    pub(super) fn follow_note_title(&mut self, id: &str, folder: &str, base: &str) -> Result<()> {
        let frel = self.index[folder].rel.clone();
        let dir = parent_rel(&frel).to_string();
        // Its own name counts as free (`free_name`'s `own`), so 「方案 (2)」 renamed back to 「方案」 goes back when that is free.
        let name = self.free_name(&dir, base, None, Some(folder));
        let ext = ext_of(&self.index[id]).to_string();
        let want = format!("{name}.{ext}");
        if name == base_name(&frel) && base_name(&self.index[id].rel) == want { return Ok(()); }
        let inside = join_rel(&frel, &want).to_lowercase();
        let clash = self.index.iter().find(|(k, m)| k.as_str() != id && m.rel.to_lowercase() == inside).map(|(k, m)| (k.clone(), m.folder.is_none().then(|| ext_of(m).to_string())));
        if let Some((other, other_ext)) = clash {
            let to = join_rel(&frel, &self.free_name(&frel, &name, other_ext.as_deref(), None));
            self.relocate(&[(other, to)])?;
        }
        if name != base_name(&frel) { self.relocate(&[(folder.to_string(), join_rel(&dir, &name))])?; }
        let to = join_rel(&self.index[folder].rel, &want);
        if self.index[id].rel != to { self.relocate(&[(id.to_string(), to)])?; }
        Ok(())
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::model::{Block, RichText};
    use crate::table::{Base, FieldType, TableRef, Value, sqlite};

    struct Library(PathBuf);

    impl Library {
        fn new() -> (Self, Store) {
            let root = crate::vfs::temp_dir().join(format!("quiet-promotion-{}", uuid::Uuid::new_v4()));
            let store = Store::open_at(root.clone()).unwrap();
            (Self(root), store)
        }
    }

    impl Drop for Library {
        fn drop(&mut self) { let _ = crate::vfs::remove_dir_all(&self.0); }
    }

    fn page(title: &str, blocks: Vec<Block>) -> Document {
        Document { title: RichText::plain(title), blocks, ..Document::default() }
    }

    fn embed(src: &str) -> Block { Block::new(BlockKind::DataTable(TableRef::new(src)), RichText::default()) }

    fn reference(b: &Block) -> &TableRef {
        let BlockKind::DataTable(t) = &b.kind else { panic!("expected a database block") };
        t
    }

    fn asset(store: &Store, name: &str, base: &Base) -> (String, PathBuf) {
        let rel = format!("{ASSETS}/{name}.sqlite");
        let path = store.abs(&rel);
        sqlite::create(&path, base).unwrap();
        (rel, path)
    }

    #[test]
    fn promotion_moves_the_database_and_updates_every_view() {
        let (lib, mut store) = Library::new();
        let mut base = Base::blank_named(1, "First", "Text");
        let mut second = base.blank_table("Tasks", 1);
        second.views[0].name = "This week".into();
        second.records[0].set(second.fields[0].id, Value::Text("Keep this row".into()));
        base.tables.push(second);
        let (rel, from) = asset(&store, "promotion-source", &base);
        let conn = rusqlite::Connection::open(&from).unwrap();
        conn.execute_batch("CREATE TABLE _extra (v BLOB); INSERT INTO _extra VALUES (x'ABCD');").unwrap();
        drop(conn);
        let bytes = crate::vfs::read(&from).unwrap();

        let first = embed(&rel);
        let selected = TableRef { table: Some("Tasks".into()), view: Some("This week".into()), width: Some(500.), ..TableRef::new(rel.replace('/', "\\")) };
        let nested = Block::new(BlockKind::DataTable(selected.clone()), RichText::default());
        let block_id = nested.id;
        let quote = Block::new(BlockKind::Quote, RichText::default()).with_children(vec![nested]);
        let doc = page("Parent", vec![first, quote]);
        let page_id = store.create_from(&doc).unwrap();
        let before = store.read_doc_text(&page_id).unwrap();

        let (id, updated) = store.promote_table_asset(&page_id, &doc, block_id).unwrap();
        let folder = store.folder_of_note(&page_id).unwrap();
        assert_eq!(store.index[&id].parent.as_deref(), Some(folder.as_str()));
        assert_eq!(store.index[&id].rel, "Parent/Tasks.sqlite");
        assert!(!from.fs_exists());
        assert_eq!(crate::vfs::read(store.path(&id)).unwrap(), bytes);
        assert_eq!(sqlite::load(&store.path(&id)).unwrap().tables[1].records[0].get(base.tables[1].fields[0].id), &Value::Text("Keep this row".into()));
        assert_eq!(reference(&updated.blocks[1].children[0]), &TableRef { src: "Parent/Tasks.sqlite".into(), doc_id: Some(id.clone()), ..selected });
        assert_eq!(reference(&updated.blocks[0]).doc_id.as_deref(), Some(id.as_str()));
        assert!(store.versions(&page_id).iter().any(|v| store.version_text(&page_id, &v.name).is_ok_and(|text| text == before)));

        drop(store);
        let mut store = Store::open_at(lib.0.clone()).unwrap();
        let mut table_doc = store.load(&id).unwrap();
        table_doc.title = RichText::plain("Renamed");
        store.save(&id, &table_doc).unwrap();
        let saved = store.load(&page_id).unwrap();
        assert_eq!(reference(&saved.blocks[0]).src, "Parent/Renamed.sqlite");
        assert_eq!(reference(&saved.blocks[1].children[0]).doc_id.as_deref(), Some(id.as_str()));
    }

    #[test]
    fn promotion_uses_an_existing_parent_and_numbers_a_conflict() {
        let (_lib, mut store) = Library::new();
        store.set_place_by_hand(true);
        let base = Base::blank_named(1, "Parent", "Text");
        let (rel, _) = asset(&store, "promotion-conflict", &base);
        let doc = page("Parent", vec![embed(&rel)]);
        let page_id = store.create_from(&doc).unwrap();
        let child = store.create_child(&page_id, &page("Child", vec![Block::text("")])).unwrap();
        let folder = store.folder_of_note(&page_id).unwrap();
        let existing = store.create_table_in("Parent (2)", &base, Some(&folder)).unwrap();
        let bytes = crate::vfs::read(store.path(&existing)).unwrap();
        let saved = store.load(&page_id).unwrap();
        let (id, _) = store.promote_table_asset(&page_id, &saved, saved.blocks[0].id).unwrap();
        assert_eq!(store.folder_of_note(&page_id).as_deref(), Some(folder.as_str()));
        assert_eq!(store.index[&id].rel, "Parent/Parent (3).sqlite");
        assert!(store.index[&id].order > store.index[&child].order && store.index[&id].order > store.index[&existing].order);
        assert_eq!(crate::vfs::read(store.path(&existing)).unwrap(), bytes);
    }

    #[test]
    fn promotion_leaves_a_shared_or_busy_asset_in_place() {
        let (_lib, mut store) = Library::new();
        let base = Base::blank_named(1, "Tasks", "Text");
        let (rel, path) = asset(&store, "promotion-shared", &base);
        let doc = page("Parent", vec![embed(&rel)]);
        let id = store.create_from(&doc).unwrap();
        let changed = page("Unsaved", vec![doc.blocks[0].clone()]);
        assert!(store.promote_table_asset(&id, &changed, changed.blocks[0].id).unwrap_err().to_string().contains("页面已改变"));
        assert!(store.promote_table_asset(&id, &doc, BlockId::new()).is_err());

        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; UPDATE _tables SET name = name;").unwrap();
        assert!(store.promote_table_asset(&id, &doc, doc.blocks[0].id).unwrap_err().to_string().contains("正在使用"));
        drop(conn);

        let other = page("Other", vec![embed(&rel)]);
        store.create_from(&other).unwrap();
        assert!(store.promote_table_asset(&id, &doc, doc.blocks[0].id).unwrap_err().to_string().contains("其他页面"));
        assert_eq!(store.index[&id].rel, "Parent.xml");
        assert!(path.fs_is_file());
    }

    #[test]
    fn promotion_rolls_back_when_sqlite_cannot_rebase_a_note() {
        let (lib, mut store) = Library::new();
        let mut base = Base::blank_named(1, "Tasks", "Text");
        let t = &mut base.tables[0];
        let note = t.fields[1].id;
        t.fields[1].ty = FieldType::Note;
        t.records[0].set(note, Value::Text("../Parent.xml".into()));
        let (rel, from) = asset(&store, "promotion-rollback", &base);
        let conn = rusqlite::Connection::open(&from).unwrap();
        conn.execute_batch("CREATE TRIGGER prevent_rebase BEFORE UPDATE ON Tasks BEGIN SELECT RAISE(ABORT, 'cannot change this note'); END;").unwrap();
        drop(conn);
        let bytes = crate::vfs::read(&from).unwrap();
        let doc = page("Parent", vec![embed(&rel)]);
        let id = store.create_from(&doc).unwrap();
        let err = store.promote_table_asset(&id, &doc, doc.blocks[0].id).unwrap_err();
        assert!(format!("{err:#}").contains("cannot change this note"));

        drop(store);
        let mut store = Store::open_at(lib.0.clone()).unwrap();
        assert_eq!(crate::vfs::read(&from).unwrap(), bytes);
        assert!(!store.abs("Parent").fs_exists());
        assert_eq!(store.index[&id].rel, "Parent.xml");
        let saved = store.load(&id).unwrap();
        assert_eq!(reference(&saved.blocks[0]), &TableRef::new(rel));
        assert!(store.index.values().all(|m| m.kind != DocKind::Table));

        let conn = rusqlite::Connection::open(&from).unwrap();
        conn.execute_batch("DROP TRIGGER prevent_rebase;").unwrap();
        drop(conn);
        let (table, _) = store.promote_table_asset(&id, &saved, saved.blocks[0].id).unwrap();
        assert_eq!(sqlite::load(&store.path(&table)).unwrap().tables[0].records[0].get(note), &Value::Text("Parent.xml".into()));
    }

    #[test]
    fn promotion_rejects_tables_outside_assets_and_non_quiet_sqlite() {
        let (_lib, mut store) = Library::new();
        let base = Base::blank_named(1, "Tasks", "Text");
        let table = store.create_table_in("Standalone", &base, None).unwrap();
        let doc = page("Parent", vec![embed(".assets/../Standalone.sqlite")]);
        let id = store.create_from(&doc).unwrap();
        assert!(store.promote_table_asset(&id, &doc, doc.blocks[0].id).is_err());
        assert!(store.path(&table).fs_is_file());
        assert!(!store.abs("Parent").fs_exists());

        let rel = ".assets/foreign.sqlite";
        crate::vfs::create_dir_all(store.abs(ASSETS)).unwrap();
        let conn = rusqlite::Connection::open(store.abs(rel)).unwrap();
        conn.execute_batch("CREATE TABLE real_but_foreign (v TEXT);").unwrap();
        drop(conn);
        let doc = page("Parent", vec![embed(rel)]);
        store.save(&id, &doc).unwrap();
        assert!(store.promote_table_asset(&id, &doc, doc.blocks[0].id).unwrap_err().to_string().contains("不是 Quiet 数据库"));
        assert!(store.abs(rel).fs_is_file());
    }
}
