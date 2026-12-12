//! 数据库 block: the table drawn in the page itself (`crate::table::TableView`,
//! editable where it is, as tall as its rows), and 全屏 over
//! the whole note pane the way a 画板 opens. The block only names its file;
//! the view reads and writes it (`crate::table::BaseState`). A standalone
//! `.sqlite` file opens straight into the full view.

use super::render::R;
use super::view::{Editor, EditorEvent};
use crate::editor_theme::Theme;
use crate::model::{Block, BlockId, BlockKind, InlineDocLink, RichText};
use fdl_core::vfs::PathExt;
use super::core::{Pos, Selection};
use crate::table::{BaseState, TableEvent, TableRef, TableView};
use gpui::*;
use std::collections::HashMap;

enum TableSource {
    Live(std::path::PathBuf),
    Trash(String),
    Missing,
}

#[derive(Default)]
pub struct DataTablesUi {
    /// A view per 数据库 block of the page.
    views: HashMap<BlockId, (Entity<TableView>, Subscription)>,
    sources: HashMap<BlockId, std::path::PathBuf>,
    unavailable: HashMap<BlockId, TableSource>,
    /// The block shown over the whole pane.
    open: Option<BlockId>,
    /// A side being dragged: the block, where the press was, the width then, which side (+1 right, −1 left), the width now.
    resize: Option<(BlockId, f32, f32, f32, f32)>,
    /// The page was swapped under a standalone file's full view (版本历史): open its table again.
    reopen: bool,
    /// Obsidian `.base` blocks whose views are being read (`obsidian_base::views_for`, off the main thread).
    reading: std::collections::HashSet<BlockId>,
    /// A `.base` table's folder events (rows made, renamed, deleted), by block.
    folder_subs: HashMap<BlockId, Subscription>,
}

/// The narrowest a table in a page can be dragged.
const MIN_W: f32 = 320.;

