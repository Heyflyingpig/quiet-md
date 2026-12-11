//! The header "…" menu, grouped into submenus (the group report, 2026-12-11): 页面设置 › (page width,
//! 全文首行缩进), 视图 › (阅读模式, 打字机模式, 专注模式 › with 段落聚焦, 显示引用列表, 窗口保持在最前),
//! find & replace; move, pin, 新建子文档; 在新窗口中打开, duplicate, 存为模板; 复制 › and 导出 ›
//! (PDF, Markdown…, 打印); document info, 版本历史, 历史评论; delete; 快捷键.

use crate::app::Workspace;
use crate::settings::display_title;
use crate::store::PageWidth;
use crate::design::{MenuItem, MenuSeparator, Popover, menu};
use crate::design::Pointer;
use crate::ui::TipExt;
use gpui::{prelude::FluentBuilder, *};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DocSub {
    /// 页面设置 ›: the page width, 全文首行缩进
    Width,
    /// 视图 ›: how the page is seen
    View,
    /// 视图 › 专注模式 ›, 视图 › staying open beside it
    Focus,
    /// 复制 ›
    Copy,
    /// 导出 ›: the formats, 打印
    Export,
}

const MENU_W: f32 = crate::design::menu_w::MD;
/// The menu's padding (`design::menu`): a submenu's first item sits this far below its top.
const PAD: f32 = menu::PAD;

thread_local! {
    /// Where the rows with a submenu were last painted, so the submenu levels with its row wherever
    /// the row is: no counting rows and dividers above it, and right after the menu scrolls.
    static ROWS: std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>> = Default::default();
}

/// What a page's 「…」 holds, by what the page is: each kind its own list, nothing in it that the
/// page can't do. How the page is seen comes first (页宽, then the 阅读模式, 显示引用列表 and
/// 窗口保持在最前 switches: the user's order, 2026-11-25; 打字机模式 and 专注模式, a document's only, after 阅读模式),
/// then what is done to it.
#[derive(Clone, Copy, PartialEq)]
enum Item { Setup, View, Read, Typewriter, Focus, Paragraph, FocusToggle, Refs, OnTop, Find, IndentAll, Move, Pin, Child, Window, Copy, Template, CopyMenu, Export, CopyMd, CopyPath, CopyRel, Print, Info, History, Comments, Delete, Shortcuts, Rule }

/// The page open: a document, one with a 画板 opened in its place, a 画板 file, a 数据库 file.
#[derive(Clone, Copy, PartialEq)]
enum Page { Doc, Board, BoardFile, Table }

fn items(page: Page, child: bool) -> Vec<Item> {
    use Item::*;
    let child: &[Item] = if child { &[Child] } else { &[] };
    let top_rule: &[Item] = if crate::on_top::SUPPORTED { &[OnTop, Rule] } else { &[] };
    let list: Vec<&[Item]> = match page {
        // 在新窗口中打开 where the sidebar row's menu has it: after 新建子文档, before 创建副本
        Page::Doc => vec![&[Setup, View, Find, Rule, Move, Pin], child, &[Rule, Window, Copy, Template, Rule, CopyMenu, Export, Rule, Info, History, Comments, Rule, Delete, Rule, Shortcuts]],
        // a board isn't the page: no page setup, no find in its text, its own shortcut help (`?`)
        Page::Board => vec![&[View, Rule, Move, Pin], child, &[Rule, Window, Copy, Template, Rule, CopyMenu, Export, Rule, Info, History, Rule, Delete]],
        // a board file: no Markdown, no reading mode or references either
        Page::BoardFile => vec![top_rule, &[Move, Pin, Rule, Window, Copy, Template, Rule, CopyMenu, Export, Rule, Info, History, Rule, Delete]],
        // a 数据库 file: the file's own things; finding, exporting and copying are the table's (its bar)
        Page::Table => vec![top_rule, &[Move, Pin, Rule, Window, Copy, Template, Rule, CopyMenu, Rule, History, Rule, Delete]],
    };
    // the web and a phone have one window: no 在新窗口中打开; 复制 › only when it holds something
    let copy = !sub_items(page).copy.is_empty();
    let list: Vec<Item> = list.concat().into_iter().filter(|i| !(cfg!(any(target_family = "wasm", mobile)) && *i == Window) && (copy || *i != CopyMenu)).collect();
    tidy(list)
}

/// What a page's submenus hold: 视图 ›'s rows, 复制 ›'s.
struct SubItems { view: Vec<Item>, copy: Vec<Item> }

fn sub_items(page: Page) -> SubItems {
    use Item::*;
    let top: &[Item] = if crate::on_top::SUPPORTED { &[OnTop] } else { &[] };
    let view: Vec<Item> = match page {
        Page::Doc => [&[Read, Typewriter, Focus, Rule, Refs][..], top].concat(),
        Page::Board => [&[Read, Rule, Refs][..], top].concat(),
        Page::BoardFile | Page::Table => vec![],
    };
    let copy: &[Item] = if matches!(page, Page::Doc | Page::Board) { &[CopyMd, CopyPath, CopyRel] } else { &[CopyPath, CopyRel] };
    // nor a path another program can open on the web or a phone (copy_path; a phone's are inside the app)
    let copy = copy.iter().copied().filter(|i| !(cfg!(any(target_family = "wasm", mobile)) && matches!(i, CopyPath | CopyRel))).collect();
    SubItems { view, copy }
}

/// No rule first, last or after another.
fn tidy(list: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    for i in list { if i != Item::Rule || out.last().is_some_and(|l| *l != Item::Rule) { out.push(i) } }
    while out.last() == Some(&Item::Rule) { out.pop(); }
    out
}

