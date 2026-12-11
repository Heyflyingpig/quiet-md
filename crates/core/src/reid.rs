//! An entry given a new id (`Store::rekey`, for `TopFolders::separate`): its 版本历史
//! (`.quiet/history/<id>/`, this device's, never synced) and what the library keeps
//! about it in memory (the text it loaded, which is the next save's baseline; the
//! parse cache; the file's number on disk …) follow it, so nothing reads as gone or
//! changed on disk. The index entry itself moves in `rekey`.

use super::*;

impl Store {
    pub(super) fn carry_id(&mut self, old: &str, new: &str) {
        fn carry<V>(map: &mut HashMap<String, V>, old: &str, new: &str) { if let Some(v) = map.remove(old) { map.insert(new.to_string(), v); } }
        carry(&mut self.loaded.borrow_mut(), old, new);
        carry(&mut self.written.borrow_mut(), old, new);
        carry(&mut self.copied.borrow_mut(), old, new);
        carry(&mut self.tables_kept.borrow_mut(), old, new);
        carry(&mut self.parsed, old, new);
        carry(&mut self.checked, old, new);
        if let Some(s) = self.inodes.remove(old) { self.inodes.insert(new.to_string(), s); self.inodes_due.set(true); }
        crate::versions::rename(&self.history_base(), old, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that takes a new id keeps its pin, its place, its 最近打开 and its 版本历史.
    #[test]
    fn a_new_id_keeps_what_the_index_and_the_history_say() {
        let root = crate::vfs::TestDir::new("fdl-reid");
        crate::vfs::create_dir_all(&root).unwrap();
        let mut s = Store::open_top_folder(&root).unwrap();
        let folder = s.create_folder("夹", None).unwrap();
        let doc = Document { title: crate::model::RichText::plain("页"), ..Default::default() };
        let id = s.create_from_in(&doc, Some(&folder)).unwrap();
        s.set_pinned(&id, true).unwrap();
        s.touch(&id);
        let mut edited = s.load(&id).unwrap();
        edited.title = crate::model::RichText::plain("页二");
        s.save(&id, &edited).unwrap();
        s.save_version_now(&id).unwrap();
        let versions = s.versions(&id).len();
        assert!(versions > 0);
        assert!(s.rekey(&[id.clone()].into_iter().collect()).unwrap());
        assert!(!s.has(&id));
        let list = s.list();
        let e = list.iter().find(|e| e.title == "页二").unwrap();
        assert_ne!(e.id, id);
        assert_eq!(e.meta.parent.as_deref(), Some(folder.as_str()), "still in its folder");
        assert!(e.meta.pinned && e.meta.opened > 0, "pinned and opened as before");
        assert_eq!(s.versions(&e.id).len(), versions, "the history came along");
        assert!(s.versions(&id).is_empty());
        // Saved again under the new id: no conflict with what it loaded under the old one.
        let new = e.id.clone();
        let mut again = s.load(&new).unwrap();
        again.title = crate::model::RichText::plain("页三");
        s.save(&new, &again).unwrap();
        let _ = crate::vfs::remove_dir_all(&root);
    }
}