impl R<'_> {
    pub(super) fn datatable_block(&self, b: &Block, t: &TableRef, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        let frame = || div().id(("datatable", id.0)).relative().w_full();
        if !self.ghost && let Some(status) = self.ed.datatables.unavailable.get(&id) {
            let placeholder = frame().min_h(px(90.)).p(px(12.)).border_1().border_color(Theme::line_border())
                .flex().flex_col().items_center().justify_center().gap_2()
                .text_color(crate::design::color::muted_foreground())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            let mut actions = div().flex().gap_2();
            let label = match status {
                TableSource::Trash(source) => {
                    let source = source.clone();
                    if !self.ed.read_only {
                        actions = actions.child(crate::design::Button::secondary("restore-table").label(crate::settings::text("恢复"))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.emit(EditorEvent::RestoreTable(source.clone()));
                            })));
                    }
                    crate::settings::tr("数据库在回收站", "Database is in the Trash")
                }
                _ => {
                    let (replace, _, link) = self.ed.datatable_actions(id);
                    if replace {
                        actions = actions.child(crate::design::Button::secondary("replace-missing-table").label(crate::settings::tr("更换数据源…", "Change data source…"))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.pick_table_source(id, window, cx); })));
                    }
                    if link {
                        actions = actions.child(crate::design::Button::link("missing-table-to-link").label(crate::settings::tr("转为链接", "Turn into link"))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| { cx.stop_propagation(); e.datatable_to_link(id, window, cx); })));
                    }
                    crate::settings::tr("找不到数据库", "Database not found")
                }
            };
            return placeholder.child(crate::settings::label(label)).child(actions).into_any_element();
        }
        // the drag ghost, and the frame before the view exists
        let Some(view) = self.ed.datatables.views.get(&id).map(|v| v.0.clone()).filter(|_| !self.ghost) else {
            return frame().h(px(t.height.min(160.))).border_1().border_color(Theme::line_border()).flex().items_center().justify_center()
                .text_size(px(13.)).text_color(Theme::text_placeholder())
                .child(crate::settings::label("数据库")).into_any_element();
        };
        let covered = self.ed.datatables.open == Some(id);
        // the view is as tall as its rows (`TableView::render`); while it is full-pane, a gap of its height stays
        let h = view.read(cx).height;
        // as wide as the text column, or dragged wider (into the side margins, evenly) or narrower, centred on it
        let content = self.ed.content_width();
        let (bl, br) = self.ed.bleed();
        let max = content + 2. * bl.min(br);
        let dragging = self.ed.datatables.resize.filter(|r| r.0 == id).map(|r| r.4);
        let w = dragging.or(t.width).map(|w| w.clamp(MIN_W.min(content), max.max(content))).unwrap_or(content);
        // a side to drag: a bar shows under the pointer and while dragged
        let side = |dir: f32| { let g = if dir < 0. { "dt-side-l" } else { "dt-side-r" }; div().id(("datatable-side", (id.0 as usize) * 2 + (dir > 0.) as usize)).absolute().top_0().bottom_0().w(px(12.)).flex().justify_center()
            .when(dir < 0., |d| d.left(px(-14.))).when(dir > 0., |d| d.right(px(-14.)))
            .group(g).cursor(CursorStyle::ResizeLeftRight)
            .child(div().w(px(3.)).h_full().rounded_full().when(dragging.is_some(), |d| d.bg(Theme::primary())).when(dragging.is_none(), |d| d.group_hover(g, |s| s.bg(Theme::primary()))))
            .on_mouse_down(MouseButton::Left, cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                // a double click puts it back to the text column's width
                if ev.click_count >= 2 { e.set_table_width(id, None, window, cx); return; }
                e.datatables.resize = Some((id, f32::from(ev.position.x), w, dir, w));
                cx.notify();
            })) };
        frame()
            .w(px(w)).ml(px((content - w) / 2.))
            // clicks inside belong to the table, not to the page's caret
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .when(covered, |d| d.h(px(h)))
            .when(!covered, |d| d.child(view).child(side(-1.)).child(side(1.)))
            // the drag follows the pointer anywhere in the window and ends on release
            .when(dragging.is_some(), |d| {
                let (a, b) = (cx.weak_entity(), cx.weak_entity());
                d.child(canvas(|_, _, _| {}, move |_, _, window, _| {
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| if phase == DispatchPhase::Capture { let _ = a.update(cx, |e, cx| e.drag_table_width(f32::from(ev.position.x), (MIN_W.min(content), max.max(content)), cx)); });
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| if phase == DispatchPhase::Capture { let _ = b.update(cx, |e, cx| e.end_table_width(content, window, cx)); });
                }).absolute().size_full())
            })
            .into_any_element()
    }
}

use gpui::prelude::FluentBuilder;

impl Editor {
    pub(super) fn table_ref_for(&self, id: &str, cx: &App) -> Option<TableRef> {
        let store = cx.try_global::<crate::shared_store::SharedStore>()?;
        store.with(Some(&self.links.me), |s| {
            anyhow::ensure!(s.kind(id) == crate::store::DocKind::Table);
            let path = s.file_path(id).ok_or_else(|| anyhow::anyhow!("missing table"))?;
            let src = fdl_core::paths::portable_in(&path, s.top_dir()).ok_or_else(|| anyhow::anyhow!("table outside library"))?;
            anyhow::ensure!(!fdl_core::paths::parts(&src).any(|p| p == crate::store::ASSETS) && fdl_core::table::sqlite::is_table_file(&path));
            Ok(TableRef { doc_id: Some(id.to_owned()), ..TableRef::new(src) })
        }).ok()
    }

    fn table_block_ref(&self, id: BlockId) -> Option<&TableRef> {
        let BlockKind::DataTable(t) = self.core.kind_of(id)? else { return None };
        Some(t)
    }

    pub(super) fn datatable_actions(&self, id: BlockId) -> (bool, bool, bool) {
        let Some(t) = self.table_block_ref(id).filter(|t| !self.table_file && !self.markdown && !self.read_only && !fdl_core::table::obsidian_base::is_base_name(&t.src)) else { return (false, false, false) };
        let link = t.doc_id.is_some();
        let live = t.doc_id.as_ref().is_some_and(|id| self.links.docs.iter().any(|d| d.id == *id && d.table));
        (true, live, link)
    }