/// Records where the row `key` is painted (a submenu's row).
fn record_row(key: &'static str) -> impl IntoElement {
    canvas(move |b, _, _| ROWS.with(|m| { m.borrow_mut().insert(key, b); }), |_, _, _, _| {}).absolute().inset_0()
}

/// A row; one whose submenu is open stays lit (`open`).
fn menu_item(id: &'static str, ic: &'static str, label: impl Into<SharedString>, sub: bool, open: bool) -> MenuItem {
    MenuItem::new(id).icon(ic).label(crate::settings::label(label.into())).submenu(sub).open(open)
}

/// 下载为's text-only items.
pub(crate) fn sub_item(id: &'static str, label: &'static str) -> MenuItem {
    MenuItem::new(id).label(crate::settings::label(label))
}

fn divider() -> MenuSeparator { MenuSeparator::new() }

/// `f` on this window's workspace, for what a component calls without a view at hand (a keyboard
/// menu's `close`: `Popover::keyboard`).
pub(crate) fn on_ws(cx: &Context<Workspace>, f: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {
    let ws = cx.entity().downgrade();
    move |_, cx| { let _ = ws.update(cx, |w, cx| f(w, cx)); }
}

impl Workspace {
    /// 下载为 › PNG / SVG… (the board's image export dialog) or Excalidraw (its 另存为…), for the open board.
    fn board_files(&mut self, scene: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_doc_menu(cx);
        let Some(view) = self.editor.as_ref().and_then(|e| e.read(cx).board_view()) else { return };
        view.update(cx, |v, cx| if scene { crate::board::chrome::export::save_scene(v, window, cx) } else { crate::board::chrome::export::open(v, window, cx) });
        cx.notify();
    }

    pub(crate) fn close_doc_menu(&mut self, cx: &mut Context<Self>) {
        self.doc_menu = false;
        self.doc_sub = None;
        cx.notify();
    }

    pub fn set_page_width(&mut self, width: PageWidth, cx: &mut Context<Self>) {
        let Some(id) = self.current.clone() else { return };
        if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) {
            e.meta.width = Some(width);
        }
        let _ = self.store.set_width(&id, width);
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| {
                e.page_width = Some(width);
                cx.notify();
            });
        }
        cx.notify();
    }

    /// The document as it stands: the open editor's copy, or the file on disk.
    pub(crate) fn doc_of(&mut self, id: &str, cx: &mut Context<Self>) -> Option<crate::model::Document> {
        if self.current.as_deref() == Some(id) {
            self.flush(cx);
            return self.editor.as_ref().map(|ed| ed.read(cx).core.doc.clone());
        }
        self.store.load(id).ok()
    }

    /// 创建副本: "<标题> 副本", opened once it is written.
    pub fn duplicate_doc(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_doc_menu(cx);
        self.row_menu = None;
        self.copy_docs(&[id.to_string()], true, crate::settings::tr("创建副本", "Duplicate"), window, cx);
    }

    /// 转换为 Markdown / 转换为 Quiet 文档 (#312): asks first, listing it,
    /// when the other format cannot keep something.
    pub fn ask_convert(&mut self, id: &str, markdown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_doc_menu(cx);
        self.row_menu = None;
        if self.current.as_deref() == Some(id) {
            let retry = id.to_string();
            if !self.save_before(cx, move |w, window, cx| w.ask_convert(&retry, markdown, window, cx)) { return; }
        }
        if !self.document_peers(id, window, cx).is_empty() {
            self.show_toast_kind(crate::ui::ToastKind::Error, crate::settings::tr("请先关闭正在编辑这篇文档的其他窗口，再转换", "Close the other windows editing this document first, then convert it"), cx);
            return;
        }
        // (Markdown's front matter goes over as the page's 属性.)
        let losses = if !markdown { vec![] } else {
            match self.store.load(id) {
                Ok(doc) => crate::markdown::losses(&doc),
                Err(e) => return self.convert_failed(&e, cx),
            }
        };
        if losses.is_empty() { return self.convert_doc(id, markdown, window, cx); }
        self.confirm = Some(crate::app::Confirm::Convert { id: id.to_string(), markdown, losses });
        cx.notify();
    }

    /// The conversion itself; the open document is reopened in its new format.
    pub(crate) fn convert_doc(&mut self, id: &str, markdown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy || self.tree_writes_pending() { return; }
        let open = self.current.as_deref() == Some(id);
        if open {
            let retry = id.to_string();
            if !self.save_before(cx, move |w, window, cx| w.convert_doc(&retry, markdown, window, cx)) { return; }
        }
        if let Err(e) = self.store.convert(id, markdown) { return self.convert_failed(&e, cx); }
        if open {
            self.save_task = None;
            self.unsaved = false;
            self.current = None;
            self.editor = None;
            self.editor_sub = None;
        }
        let (entries, trash) = (self.store.list(), self.store.list_trash());
        self.sync_peers(cx, &entries, Some(&trash));
        self.entries.set(entries);
        self.trash = trash;
        self.sort();
        if open {
            let view = self.view;
            self.open(id, window, cx);
            self.view = view;
        }
        let warnings = self.store.take_warnings();
        if warnings.is_empty() { self.show_toast(if markdown { crate::settings::tr("已转换为 Markdown", "Converted to Markdown") } else { crate::settings::tr("已转换为 Quiet 文档", "Converted to a Quiet document") }, cx); }
        else { self.show_toast_kind(crate::ui::ToastKind::Error, &warnings.iter().map(|s| crate::settings::diagnostic(s)).collect::<Vec<_>>().join(crate::settings::tr("；", "; ")), cx); }
        cx.notify();
    }

    fn convert_failed(&mut self, e: &anyhow::Error, cx: &mut Context<Self>) {
        let msg = crate::localized_format!("转换失败：{}", "Could not convert document: {}", crate::settings::diagnostic(&e.to_string()));
        self.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
        self.status = crate::app::SaveStatus::Failed(msg);
        cx.notify();
    }

    /// 创建副本 of each of `ids` ("<标题> 副本", beside it; a folder with
    /// everything in it, `Store::duplicate`), written off the window's thread
    /// as 删除 is: the copies show when they are on disk, from the list read
    /// back, one step of 撤销 (`label`) for them all. 上层优先: what a picked
    /// folder holds is copied once, with it. `open`: the copy is opened then.
    pub(crate) fn copy_docs(&mut self, ids: &[String], open: bool, label: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        let later = ids.to_vec();
        if self.after_tree_writes(move |w, window, cx| w.copy_docs(&later, open, label, window, cx)) { return; }
        // What is copied is what is on disk: the open document and the 数据库 are written first.
        crate::table::flush_all(cx);
        let retry = ids.to_vec();
        if !self.save_before(cx, move |w, window, cx| w.copy_docs(&retry, open, label, window, cx)) { return; }
        let ids = crate::tree::Tree::new(&self.entries).outermost(ids);
        let current = self.current.clone().zip(self.editor.as_ref().map(|e| e.read(cx).core.doc.title.text.clone()));
        let mut writers: Vec<(String, u64, crate::store::Store, Vec<(String, String)>)> = vec![];
        for id in ids.iter().filter(|id| crate::shared_store::top_of_row(id).is_none()) {
            // the editor's title for the open document: the list may not have caught up with it
            let title = match &current { Some((c, t)) if c == id => t.clone(), _ => self.entries.iter().find(|e| &e.id == id).map(|e| e.title.clone()).unwrap_or_default() };
            let job = (id.clone(), crate::localized_format!("{} 副本", "{} copy", display_title(&title)));
            let Some(key) = self.store.top_of(id) else { continue };
            match writers.iter_mut().find(|(k, _, _, _)| *k == key) {
                Some((_, _, _, v)) => v.push(job),
                // with the window's count of writes: the window's library takes the writer over afterwards
                None => if let Some((k, n, w)) = self.store.writers(std::slice::from_ref(&key)).pop() { writers.push((k, n, w, vec![job])); },
            }
        }
        if writers.is_empty() { return; }
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let keys = self.sidebar_keys(window, cx);
        let task = cx.background_executor().spawn(async move {
            let (mut made, mut errors, mut changes, mut listed) = (vec![], vec![], vec![], vec![]);
            for (key, n, mut writer, jobs) in writers {
                let journal = writer.track_file_changes();
                for (id, title) in jobs {
                    match writer.duplicate(&id, &title) {
                        Ok(new) => made.push(new),
                        Err(e) => errors.push(crate::localized_format!("创建副本失败：{}", "Could not duplicate document: {}", crate::settings::diagnostic(&e.to_string()))),
                    }
                }
                errors.extend(writer.take_warnings().iter().map(|s| crate::settings::diagnostic(s)));
                let list = writer.list();
                changes.extend(journal.take());
                listed.push((key, n, writer, list));
            }
            (made, errors, changes, listed)
        });
        self.batch = None;
        self.row_menu = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let (made, errors, changes, listed) = task.await;
            let _ = this.update_in(cx, move |w, window, cx| {
                let mut entries = None;
                // the window's library takes the writer over (as a move's or an undo's): the copy opens
                // from its row at once, not only after the library is next read
                for (key, n, writer, list) in listed { entries = Some(w.store.adopt_written(&key, n, writer, list)); }
                if let Some(entries) = entries {
                    w.sync_peers(cx, &entries, None);
                    w.entries.set(entries);
                    w.sort();
                }
                w.remember_file_changes(changes, label);
                w.sync_sub_pages(cx);
                if !errors.is_empty() {
                    let msg = errors.join("；");
                    w.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
                    w.status = crate::app::SaveStatus::Failed(msg);
                }
                // the copy is on disk and the window's: the task is over, so opening it (`save_before`) isn't held back
                drop(task_guard);
                if open && let [new] = &made[..] { w.reveal_in_tree(new); w.open_beside(new, keys, window, cx); }
                cx.notify();
            });
        }).detach();
    }

    /// 查找和替换 (also ⌘F / ⌘⇧H).
    pub fn find_in_doc(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_doc_menu(cx);
        // the document's text is hidden under an open board
        if self.editor.as_ref().is_some_and(|e| e.read(cx).board_open()) { return; }
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| e.open_find(replace, window, cx));
        }
    }

    pub(crate) fn render_doc_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.doc_menu {
            return vec![];
        }
        let Some(id) = self.current.clone() else { return vec![] };
        let entry = self.entries.iter().find(|e| e.id == id);
        let pinned = entry.is_some_and(|e| e.meta.pinned);
        let width = entry.and_then(|e| e.meta.width).unwrap_or_else(crate::settings::page_width);
        let refs_shown = !entry.is_some_and(|e| e.meta.refs_hidden);
        // which list the 「…」 shows (`items`)
        let page = self.editor.as_ref().map_or(Page::Doc, |e| { let e = e.read(cx); if e.table_file { Page::Table } else if e.board_file { Page::BoardFile } else if e.board_open() { Page::Board } else { Page::Doc } });
        let reading = self.reading();
        if crate::theme::compact(f32::from(window.viewport_size().width)) {
            return vec![self.render_doc_sheet(&id, (pinned, refs_shown, reading), (page != Page::Doc, matches!(page, Page::BoardFile | Page::Table)), window, cx)];
        }
        let typewriter = crate::settings::typewriter();
        let on_top = self.on_top;
        let focus = self.focus_mode.switch();
        let sub = self.doc_sub;
        let hover_sub = |s: Option<DocSub>| {
            crate::design::sub_hover(cx.listener(move |w: &mut Workspace, hovered: &bool, _, cx| {
                if *hovered && w.doc_sub != s {
                    w.doc_sub = s;
                    cx.notify();
                }
            }))
        };
        let sub_bounds = self.doc_sub_bounds.clone();
        // 新建子文档 (#357): under a document of the library.
        // not on iOS: child pages stay low-key there (the sheet below leaves it out too)
        let child = matches!(page, Page::Doc | Page::Board) && !cfg!(mobile) && self.takes_children(&id);
        // an `.html` or a `.base` is read, never written: no versions of it to keep or look back on
        let read_only_file = entry.is_some_and(|e| e.meta.read_only_file());
        let list: Vec<Item> = items(page, child).into_iter().filter(|i| !(read_only_file && matches!(i, Item::History))).collect();
        // → opens a row's submenu from the keyboard, as the pointer resting on it does
        let open_sub = |s: DocSub| on_ws(cx, move |w, cx| { w.doc_sub = Some(s); cx.notify(); });
        let mut menu = Popover::new("doc-menu")
            .menu()
            .keyboard(on_ws(cx, |w, cx| w.close_doc_menu(cx)))
            .w(px(MENU_W))
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if sub_bounds.get().is_none_or(|b| !b.contains(&ev.position)) {
                    w.close_doc_menu(cx);
                }
            }));
        let paragraph = crate::settings::paragraph_focus();
        // A row, in the menu or in one of its submenus; `stay`: the submenu its pointer keeps open
        // (none in the menu itself, 视图's under 专注模式 ›'s rows' neighbours).
        let make = |item: Item, stay: Option<DocSub>| -> AnyElement {
            let (pin_id, mv_id, del_id, dup_id, print_id, child_id, window_id) = (id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone(), id.clone());
            let tpl_id = dup_id.clone();
            // a row that opens a submenu: lit while it is open, levelled with by its submenu (`record_row`)
            let opener = |key: &'static str, glyph: &'static str, label: &'static str, s: DocSub| {
                let open = sub == Some(s) || (s == DocSub::View && sub == Some(DocSub::Focus));
                menu_item(key, glyph, label, true, open).child(record_row(key)).opens(open_sub(s)).on_hover(hover_sub(Some(s))).into_any_element()
            };
            let k = crate::shortcuts::hint;
            match item {
                Item::Rule => divider().into_any_element(),
                Item::Setup => opener("dm-width", "page-width", crate::settings::tr("页面设置", "Page Setup"), DocSub::Width),
                Item::View => opener("dm-view", "eye", crate::settings::tr("视图", "View"), DocSub::View),
                Item::Focus => opener("dm-focus", crate::focus::ICON, crate::settings::tr("专注模式", "Focus Mode"), DocSub::Focus),
                Item::CopyMenu => opener("dm-copy-menu", "copy", crate::settings::text("复制"), DocSub::Copy),
                Item::Export => opener("dm-export", "export", crate::settings::tr("导出", "Export"), DocSub::Export),
                // switch rows keep the menu open (`MenuItem::switch`): the click flips, nothing else
                Item::Read => menu_item("dm-read", "eye-open", crate::settings::text("阅读模式"), false, false)
                    .switch(reading)
                    .shortcut(k("workspace::ReadMode", "⌃ + ⌥ + V"))
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| w.set_mode(!reading, window, cx))).into_any_element(),
                Item::Typewriter => menu_item("dm-typewriter", crate::typewriter::ICON, crate::settings::tr("打字机模式", "Typewriter Mode"), false, false)
                    .switch(typewriter)
                    .shortcut(k("workspace::ToggleTypewriter", if cfg!(target_os = "macos") { "⌘ + Control + T" } else { "Alt + Shift + T" }))
                    .tip_right(crate::settings::tr("正在写的一行停在窗口中间", "Keeps the line you write in the middle"), None)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, _, cx| w.set_typewriter(!typewriter, false, cx))).into_any_element(),
                // 段落聚焦: its own switch, in 专注模式 or out of it (typewriter.rs)
                Item::Paragraph => menu_item("dm-paragraph-focus", "", crate::settings::tr("段落聚焦", "Paragraph Focus"), false, false)
                    .switch(paragraph)
                    .shortcut(k("workspace::ToggleParagraphFocus", "⌘ + ⇧ + F"))
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, _, cx| w.set_paragraph_focus(!paragraph, false, cx))).into_any_element(),
                Item::FocusToggle => menu_item("dm-focus-toggle", "", if focus { crate::settings::tr("退出专注模式", "Exit Focus Mode") } else { crate::settings::tr("进入专注模式", "Enter Focus Mode") }, false, false)
                    .shortcut(crate::focus::hint())
                    .tip_right(crate::settings::tr("只留正文，鼠标移到顶部可退出", "Just the page; point at the top to exit"), None)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, _, cx| { w.close_doc_menu(cx); w.focus_switch(cx) })).into_any_element(),
                Item::Refs => menu_item("dm-refs", "list", crate::settings::text("显示引用列表"), false, false)
                    .switch(refs_shown)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, _, cx| w.ask_refs(!refs_shown, cx))).into_any_element(),
                Item::OnTop => menu_item("dm-on-top", crate::on_top::ICON, crate::settings::tr("窗口保持在最前", "Keep Window on Top"), false, false)
                    .switch(on_top)
                    .tip_right(crate::settings::tr("窗口会一直显示在其他应用的窗口之上", "Stays above other apps' windows"), None)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| w.set_on_top(!on_top, window, cx))).into_any_element(),
                Item::Find => menu_item("dm-find", "text-search", crate::settings::text("查找和替换"), false, false)
                    .shortcut(k("workspace::FindInDoc", "⌘ + F"))
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, window, cx| w.find_in_doc(false, window, cx))).into_any_element(),
                Item::Move => menu_item("dm-move", "folder-input", crate::settings::text("移动到"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.close_doc_menu(cx);
                        w.open_move(vec![mv_id.clone()], window, cx);
                    })).into_any_element(),
                Item::Pin => menu_item("dm-pin", if pinned { "pin-off" } else { "pin" }, if pinned { crate::settings::text("从“置顶”移除") } else { crate::settings::text("添加到“置顶”") }, false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.toggle_pin(&pin_id, cx);
                        w.close_doc_menu(cx);
                    })).into_any_element(),
                Item::Child => menu_item("dm-child", "plus", crate::settings::tr("新建子文档", "New child page"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| { w.close_doc_menu(cx); w.new_child(&child_id, window, cx); })).into_any_element(),
                // as the sidebar row's: from a main window a window of its own, sized and with the sidebar as
                // this one; from a document's own window, the window showing it comes forward (`show_document`)
                Item::Window => menu_item("dm-window", "copy", crate::settings::text("在新窗口中打开"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.close_doc_menu(cx);
                        let (id, opener, main) = (window_id.clone(), w.opener(window), w.frame == crate::quick_note::Frame::Main);
                        cx.defer(move |cx| if main { crate::quick_note::open_document(Some(id), opener, cx) } else { crate::quick_note::show_document(id, None, cx) });
                    })).into_any_element(),
                Item::Copy => menu_item("dm-copy", "copy", crate::settings::text("创建副本"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| w.duplicate_doc(&dup_id, window, cx))).into_any_element(),
                // 存为模板 (#603): a copy in the top-level folder's templates folder, for 新建 › 从模板新建
                Item::Template => menu_item("dm-template", "template", crate::settings::tr("存为模板", "Save as Template"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, _, cx| w.save_as_template(&tpl_id, cx))).into_any_element(),
                Item::CopyMd => menu_item("dm-copy-md", "doc-md", crate::settings::text("复制为 Markdown"), false, false)
                    .shortcut(k("editor::CopyMarkdown", "⌘ + ⇧ + C"))
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, _, cx| {
                        w.close_doc_menu(cx);
                        if let Some(ed) = w.editor.clone() {
                            ed.update(cx, |e, cx| e.copy_markdown(cx));
                            w.show_toast(crate::settings::text("已复制为 Markdown"), cx);
                        }
                    })).into_any_element(),
                // 复制路径 / 复制相对路径 (#549), as the sidebar row's: the file, for an AI tool to open
                Item::CopyPath | Item::CopyRel => {
                    let rel = item == Item::CopyRel;
                    let (key, label, action, keys) = if rel { ("dm-copy-rel", crate::settings::tr("复制相对路径", "Copy Relative Path"), "workspace::CopyRelativePath", "⌘ + ⌥ + ⇧ + R") } else { ("dm-copy-path", crate::settings::tr("复制路径", "Copy Path"), "workspace::CopyPath", "⌘ + ⌥ + ⇧ + C") };
                    menu_item(key, "copy", label, false, false)
                        .shortcut(k(action, keys))
                        .on_hover(hover_sub(stay))
                        .on_click(cx.listener(move |w, _, _, cx| { w.close_doc_menu(cx); w.copy_path(&print_id, rel, cx); })).into_any_element()
                }
                Item::Print => menu_item("dm-print", "printer", crate::settings::text("打印"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, window, cx| w.print_doc(&print_id, window, cx))).into_any_element(),
                Item::IndentAll => menu_item("dm-indent-all", "indent-increase", crate::settings::text("全文首行缩进"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, window, cx| {
                        w.close_doc_menu(cx);
                        if let Some(ed) = w.editor.clone() {
                            ed.update(cx, |e, cx| e.indent_all_paragraphs(window, cx));
                        }
                    })).into_any_element(),
                Item::Info => menu_item("dm-info", "info", crate::settings::text("文档信息"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, window, cx| w.open_doc_info(window, cx))).into_any_element(),
                Item::History => menu_item("dm-history", "restore", crate::settings::tr("版本历史", "Version history"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, window, cx| {
                        w.close_doc_menu(cx);
                        if let Some(id) = w.current.clone() { w.open_history(&id, window, cx) }
                    })).into_any_element(),
                // 历史评论 (飞书's, right after 历史记录): the page's solved comments
                Item::Comments => menu_item("dm-comments", "comment", crate::settings::tr("历史评论", "Comment history"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, _, cx| {
                        w.close_doc_menu(cx);
                        if let Some(ed) = w.editor.clone() { ed.update(cx, |e, cx| e.toggle_history(cx)); }
                    })).into_any_element(),
                Item::Delete => menu_item("dm-delete", "bin", crate::settings::text("删除"), false, false)
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(move |w, _, _, cx| w.ask_delete(&del_id, cx))).into_any_element(),
                // in no other menu (the menu bar has none): here, with its key
                Item::Shortcuts => menu_item("dm-shortcuts", "keyboard", crate::settings::text("快捷键"), false, false)
                    .shortcut(k("workspace::ToggleShortcuts", "⌘ + /"))
                    .on_hover(hover_sub(stay))
                    .on_click(cx.listener(|w, _, _, cx| {
                        w.close_doc_menu(cx);
                        w.shortcuts = true;
                        cx.notify();
                    })).into_any_element(),
            }
        };
        for item in &list { menu = menu.child(make(*item, None)); }
        // hung from the measured button; not yet measured: not drawn yet
        let Some(b) = self.more_btn_bounds.get() else { return vec![] };
        let (at, _) = crate::design::hang(b, crate::design::Align::End, None);
        let (right, menu_top) = (at.x, at.y);
        let mut out = vec![
            deferred(anchored().anchor(Anchor::TopRight).position(point(right, menu_top)).child(menu.fit(crate::design::room(point(right, menu_top), Anchor::TopRight))))
                .with_priority(2)
                .into_any_element(),
        ];
        // Submenus open to the left, 4px from their row's menu, level with their row; on the right when
        // the left has no room (`design::beside`). The outside press leaves the menu open on any of them.
        let record = self.doc_sub_bounds.clone();
        record.set(None);
        let recorder = move || {
            let record = record.clone();
            canvas(move |b, _, _| record.set(Some(record.get().map_or(b, |r| r.union(&b)))), |_, _, _, _| {}).absolute().inset_0()
        };
        let ws = cx.entity().downgrade();
        // Esc or ← in a submenu shuts it, back to the menu it came from
        let shut_to = move |to: Option<DocSub>| { let ws = ws.clone(); move |_: &mut Window, cx: &mut App| { let _ = ws.update(cx, |w, cx| { w.doc_sub = to; cx.notify(); }); } };
        // `w`: one of the menu widths, wide enough for a label beside its keys and its switch
        let sub_menu = |key: &'static str, rows: Vec<Item>, stay: DocSub, back: Option<DocSub>, w: f32| {
            rows.into_iter().fold(Popover::new(key).menu().submenu().keyboard(shut_to(back)).w(px(w)).child(recorder()), |m, i| m.child(make(i, Some(stay)))).into_any_element()
        };
        let lists = sub_items(page);
        // a submenu beside its row as last painted: the row's menu's span across, its top a padding above the row
        let beside_row = |key: &'static str, el: AnyElement| ROWS.with(|m| m.borrow().get(key).copied()).map(|row| {
            let span = Bounds::new(point(row.left() - px(PAD), row.top() - px(PAD)), size(row.size.width + px(2. * PAD), px(0.)));
            deferred(crate::design::beside(span, 4., true).child(el)).with_priority(2).into_any_element()
        });
        let view = || sub_menu("dm-view-menu", lists.view.clone(), DocSub::View, None, crate::design::menu_w::LG);
        let subs: Vec<(&'static str, AnyElement)> = match sub {
            Some(DocSub::View) => vec![("dm-view", view())],
            // 专注模式 › inside 视图 ›
            Some(DocSub::Focus) => vec![("dm-view", view()), ("dm-focus", sub_menu("dm-focus-menu", vec![Item::Paragraph, Item::Rule, Item::FocusToggle], DocSub::Focus, Some(DocSub::View), crate::design::menu_w::MD))],
            Some(DocSub::Copy) => vec![("dm-copy-menu", sub_menu("dm-copy-sub", lists.copy.clone(), DocSub::Copy, None, crate::design::menu_w::LG))],
            Some(DocSub::Export) => {
                let (pdf, md) = (id.clone(), id.clone());
                let mut m = Popover::new("dm-export-menu").menu().submenu().keyboard(shut_to(None)).w(px(crate::design::menu_w::SM)).child(recorder())
                    .when(crate::printing::SUPPORTED, |d| d.child(sub_item("dm-pdf", "PDF").on_click(cx.listener(move |w, _, window, cx| w.export_pdf(&pdf, window, cx)))))
                    // a board file has no Markdown; a board (open or a file) has its picture and its `.excalidraw`
                    .when(page != Page::BoardFile, |d| d.child(sub_item("dm-md", "Markdown").on_click(cx.listener(move |w, _, _, cx| w.open_export_md(&md, cx)))))
                    .when(matches!(page, Page::Board | Page::BoardFile), |d| d
                        .child(sub_item("dm-board-image", "PNG / SVG…").on_click(cx.listener(|w, _, window, cx| w.board_files(false, window, cx))))
                        .child(sub_item("dm-board-scene", "Excalidraw").on_click(cx.listener(|w, _, window, cx| w.board_files(true, window, cx)))));
                if crate::printing::SUPPORTED { m = m.child(divider()).child(make(Item::Print, Some(DocSub::Export))); }
                vec![("dm-export", m.into_any_element())]
            }
            Some(DocSub::Width) | None => vec![],
        };
        out.extend(subs.into_iter().filter_map(|(key, el)| beside_row(key, el)));
        if sub == Some(DocSub::Width) {
            let indent = (page == Page::Doc).then(|| make(Item::IndentAll, Some(DocSub::Width)));
            let panel = self.width_panel(width, indent, cx).submenu().keyboard(shut_to(None)).child(recorder()).into_any_element();
            out.extend(beside_row("dm-width", panel));
        }
        out
    }

    /// A phone's "…": as iOS presents more actions, a sheet up from the
    /// bottom edge (it scrolls on a short screen) instead of a tall menu off
    /// the button. The everyday four (置顶, 收藏, 查找, 移动到) are tiles on top,
    /// the rest grouped rows, 删除 red and last; 页宽设置 (a phone's page is
    /// its width), 打印 and 快捷键 (no keyboard) aren't offered.
    fn render_doc_sheet(&self, id: &str, (pinned, refs_shown, reading): (bool, bool, bool), (board, board_file): (bool, bool), window: &Window, cx: &mut Context<Self>) -> AnyElement {
        use crate::design::{color, icon, R};
        let t = crate::settings::text;
        let tile = |tid: &'static str, glyph: &'static str, label: SharedString, on: bool| {
            div().id(tid).flex_1().min_w_0().h(px(72.)).flex().flex_col().items_center().justify_center().gap(px(6.))
                .rounded(px(R)).bg(color::muted()).cursor_pointer().active(|s| s.bg(color::accent()))
                .child(icon(glyph, 22., if on { color::primary() } else { color::foreground() }))
                .child(div().max_w_full().px(px(4.)).truncate().text_size(px(13.)).text_color(color::foreground()).child(label))
        };
        let row = |rid: &'static str, glyph: &'static str, label: SharedString, danger: bool| {
            let fg = if danger { color::destructive() } else { color::foreground() };
            div().id(rid).h(px(48.)).px(px(16.)).flex().items_center().gap(px(12.)).cursor_pointer().active(|s| s.bg(color::accent()))
                .child(icon(glyph, 22., fg))
                .child(div().flex_1().min_w_0().truncate().text_size(px(17.)).text_color(fg).child(label))
        };
        let card = |rows: Vec<AnyElement>| {
            let n = rows.len();
            div().w_full().flex_none().flex().flex_col().rounded(px(R)).overflow_hidden().bg(color::muted())
                .children(rows.into_iter().enumerate().flat_map(move |(i, r)| {
                    let sep = (i + 1 < n).then(|| div().ml(px(50.)).h(px(0.5)).bg(color::border()).into_any_element());
                    std::iter::once(r).chain(sep)
                }))
                .into_any_element()
        };
        let (pin_id, mv_id, del_id, dup_id, child_id, md_id) = (id.to_string(), id.to_string(), id.to_string(), id.to_string(), id.to_string(), id.to_string());
        let mut tiles = vec![
            tile("ds-pin", if pinned { "pin-off" } else { "pin" }, if pinned { t("从“置顶”移除") } else { crate::settings::tr("置顶", "Pin") }.into(), pinned)
                .on_click(cx.listener(move |w, _, _, cx| { w.toggle_pin(&pin_id, cx); w.close_doc_menu(cx); })).into_any_element(),
        ];
        if !board { tiles.push(tile("ds-find", "text-search", crate::settings::tr("查找", "Find").into(), false)
            .on_click(cx.listener(|w, _, window, cx| w.find_in_doc(false, window, cx))).into_any_element()); }
        tiles.push(tile("ds-move", "folder-input", t("移动到").into(), false)
            .on_click(cx.listener(move |w, _, window, cx| { w.close_doc_menu(cx); w.open_move(vec![mv_id.clone()], window, cx); })).into_any_element());
        let mut make = vec![];
        // 新建子文档 is the desktop's (child pages kept low-key, for Feishu's documents)
        if !board_file && !cfg!(mobile) && self.takes_children(id) {
            make.push(row("ds-child", "plus", crate::settings::tr("新建子文档", "New child page").into(), false)
                .on_click(cx.listener(move |w, _, window, cx| { w.close_doc_menu(cx); w.new_child(&child_id, window, cx); })).into_any_element());
        }
        make.push(row("ds-copy", "copy", t("创建副本").into(), false)
            .on_click(cx.listener(move |w, _, window, cx| w.duplicate_doc(&dup_id, window, cx))).into_any_element());
        let tpl_id = id.to_string();
        make.push(row("ds-template", "template", crate::settings::tr("存为模板", "Save as Template").into(), false)
            .on_click(cx.listener(move |w, _, _, cx| w.save_as_template(&tpl_id, cx))).into_any_element());
        if !board_file {
            make.push(row("ds-copy-md", "doc-md", t("复制为 Markdown").into(), false)
                .on_click(cx.listener(|w, _, _, cx| {
                    w.close_doc_menu(cx);
                    if let Some(ed) = w.editor.clone() { ed.update(cx, |e, cx| e.copy_markdown(cx)); w.show_toast(crate::settings::text("已复制为 Markdown"), cx); }
                })).into_any_element());
        }
        make.push(row("ds-export-md", "export", crate::settings::tr("导出 Markdown", "Export Markdown").into(), false)
            .on_click(cx.listener(move |w, _, _, cx| { w.close_doc_menu(cx); w.open_export_md(&md_id, cx); })).into_any_element());
        // Phones and tablets: the document's file to the share sheet (AirDrop, Messages, another app).
        if cfg!(mobile) && let Some(path) = self.store.file_path(id) {
            make.push(row("ds-share", "share", crate::settings::tr("分享…", "Share…").into(), false)
                .on_click(cx.listener(move |w, _, _, cx| { w.close_doc_menu(cx); cx.open_with_system(&path); })).into_any_element());
        }
        let about = vec![
            row("ds-info", "info", t("文档信息").into(), false)
                .on_click(cx.listener(|w, _, window, cx| w.open_doc_info(window, cx))).into_any_element(),
            row("ds-history", "restore", crate::settings::tr("版本历史", "Version history").into(), false)
                .on_click(cx.listener(|w, _, window, cx| { w.close_doc_menu(cx); if let Some(id) = w.current.clone() { w.open_history(&id, window, cx) } })).into_any_element(),
        ];
        let switches = (!board_file).then(|| vec![
            row("ds-read", "eye-open", t("阅读模式").into(), false).child(crate::design::Switch::new(reading))
                .on_click(cx.listener(move |w, _, window, cx| { crate::phone::haptic(crate::phone::Haptic::Selection); w.close_doc_menu(cx); w.set_mode(!reading, window, cx); })).into_any_element(),
            row("ds-refs", "list", t("显示引用列表").into(), false).child(crate::design::Switch::new(refs_shown))
                .on_click(cx.listener(move |w, _, _, cx| { crate::phone::haptic(crate::phone::Haptic::Selection); w.close_doc_menu(cx); w.ask_refs(!refs_shown, cx); })).into_any_element(),
        ]);
        let delete = vec![row("ds-delete", "bin", t("删除").into(), true)
            .on_click(cx.listener(move |w, _, _, cx| { w.close_doc_menu(cx); w.ask_delete(&del_id, cx); })).into_any_element()];
        let body = div().id("doc-sheet-body").min_h_0().overflow_y_scroll().px(px(16.)).pb(px(16.)).flex().flex_col().gap(px(16.))
            .child(div().w_full().flex_none().flex().gap(px(8.)).children(tiles))
            .child(card(make))
            .child(card(about))
            .children(switches.map(card))
            .child(card(delete))
            .into_any_element();
        let title: SharedString = self.entries.iter().find(|e| e.id == id).map(|e| display_title(&e.title).to_string()).unwrap_or_default().into();
        crate::settings::phone_sheet("doc-sheet", title, false, body, |w, _, cx| w.close_doc_menu(cx), window, cx)
    }

    /// 为当前窗口选择合适页宽: 标准 / 较宽 / 全宽 cards (标准, not 默认: 设置 › 默认页宽 may be another). The panel takes its width from its
    /// contents (the caption, or three equal cards each as wide as the longest label) so no
    /// language wraps or runs into a card's edge; the cards share it equally.
    /// `indent`: 全文首行缩进's row, under the cards, page setup's other half.
    fn width_panel(&self, current: PageWidth, indent: Option<AnyElement>, cx: &Context<Self>) -> Popover {
        use crate::design::{color, geo};
        // A choice card: the focus ring round the picked one, `accent` under the pointer.
        let card = |id: &'static str, label: &'static str, w: PageWidth, line: f32| {
            let on = w == current;
            let line_color = if on { color::foreground() } else { color::muted_foreground() };
            div()
                .id(id)
                .min_w(px(64.))
                .h(px(66.))
                .px(px(8.))
                .pt(px(4.))
                .flex()
                .flex_col()
                .items_center()
                .rounded(px(geo().button_r))
                .border_1()
                // the picked card wears the focus ring (shadcn: a `ring` edge and a 3pt `ring/50`
                // halo), as a field with the keyboard in it does; not a thin near-black line
                .border_color(if on { color::ring() } else { color::border() })
                .when(on, |d| d.shadow(vec![crate::design::shadow::ring(color::focus_ring(), 3.)]))
                .bg(color::popover())
                .cursor_control()
                .when(!on, |d| d.hover(|s| s.bg(color::accent())))
                .child(
                    div()
                        .w(px(46.))
                        .h(px(28.))
                        .pt(px(7.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(2.))
                        .rounded(px(2.))
                        .bg(color::muted())
                        .children((0..4).map(move |_| div().w(px(line)).h(px(2.)).flex_none().bg(line_color))),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .whitespace_nowrap()
                        .text_size(px(geo().text_xs))
                        .line_height(px(18.))
                        .text_color(if on { color::foreground() } else { color::muted_foreground() })
                        .child(crate::settings::label(label)),
                )
                .on_click(cx.listener(move |ws, _, _, cx| ws.set_page_width(w, cx)))
        };
        // ← → pick the width before or after (a radio group's arrows: the pick follows the keys)
        let order = [PageWidth::Standard, PageWidth::Wide, PageWidth::Full];
        let at = order.iter().position(|w| *w == current).unwrap_or(0);
        Popover::new("dm-width-panel")
            .on_key_down(cx.listener(move |ws, ev: &KeyDownEvent, _, cx| {
                let to = match ev.keystroke.key.as_str() { "left" | "up" => at.checked_sub(1), "right" | "down" => (at + 1 < order.len()).then_some(at + 1), _ => return };
                if let Some(i) = to { ws.set_page_width(order[i], cx); }
                cx.stop_propagation();
            }))
            .relative()
            .min_w(px(238.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(geo().text_xs))
                    .line_height(px(18.))
                    .text_color(color::muted_foreground())
                    .child(crate::settings::text("为当前窗口选择合适页宽")),
            )
            .child(
                // three equal columns, each at least as wide as the longest label (CSS: an `fr`
                // track sized without room to fill takes its widest item's max-content)
                div()
                    .w_full()
                    .grid()
                    .grid_cols_min_content(3)
                    .gap(px(12.))
                    .child(card("pw-standard", crate::settings::text("标准"), PageWidth::Standard, 20.))
                    .child(card("pw-wide", crate::settings::text("较宽"), PageWidth::Wide, 28.))
                    .child(card("pw-full", crate::settings::text("全宽"), PageWidth::Full, 38.)),
            )
            // a menu's rows, out to the menu's own inset: the panel's padding is a card's
            .when_some(indent, |d, row| d.child(div().mx(px(PAD - 16.)).mb(px(PAD - 16.)).flex().flex_col().child(divider()).child(row)))
    }
}

