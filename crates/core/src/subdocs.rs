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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrashedChildTables {
    pub(super) owner: String,
    /// Blocks and their closest surviving neighbours, in document order.
    positions: Vec<ChildTablePosition>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ChildTablePosition {
    xml: String,
    before: Option<String>,
    after: Option<String>,
}

fn block_xml(block: &crate::model::Block) -> String {
    docxml::serialize_compact(&Document { blocks: vec![block.clone()], ..Document::default() })
}

fn shows_child_table(block: &crate::model::Block, target: &str) -> bool {
    matches!(&block.kind, crate::model::BlockKind::DataTable(t) if t.child.as_ref().is_some_and(|c| c.href.is_none() && c.link.id == target))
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
    pub(super) fn child_table_positions(&self, target: &str, going: &[(String, Option<String>)]) -> Option<TrashedChildTables> {
        let table = self.index.get(target)?;
        let row = self.folder_of_note(target).and_then(|id| self.index.get(&id)).unwrap_or(table);
        let owner = self.note_of(row.parent.as_deref()?)?;
        if going.iter().any(|(id, _)| id == &owner) { return None }
        let doc = self.load(&owner).ok()?;
        let positions: Vec<_> = doc.blocks.iter().enumerate().filter(|(_, b)| shows_child_table(b, target)).map(|(i, b)| {
            let other = |b: &&crate::model::Block| !shows_child_table(b, target);
            ChildTablePosition { xml: block_xml(b), before: doc.blocks[..i].iter().rev().find(other).map(block_xml), after: doc.blocks[i + 1..].iter().find(other).map(block_xml) }
        }).collect();
        if positions.is_empty() { None } else { Some(TrashedChildTables { owner, positions }) }
    }

    pub(super) fn remove_trashed_child_tables(&mut self, target: &str, positions: &TrashedChildTables) -> Result<()> {
        let owner = &positions.owner;
        let mut doc = self.load(owner)?;
        doc.blocks.retain(|b| !shows_child_table(b, target));
        if doc.blocks.is_empty() { doc.blocks.push(crate::model::Block::text("")); }
        self.write_child_table_page(owner, &doc)
    }

    pub(super) fn restore_child_tables(&mut self, target: &str, positions: &TrashedChildTables) -> Result<()> {
        let owner = &positions.owner;
        if self.child_table_ref(owner, target).is_none() { return Ok(()) }
        let mut doc = self.load(owner)?;
        if doc.blocks.iter().any(|b| shows_child_table(b, target)) { return Ok(()) }
        let anchors: Vec<_> = doc.blocks.iter().map(block_xml).collect();
        let unique = |key: &str| {
            let mut found = anchors.iter().enumerate().filter(|(_, xml)| xml.as_str() == key).map(|(i, _)| i);
            found.next().filter(|_| found.next().is_none())
        };
        let mut placements = Vec::new();
        for (order, pos) in positions.positions.iter().enumerate() {
            let mut fragment = docxml::parse(&pos.xml)?;
            let Some(mut block) = fragment.blocks.pop() else { continue };
            if !shows_child_table(&block, target) { continue }
            block.id = block.fresh_ids().id;
            let before = pos.before.as_deref().and_then(unique).map(|i| i + 1);
            let after = pos.after.as_deref().and_then(unique);
            let slot = match (before, after) {
                (Some(i), Some(j)) if i == j => i,
                (Some(i), None) => i,
                (None, Some(i)) => i,
                _ => doc.blocks.len(),
            };
            placements.push((slot, order, block));
        }
        placements.sort_by_key(|(slot, order, _)| (*slot, *order));
        for (slot, _, block) in placements.into_iter().rev() { doc.blocks.insert(slot, block); }
        self.write_child_table_page(owner, &doc)
    }

    fn write_child_table_page(&mut self, owner: &str, doc: &Document) -> Result<()> {
        let before = self.read_doc_text(owner)?;
        let out = self.serialize_doc(owner, doc, None);
        if out == before { return Ok(()) }
        self.keep_version(owner, &before, true, true);
        write_atomic(&self.path(owner), out.as_bytes())?;
        self.parsed.remove(owner);
        Ok(())
    }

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
        let folder = self.child_folder(id)?;
        self.create_from_in(doc, Some(&folder))
    }

    /// Resolve the owning folder, wrapping a page on its first child insertion.
    pub fn child_folder(&mut self, id: &str) -> Result<String> {
        anyhow::ensure!(self.can_have_children(id), "不能在这里新建子文档");
        match self.index.get(id) {
            Some(m) if m.folder.is_some() => Ok(id.to_string()),
            _ => match self.folder_of_note(id) { Some(f) => Ok(f), None => self.wrap_in_folder(id) },
        }
    }

    /// 移动到 a Quiet page. Keep the table's row (and its notes, if it has any) whole.
    pub fn move_database_into_page(&mut self, id: &str, page: &str) -> Result<()> {
        self.batch(|s| {
            s.check_database_move(id)?;
            s.with_child_folder(page, |s, folder| s.move_in_tree(id, Some(folder), None))
        })?
    }

    pub fn move_database_across_into_page(&mut self, to: &mut Store, id: &str, page: &str) -> Result<()> {
        self.check_database_move(id)?;
        to.with_child_folder(page, |to, folder| self.move_across(to, id, Some(folder), crate::store::Place::Before(None)))
    }

    fn check_database_move(&self, id: &str) -> Result<()> {
        let table = self.note_of(id).unwrap_or_else(|| id.to_string());
        anyhow::ensure!(self.index_has(id) && self.index.get(&table).is_some_and(|m| !m.local() && m.kind == DocKind::Table), "不是文档库里的数据库");
        Ok(())
    }

    /// Create a page's folder only for the confirmed write. If the move fails, put the page back.
    fn with_child_folder(&mut self, page: &str, write: impl FnOnce(&mut Self, &str) -> Result<()>) -> Result<()> {
        let (folder, original) = self.batch(|s| -> Result<_> {
            anyhow::ensure!(s.index_has(page), "目标页面已不存在");
            let original = s.index.get(page).filter(|m| m.folder.is_none() && s.folder_of_note(page).is_none()).cloned();
            Ok((s.child_folder(page)?, original))
        })??;
        let result = write(self, &folder);
        if let (Err(_), Some(original)) = (&result, original) {
            let rollback = self.batch(|s| -> Result<()> {
                let rel = s.index.get(&folder).ok_or_else(|| anyhow::anyhow!("目标文件夹已不存在"))?.rel.clone();
                anyhow::ensure!(s.folder_of_note(page).as_deref() == Some(&folder), "目标页面的位置已改变");
                anyhow::ensure!(!s.index.iter().any(|(id, m)| id != page && m.parent.as_deref() == Some(&folder)), "目标页面已有其他子文档");
                anyhow::ensure!(!s.abs(&original.rel).fs_try_exists()?, "目标页面的原位置已被占用");
                s.relocate(&[(page.to_string(), original.rel)])?;
                if let Some(m) = s.index.get_mut(page) { (m.order, m.top_order) = (original.order, original.top_order); }
                let dir = s.abs(&rel);
                if crate::vfs::remove_dir(&dir).is_ok() { s.index.remove(&folder); }
                s.save_index()
            }).and_then(|r| r);
            if let Err(e) = rollback { self.warnings.push(format!("未能恢复目标页面的位置：{e}")); }
        }
        result
    }

    /// The table's path and whether its visible row belongs directly to the page.
    pub(super) fn child_table_place(&self, owner: &str, target: &str, retitling: Option<&str>) -> Option<(&Meta, bool)> {
        let table = self.index.get(target).filter(|m| m.folder.is_none() && !m.local() && m.kind == DocKind::Table)?;
        let representative = |id: &str| self.folder_of_note(id).or_else(|| {
            (retitling == Some(id)).then(|| self.index.get(id)?.parent.clone()).flatten()
        });
        let parent = representative(target).and_then(|f| self.index.get(&f)).unwrap_or(table).parent.as_deref();
        let owner_folder = representative(owner);
        Some((table, owner_folder.is_some() && owner_folder.as_deref() == parent))
    }

    pub fn child_table_ref(&self, owner: &str, target: &str) -> Option<crate::table::TableRef> {
        let (table, true) = self.child_table_place(owner, target, None)? else { return None };
        let title = table.name.clone().unwrap_or_default();
        let link = crate::model::InlineDocLink { id: target.to_string(), title };
        Some(crate::table::TableRef::child(link, self.path(target).to_string_lossy()))
    }

    /// Put document `id` in a new folder named like its file, as its 正文
    /// (first inside); the folder takes the document's place.
    fn wrap_in_folder(&mut self, id: &str) -> Result<String> {
        let _lock = self.begin_write()?;
        let m = self.index.get(id).filter(|m| m.folder.is_none() && !m.local() && !m.markdown && (m.kind.is_doc() || m.kind == DocKind::Table)).cloned().ok_or_else(|| anyhow::anyhow!("文档不存在"))?;
        let previous = self.index.clone();
        let dir = parent_rel(&m.rel).to_string();
        let name = self.free_name(&dir, stem_of(base_name(&m.rel)), None, None);
        let rel = join_rel(&dir, &name);
        crate::vfs::create_dir_all(self.abs(&rel))?;
        let folder = uuid::Uuid::new_v4().to_string();
        // The folder sorts where the document did: its place by hand, else its last change (`Meta::place`).
        self.index.insert(folder.clone(), Meta { folder: Some(String::new()), rel: rel.clone(), created: m.created, modified: m.modified, order: m.order, top_order: m.top_order, ..Default::default() });
        derive_tree(&mut self.index);
        let to = join_rel(&rel, &format!("{name}.{}", ext_of(&m)));
        if let Err(e) = self.relocate(&[(id.to_string(), to)]) {
            self.index.remove(&folder);
            derive_tree(&mut self.index);
            let _ = crate::vfs::remove_dir(self.abs(&rel));
            return Err(e);
        }
        if let Some(d) = self.index.get_mut(id) { d.order = 1; d.top_order = None; }
        self.save_index()?;
        self.record_tree_changes(&previous);
        Ok(folder)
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
        if name != base_name(&frel) { self.relocate_retitle(&[(folder.to_string(), join_rel(&dir, &name))], Some(id))?; }
        let to = join_rel(&self.index[folder].rel, &want);
        if self.index[id].rel != to { self.relocate_retitle(&[(id.to_string(), to)], Some(id))?; }
        Ok(())
    }
}