    pub(super) fn can_show_table_in_sidebar(&self, id: BlockId) -> bool {
        !self.markdown && !self.read_only && !self.table_file && self.links.can_have_children
            && self.table_block_ref(id).is_some_and(|t| t.doc_id.is_none() && fdl_core::paths::parts(&t.src).next() == Some(crate::store::ASSETS))
            && self.datatables.sources.contains_key(&id)
    }

    pub(super) fn can_embed_mention(&self, at: Pos) -> bool {
        !self.markdown && !self.read_only && self.core.doc_link_at(at).is_some_and(|link| self.links.docs.iter().any(|d| d.id == link.id && d.table))
    }

    pub(super) fn embed_mention(&mut self, at: Pos, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.can_embed_mention(at) && let Some(link) = self.core.doc_link_at(at)
            && let Some(t) = self.table_ref_for(&link.id, cx) && self.core.link_to_datatable(at, t).is_some() {
            self.changed(window, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn insert_datatable(&mut self, t: TableRef, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.core.insert_block(Block::new(BlockKind::DataTable(t), RichText::default()));
        self.core.sel = Selection::caret(Pos::new(self.core.ensure_paragraph_after(id), 0));
        self.changed(window, cx);
    }

    pub(super) fn replace_table_source(&mut self, id: BlockId, mut t: TableRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.table_block_ref(id) else { return cx.notify() };
        if old.doc_id == t.doc_id && old.src == t.src { return cx.notify() }
        t.width = old.width;
        t.height = old.height;
        if let Some((view, _)) = self.datatables.views.get(&id) { view.update(cx, |v, cx| v.finish(window, cx)); }
        if self.core.set_table_ref(id, t) { self.changed_preserving_viewport(window, cx); }
    }

    pub(super) fn open_source_table(&self, block: BlockId, cx: &mut Context<Self>) {
        if let Some(id) = self.table_block_ref(block).and_then(|t| t.doc_id.clone()) { cx.emit(EditorEvent::OpenDoc(id)); }
        cx.notify();
    }

    pub(super) fn datatable_to_link(&mut self, block: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.table_block_ref(block) else { return cx.notify() };
        let Some(id) = t.doc_id.clone() else { return cx.notify() };
        let title = self.links.docs.iter().find(|d| d.id == id).map(|d| crate::settings::display_title(&d.title).to_string())
            .unwrap_or_else(|| std::path::Path::new(&t.src).file_stem().unwrap_or_default().to_string_lossy().into_owned());
        if let Some((view, _)) = self.datatables.views.get(&block) { view.update(cx, |v, cx| v.finish(window, cx)); }
        if self.core.datatable_to_link(block, &InlineDocLink { id, title }) { self.changed(window, cx); }
    }

    fn table_source(&self, t: &TableRef, cx: &App) -> TableSource {
        let fallback = |root: &std::path::Path| {
            let path = fdl_core::paths::resolve(&t.src, root);
            if path.fs_is_file() { TableSource::Live(path) } else { TableSource::Missing }
        };
        if let Some(shared) = cx.try_global::<crate::shared_store::SharedStore>()
            && let Ok(source) = shared.with(Some(&self.links.me), |s| {
                if self.table_file && !self.preview && let Some(path) = s.file_path(&self.links.me).filter(|p| p.fs_is_file()) {
                    return Ok(TableSource::Live(path));
                }
                if let Some(id) = t.doc_id.as_deref() {
                    if let Some(path) = s.file_path(id).filter(|p| s.kind(id) == crate::store::DocKind::Table && p.fs_is_file()) {
                        return Ok(TableSource::Live(path));
                    }
                    if s.trashed(id) { return Ok(TableSource::Trash(id.to_owned())); }
                }
                Ok(fallback(s.top_dir()))
            }) { return source; }
        fallback(&crate::store::Store::active_dir())
    }

    /// A view for every 数据库 block of the page; views of blocks that are gone are dropped.
    pub(super) fn sync_tables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a build without 数据库: no view ever opens its file; the block stays a placeholder
        let mut blocks: Vec<(BlockId, TableRef)> = vec![];
        self.core.doc.for_each_block(|b| if let BlockKind::DataTable(t) = &b.kind { blocks.push((b.id, t.clone())) });
        self.datatables.unavailable.clear();
        if blocks.is_empty() && self.datatables.views.is_empty() { return; }
        self.datatables.views.retain(|id, _| blocks.iter().any(|b| b.0 == *id));
        self.datatables.folder_subs.retain(|id, _| blocks.iter().any(|b| b.0 == *id));
        self.datatables.sources.retain(|id, _| blocks.iter().any(|b| b.0 == *id));
        let lost = self.datatables.open.is_some_and(|id| !self.datatables.views.contains_key(&id) && !blocks.iter().any(|b| b.0 == id)) || std::mem::take(&mut self.datatables.reopen);
        if lost { self.datatables.open = None; }
        // a standalone file's page was replaced (a version previewed, or back): its table fills the pane again
        if lost && self.table_file && let Some(&(id, _)) = blocks.first() { cx.defer_in(window, move |e, window, cx| e.open_table(id, window, cx)); }
        for (id, t) in blocks {
            let source = self.table_source(&t, cx);
            let TableSource::Live(path) = source else {
                self.datatables.views.remove(&id);
                self.datatables.sources.remove(&id);
                self.datatables.folder_subs.remove(&id);
                if self.datatables.open == Some(id) { self.datatables.open = None; }
                self.datatables.unavailable.insert(id, source);
                continue;
            };
            if self.datatables.sources.get(&id) != Some(&path) {
                if let Some((view, _)) = self.datatables.views.remove(&id) { view.update(cx, |v, cx| v.commit_pending(cx)); }
                self.datatables.folder_subs.remove(&id);
                self.datatables.sources.insert(id, path.clone());
            }
            if self.datatables.views.contains_key(&id) { continue; }
            if fdl_core::table::obsidian_base::is_base_name(&t.src) { self.read_base(id, path, window, cx); continue; }
            let state = BaseState::open(&path, cx);
            let standalone = self.table_file;
            let view = cx.new(|cx| TableView::new(state, &t, standalone, standalone, window, cx));
            let sub = cx.subscribe_in(&view, window, move |e, view, ev: &TableEvent, window, cx| match ev {
                TableEvent::Expand => e.open_table(id, window, cx),
                TableEvent::Close => e.close_table(window, cx),
                // which table and view shows: the block remembers
                TableEvent::Shown => {
                    let Some(BlockKind::DataTable(old)) = e.core.block(id).map(|b| b.kind.clone()) else { return };
                    let (table, shown) = view.read(cx).shown(cx);
                    let new = TableRef { table, view: shown, height: view.read(cx).height, ..old };
                    if !e.table_file && e.core.set_table_ref(id, new) { e.changed_preserving_viewport(window, cx); }
                }
                // 笔记 cells: the workspace opens, lists and keeps the notes
                TableEvent::OpenNote(doc) => cx.emit(EditorEvent::OpenDoc(doc.clone())),
                // a block shows a file's table, never a folder's
                TableEvent::OpenPage(_) => {}
                TableEvent::LibraryChanged => cx.emit(EditorEvent::LibraryChanged),
                TableEvent::NoteSaved(n) => cx.emit(EditorEvent::NoteSaved(n.clone())),
                TableEvent::Toast(msg) => e.toast_kind(crate::ui::ToastKind::Info, msg, cx),
                TableEvent::Ask(p) => e.ask_table(id, p.clone(), cx),
            });
            self.datatables.views.insert(id, (view, sub));
        }
    }

    /// An Obsidian `.base` (#498): the table of the folder it picks, its views as the file says,
    /// read off the main thread (it reads the folder's pages to find their columns). The views are
    /// the file's: changed here they are not kept (the file is Obsidian's, read again each time);
    /// the cells are the pages' properties and are written to them as a folder table's are.
    fn read_base(&mut self, id: BlockId, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.datatables.reading.insert(id) { return }
        cx.spawn_in(window, async move |e, cx| {
            let p = path.clone();
            let r = cx.background_spawn(async move { fdl_core::table::obsidian_base::views_for(&p) }).await;
            let _ = e.update_in(cx, |e, window, cx| {
                e.datatables.reading.remove(&id);
                let still = e.datatables.sources.get(&id) == Some(&path);
                match r {
                    Ok((dir, views, skipped)) if still => e.open_base(id, &path, &dir, views, &skipped, window, cx),
                    Ok(_) => {}
                    Err(err) => e.toast_kind(crate::ui::ToastKind::Error, &crate::localized_format!("无法读取 .base：{}", "Could not read the .base: {}", crate::settings::diagnostic(&err.to_string())), cx),
                }
            });
        }).detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn open_base(&mut self, id: BlockId, path: &std::path::Path, dir: &std::path::Path, views: String, skipped: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // its own state, never the folder table's of the same folder: their views are each their own
        let state = BaseState::open_folder(dir, &name, Some(views), Some(path), cx);
        let standalone = self.table_file;
        let view = cx.new(|cx| TableView::new(state.clone(), &TableRef::new(""), standalone, standalone, window, cx));
        let d = dir.to_path_buf();
        let folder_sub = cx.subscribe_in(&state, window, move |_, state, ev: &crate::table::FolderEvent, _, cx| match ev {
            crate::table::FolderEvent::Ops(ops) => cx.emit(EditorEvent::FolderOps(d.clone(), state.clone(), ops.clone())),
            // the views are the file's (Obsidian's): not kept
            crate::table::FolderEvent::Views(_) => {}
        });
        let sub = cx.subscribe_in(&view, window, move |e, _, ev: &TableEvent, window, cx| match ev {
            TableEvent::Close => e.close_table(window, cx),
            TableEvent::Expand => e.open_table(id, window, cx),
            TableEvent::OpenPage(p) => cx.emit(EditorEvent::OpenPath(p.clone())),
            TableEvent::OpenNote(doc) => cx.emit(EditorEvent::OpenDoc(doc.clone())),
            TableEvent::LibraryChanged => cx.emit(EditorEvent::LibraryChanged),
            TableEvent::NoteSaved(n) => cx.emit(EditorEvent::NoteSaved(n.clone())),
            TableEvent::Toast(msg) => e.toast_kind(crate::ui::ToastKind::Info, msg, cx),
            TableEvent::Ask(p) => e.ask_table(id, p.clone(), cx),
            TableEvent::Shown => {}
        });
        self.datatables.folder_subs.insert(id, folder_sub);
        self.datatables.views.insert(id, (view, sub));
        // what the file says that the table can't: said, not dropped without a word (Obsidian would show fewer rows)
        if !skipped.is_empty() {
            let some = skipped.iter().take(3).cloned().collect::<Vec<_>>().join("、");
            let more = if skipped.len() > 3 { "…" } else { "" };
            self.toast_kind(crate::ui::ToastKind::Info, &crate::localized_format!(".base 里有 {} 项没有用上：{}{}", "Not used from the .base ({}): {}{}", skipped.len(), some, more), cx);
        }
        if self.table_file { self.open_table(id, window, cx); }
        cx.notify();
    }

    fn drag_table_width(&mut self, x: f32, (lo, hi): (f32, f32), cx: &mut Context<Self>) {
        let Some(r) = self.datatables.resize.as_mut() else { return };
        // both sides move: the table stays centred on the text column
        r.4 = (r.2 + 2. * r.3 * (x - r.1)).clamp(lo, hi);
        cx.notify();
    }

    fn end_table_width(&mut self, content: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _, w0, _, w)) = self.datatables.resize.take() else { return };
        if (w - w0).abs() < 1. { cx.notify(); return; }
        // back within a few points of the column: the column's width again
        self.set_table_width(id, ((w - content).abs() > 4.).then_some(w.round()), window, cx);
    }

    /// A 数据库 block's width (None: the text column's), as one undo step.
    fn set_table_width(&mut self, id: BlockId, width: Option<f32>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::DataTable(old)) = self.core.block(id).map(|b| b.kind.clone()) else { return };
        if self.core.set_table_ref(id, TableRef { width, ..old }) { self.changed(window, cx); }
        cx.notify();
    }