/// What 转换为 Markdown would drop, as the confirmation lists it.
pub(crate) fn loss_label(l: crate::markdown::Loss) -> &'static str {
    use crate::markdown::Loss::*;
    use crate::settings::tr;
    match l {
        IconCover => tr("文档图标和封面", "document icon and cover"),
        Colors => tr("文字颜色和背景色", "text and background colors"),
        LineBreaks => tr("段内换行", "line breaks within a paragraph"),
        Align => tr("对齐方式", "alignment"),
        Indent => tr("缩进", "indentation"),
        HeadingNumbers => tr("标题自动编号", "heading numbering"),
        DeepHeadings => tr("七到九级标题", "headings below level 6"),
        CodeOptions => tr("代码块名称和自动换行", "code block names and wrapping"),
        Callout => tr("高亮块", "callouts"),
        Grid => tr("分栏", "columns"),
        Table => tr("表格的合并单元格、单元格背景和格内排版", "merged cells, cell colors and layout inside table cells"),
        ImageSize => tr("图片尺寸和裁剪", "image sizes and cropping"),
        Files => tr("文件和视频卡片", "file and video cards"),
        Objects => tr("提及、日期提醒和按钮", "mentions, date reminders and buttons"),
        Board => tr("画板", "whiteboards"),
        DataTable => tr("数据表", "data tables"),
        Countdown => tr("倒计时", "countdowns"),
        SubPages => tr("子页面列表", "subpage lists"),
        Unknown => tr("无法识别的内容（如书签、电子表格）", "content Quiet doesn't recognize (bookmarks, sheets …)"),
        FrontMatter => tr("文件开头的 YAML 信息（front matter）", "the YAML front matter at the top of the file"),
    }
}