    /// A standalone 数据库: its one table fills the pane at once.
    pub fn open_table_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.table_file || self.datatables.open.is_some() { return }
        self.sync_tables(window, cx);
        if let Some(id) = self.core.doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::DataTable(_))).map(|b| b.id) { self.open_table(id, window, cx); }
    }

    pub(super) fn open_table(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_tables(window, cx);
        let Some(view) = self.datatables.views.get(&id).map(|v| v.0.clone()) else { return };
        self.menu = None;
        self.slash = None;
        self.datatables.open = Some(id);
        view.update(cx, |v, cx| { v.full = true; v.focus(window, cx); cx.notify(); });
        cx.notify();
    }

    /// Leave the full view for the page (a standalone file is left altogether).
    fn close_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.datatables.open.take() else { return };
        if let Some(view) = self.datatables.views.get(&id).map(|v| v.0.clone()) { view.update(cx, |v, cx| { v.finish(window, cx); v.full = v.standalone; cx.notify(); }); }
        if self.table_file { cx.emit(EditorEvent::Leave); } else { window.focus(&self.focus, cx); }
        cx.notify();
    }

    /// A standalone 数据库 opened from a note's 反向引用: its table full-pane, the `index`th record of
    /// the table shown selected and in sight.
    pub fn reveal_record(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.table_file { return }
        self.open_table_file(window, cx);
        let Some(view) = self.datatables.open.and_then(|id| self.datatables.views.get(&id)).map(|v| v.0.clone()) else { return };
        view.update(cx, |v, cx| v.reveal_record(index, cx));
    }

    /// The header's breadcrumb: back from a block's full view to its page.
    pub fn close_open_table(&mut self, window: &mut Window, cx: &mut Context<Self>) { if !self.table_file { self.close_table(window, cx); } }

    pub fn table_open(&self) -> bool { self.datatables.open.is_some() }

    /// Keep what the page's tables have in progress (a cell being edited): the page is being saved or left.
    pub fn commit_tables(&mut self, cx: &mut Context<Self>) {
        for (view, _) in self.datatables.views.values() { view.update(cx, |v, cx| v.commit_pending(cx)); }
    }

    /// ⌘F with a 数据库 in front: its own 查找 (the table full-pane, a database file's page, or a table
    /// in the page holding the keys), as the page's is for its text. False: the page's find is meant.
    pub fn find_in_table(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let view = self.datatables.open.and_then(|id| self.datatables.views.get(&id))
            .or_else(|| self.datatables.views.values().find(|v| v.0.focus_handle(cx).contains_focused(window, cx)))
            .map(|v| v.0.clone());
        let Some(view) = view else { return false };
        view.update(cx, |v, cx| v.open_find(window, cx));
        true
    }

    /// The open table belongs to the page (not a standalone file).
    pub fn table_block_open(&self) -> bool { self.datatables.open.is_some() && !self.table_file }

    pub(super) fn table_el(&self) -> Option<AnyElement> {
        let view = self.datatables.views.get(&self.datatables.open?)?.0.clone();
        Some(view.into_any_element())
    }

    /// A table in the page holds the keyboard: the page's own shortcuts stand aside.
    pub(super) fn tables_focused(&self, window: &Window, cx: &App) -> bool {
        self.datatables.views.values().any(|v| v.0.focus_handle(cx).contains_focused(window, cx))
    }

    /// The page has the keys: its text, a 数据库 in it or full-pane, its 画板, or anything open over them
    /// (a cell being edited, a dialog). ⌘Z / ⌘⇧Z are then this document's own, never the folders'.
    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.tables_focused(window, cx)
            || self.board_view().is_some_and(|b| b.read(cx).focus.contains_focused(window, cx))
    }

    /// The page is about to be replaced by another copy of itself (a version previewed, or back to
    /// now): its views go, so the next ones read the file the new page points at.
    pub fn reset_tables(&mut self) {
        self.datatables.views.clear();
        self.datatables.sources.clear();
        self.datatables.unavailable.clear();
        if self.datatables.open.take().is_some() { self.datatables.reopen = true; }
    }

    /// A standalone table's file moved (its page was renamed).
    pub fn table_file_at(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        if !self.table_file { return }
        // an Obsidian `.base`'s table is its folder's, wherever the file goes
        for (view, _) in self.datatables.views.values() { let state = view.read(cx).state.clone(); if state.read(cx).folder.is_none() { state.update(cx, |s, cx| s.moved(path, cx)); } }
    }

}
