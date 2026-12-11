//! The local library (素材库), after Excalidraw `components/LibraryMenu.tsx`,
//! `LibraryMenuItems.tsx`, `LibraryMenuSection.tsx`, `LibraryUnit.tsx`,
//! `LibraryMenuHeaderContent.tsx`, `DefaultSidebar.tsx`,
//! `actions/actionAddToLibrary.ts` and `hooks/useLibraryItemSvg.ts`
//! @ 3a317b5; the data (merging, `.excalidrawlib`, the insert layout) is
//! core's `board::library`.
//!
//! - Where it lives: one library for the app (upstream keeps one per
//!   browser), `board-library.excalidrawlib` (v2) in the app's settings
//!   folder (`Store::settings_dir`, which a scripted run's `QUIET_MD_HOME`
//!   moves into its own library), shared by every board and window, not in
//!   any library's folder (board-parity.md §六 4).
//! - The panel: upstream's default sidebar on its library tab; ours the
//!   right panel find on canvas uses (`find::panel`'s place and face), the
//!   two the tabs of one sidebar (`tabs`): one open at a time, ⌘F goes to
//!   find, the top-right trigger (`trigger`) opens the library or shuts
//!   whichever is open. Its field searches the items' names; the items show
//!   in a grid of four, 个人库 then Excalidraw 库 (published items, from an
//!   imported file: we have no publishing), the selection on the canvas
//!   first with a + to add it (`pendingElements`). A click inserts the item
//!   (all the selected ones when it is selected) at the view's center, a
//!   drag drops them where they fall; ⇧-click or the corner's check box
//!   selects (⇧ for a range). The … menu: 加载 (merged in, newest first),
//!   导出 (the selected, else all), 移除 / 重置库 (asking first).
//! - 添加到库 (the right-click menu, the palette): the selection with its
//!   labels and frames' children, refused for images and embeds
//!   (`LIBRARY_DISABLED_TYPES`), toast 已添加到库.
//! - A `.excalidrawlib` dropped on the canvas is merged in and the panel opens.
//! - Esc: clears the item selection, else the search, else closes.
//! - Thumbnails: each item drawn once as upstream's `exportToSvg` (core's
//!   `export_to_svg`, no background), rasterized off the main thread and
//!   kept per item and appearance (dark: `applyDarkModeFilter` per pixel,
//!   upstream's `--theme-filter`).
//!
//! Not done: 浏览库 (libraries.excalidraw.com) and 发布 (network); docking.

use super::BoardView;
use super::history::CaptureUpdateAction;
use fdl_core::board::library::*;
use super::types::Element;
use crate::design::{self, Button, ButtonSize, Checkbox, MenuItem, Toggle};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use gpui::prelude::FluentBuilder;
use gpui::*;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

pub use fdl_core::board::library::{LibraryItem, LibraryStatus};

/// The library file's name in the settings folder.
pub const FILE_NAME: &str = "board-library.excalidrawlib";

/// The items (newest first), loaded on first use (`libraryItemsAtom`).
#[derive(Default)]
pub struct Library { pub items: Vec<LibraryItem> }
impl Global for Library {}

pub fn path() -> PathBuf { crate::store::Store::settings_dir().join(FILE_NAME) }

/// Reads the library file; one that can't be read is put aside (not lost
/// to the next write) and the library starts empty.
fn load() -> Vec<LibraryItem> {
    let p = path();
    let Ok(bytes) = fdl_core::vfs::read(&p) else { return vec![] };
    match parse_library_json(&String::from_utf8_lossy(&bytes), LibraryStatus::Unpublished) {
        Ok(items) => items,
        Err(_) => { let _ = fdl_core::vfs::rename(&p, p.with_extension("broken.excalidrawlib")); vec![] }
    }
}

/// The library, loaded if it isn't yet.
pub fn ensure(cx: &mut App) {
    if !cx.has_global::<Library>() { let items = load(); cx.set_global(Library { items }); }
}

/// The items as last loaded or set (none before `ensure`).
pub fn items(cx: &App) -> &[LibraryItem] { cx.try_global::<Library>().map_or(&[], |l| &l.items) }

/// `setLibrary`: the items saved (atomically) and shown everywhere.
pub fn set(items: Vec<LibraryItem>, cx: &mut App) -> Result<(), String> {
    use std::io::Write;
    let dir = crate::store::Store::settings_dir();
    let write = || -> std::io::Result<()> {
        fdl_core::vfs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("{FILE_NAME}.tmp"));
        let mut f = fdl_core::vfs::File::create(&tmp)?;
        f.write_all(super::json::serialize_library_as_json(&items, crate::whiteboard::FILE_SOURCE).as_bytes())?;
        f.sync_all()?;
        fdl_core::vfs::rename(tmp, path())
    };
    write().map_err(|e| e.to_string())?;
    cx.set_global(Library { items });
    Ok(())
}

// ---------------------------------------------------------------------------
// the panel's state and the actions
// ---------------------------------------------------------------------------

/// The open library tab (`LibraryMenu`'s state).
pub struct LibraryPanel {
    pub(crate) field: Entity<TextField>,
    _sub: Subscription,
    /// `selectedItems` and the last one picked (for ⇧ ranges).
    pub(crate) selected: Vec<String>,
    last: Option<String>,
    /// The field takes the keys at the next render (it is focused on open).
    grab: bool,
    scroll: ScrollHandle,
    /// Where the panel was last painted (a drag dropped on it inserts nothing).
    pub(crate) bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
}

impl LibraryPanel {
    fn query(&self, cx: &App) -> String { self.field.read(cx).text.clone() }
}

/// Which tab of the sidebar (`CANVAS_SEARCH_TAB`, `LIBRARY_SIDEBAR_TAB`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab { Search, Library }

/// The sidebar trigger (top right): shuts the open tab, else opens the library.
pub fn toggle(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.library.is_some() || me.search.is_some() {
        super::find::close(me, cx);
        close(me, cx);
    } else { open(me, cx); }
}

/// The library tab (the search tab shuts).
pub fn open(me: &mut BoardView, cx: &mut Context<BoardView>) {
    ensure(cx);
    if me.library.is_some() { return; }
    me.menu = None;
    if super::chrome::pop(cx).is_some() { super::chrome::set_pop(None, cx); }
    if me.search.take().is_some() { me.refocus = false; }
    let field = cx.new(|cx| {
        let mut t = TextField::new(tr("搜索素材库", "Search library"), cx);
        t.size = 14.;
        t.line_height = 16.;
        t.placeholder_color = design::color::placeholder();
        t
    });
    let sub = cx.subscribe(&field, |me: &mut BoardView, _, ev: &TextFieldEvent, cx| match ev {
        TextFieldEvent::Changed => cx.notify(),
        TextFieldEvent::Cancel => escape(me, cx),
        _ => {}
    });
    me.library = Some(LibraryPanel { field, _sub: sub, selected: vec![], last: None, grab: true, scroll: ScrollHandle::new(), bounds: Default::default() });
    cx.notify();
}

pub fn close(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.library.take().is_none() { return; }
    if matches!(super::chrome::pop(cx), Some(super::chrome::Pop::LibraryMenu | super::chrome::Pop::LibraryRemove)) { super::chrome::set_pop(None, cx); }
    me.refocus = true;
    cx.notify();
}

/// Esc (in the panel or on the canvas): the item selection goes, else the
/// search, else the panel (`LibraryMenu`'s capture listener, the field's own).
pub fn escape(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some(p) = &mut me.library else { return };
    if !p.selected.is_empty() { p.selected.clear(); p.last = None; cx.notify(); return; }
    if !p.query(cx).is_empty() { p.field.update(cx, |f, cx| f.set_text("", cx)); cx.notify(); return; }
    close(me, cx);
}

/// Esc on the canvas with the panel open: the item selection goes when the
/// pointer is over the panel, else the panel closes (`LibraryMenu`'s
/// listener, the undocked `Sidebar`'s).
pub fn escape_canvas(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some(p) = &mut me.library else { return };
    if !p.selected.is_empty() && p.bounds.get().is_some_and(|b| b.contains(&me.pointer)) { p.selected.clear(); p.last = None; cx.notify(); return; }
    close(me, cx);
}

/// At each render: the field takes the keys when asked.
pub(crate) fn grab(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(p) = &mut me.library else { return };
    if !std::mem::take(&mut p.grab) { return; }
    let fh = p.field.read(cx).focus_handle(cx);
    window.focus(&fh, cx);
}

fn error(msg: &str, cx: &mut Context<BoardView>) { cx.emit(super::BoardEvent::Toast(crate::design::ToastTone::Error, msg.to_string())); }

/// What 添加到库 takes: the selection with its labels and frames' children.
pub(crate) fn pending(me: &BoardView) -> Vec<Element> {
    use super::selection::{SelectedOpts, get_selected_elements};
    get_selected_elements(me.elements(), &me.app.selected_element_ids, SelectedOpts { include_bound_text_element: true, include_elements_in_frames: true }).into_iter().cloned().collect()
}

/// `errors.libraryElementTypeError.*`.
fn refused(t: super::types::ElementType) -> &'static str {
    use super::types::ElementType as T;
    match t {
        T::Image => tr("即将支持添加图片到素材库！", "Support for adding images to the library coming soon!"),
        T::Iframe => tr("不能将 IFrame 元素添加到素材库中。", "IFrame elements cannot be added to the library."),
        _ => tr("不能将可嵌入元素添加到素材库中。", "Embeddable elements cannot be added to the library."),
    }
}

/// `actionAddToLibrary` (`deselect`: the panel's + also clears the canvas's
/// selection, `onAddToLibrary`); the new item first.
pub fn add_selection(me: &mut BoardView, deselect: bool, cx: &mut Context<BoardView>) {
    let els = pending(me);
    if els.is_empty() { return; }
    if let Some(t) = library_disabled_type(&els) { return error(refused(t), cx); }
    ensure(cx);
    let mut next = vec![LibraryItem::new(els)];
    next.extend(items(cx).iter().cloned());
    if set(next, cx).is_err() { return error(tr("无法将项目添加到素材库中", "Couldn't add item to the library"), cx); }
    if deselect {
        me.clear_selection();
        me.set_linear(None);
        me.commit(Some(CaptureUpdateAction::Immediately), cx);
    } else {
        cx.emit(super::BoardEvent::Toast(crate::design::ToastTone::Info, tr("已添加到素材库", "Added to library").into()));
    }
    cx.notify();
}

/// `getInsertedElements` + `onInsertLibraryItems` / the drop: the items with
/// these ids, each duplicated on its own, laid out on a square grid and put
/// in centered on `at` (None: the view's center); the keys go to the board.
pub fn insert(me: &mut BoardView, ids: &[String], at: Option<[f64; 2]>, window: &mut Window, cx: &mut Context<BoardView>) {
    if me.app.view_mode_enabled { return; }
    let chosen: Vec<LibraryItem> = items(cx).iter().filter(|i| ids.contains(&i.id)).cloned().collect();
    if chosen.is_empty() { return; }
    me.finish_pending(window, cx);
    let m = me.m.clone();
    let els = distribute_library_items_on_square_grid(&duplicate_for_insert(&chosen, &super::Hooks(&*m)));
    let at = at.unwrap_or_else(|| {
        let c = me.canvas();
        me.scene_point(point(px((c.offset_left + c.width / 2.) as f32), px((c.offset_top + c.height / 2.) as f32)))
    });
    super::run::insert_scene(me, &els, None, at, false, cx);
    me.focus(window, cx);
}

/// What a click on item `id` inserts: the selected items when it is one of them.
fn targets(p: &LibraryPanel, id: &str) -> Vec<String> {
    if p.selected.iter().any(|s| s == id) { p.selected.clone() } else { vec![id.to_string()] }
}

/// `removeFromLibrary` / `resetLibrary` (after the confirmation).
pub(crate) fn remove(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let sel = me.library.as_ref().map(|p| p.selected.clone()).unwrap_or_default();
    let next: Vec<LibraryItem> = if sel.is_empty() { vec![] } else { items(cx).iter().filter(|i| !sel.contains(&i.id)).cloned().collect() };
    if set(next, cx).is_err() { error(tr("无法从素材库中移除项目", "Couldn't remove item from the library"), cx); }
    if let Some(p) = &mut me.library { p.selected.clear(); p.last = None; }
    cx.notify();
}

/// `.excalidrawlib` contents merged in (`updateLibrary({ merge: true,
/// openLibraryMenu: true })`), the panel opened; false if it isn't one.
pub fn import_json(me: &mut BoardView, s: &str, cx: &mut Context<BoardView>) -> bool {
    ensure(cx);
    let Ok(got) = parse_library_json(s, LibraryStatus::Unpublished) else {
        error(tr("无法加载素材库", "Couldn't load library"), cx);
        return false;
    };
    open(me, cx);
    let next = merge_library_items(items(cx), &got);
    if set(next, cx).is_err() { error(tr("无法将素材库保存到存储中。请将素材库保存到本地文件，以确保您不会丢失更改。", "Couldn't save library to storage. Please save your library to a file locally to make sure you don't lose changes."), cx); }
    cx.notify();
    true
}

/// 加载 (`onLibraryImport`): a file picked (any kind, as upstream's), merged in.
fn pick_import(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let picked = crate::devtools::take_pick();
    let rx = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(tr("加载", "Load").into()), extensions: None }));
    let _ = me;
    cx.spawn_in(window, async move |this, cx| {
        let paths = match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked };
        let Some(p) = paths.and_then(|p| p.into_iter().next()) else { return };
        let bytes = fdl_core::vfs::read(&p);
        let _ = this.update(cx, |me, cx| match bytes {
            Ok(b) => { import_json(me, &String::from_utf8_lossy(&b), cx); }
            Err(_) => error(tr("无法加载素材库", "Couldn't load library"), cx),
        });
    }).detach();
}

/// 导出 (`onLibraryExport`): the selected items, else all, saved where the user says.
fn export(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let sel = me.library.as_ref().map(|p| p.selected.clone()).unwrap_or_default();
    let out: Vec<LibraryItem> = items(cx).iter().filter(|i| sel.is_empty() || sel.contains(&i.id)).cloned().collect();
    if out.is_empty() { return; }
    let json = super::json::serialize_library_as_json(&out, crate::whiteboard::FILE_SOURCE);
    let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
    let downloads = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
    let rx = picked.is_none().then(|| cx.prompt_for_new_path(&downloads, Some("library.excalidrawlib")));
    cx.spawn_in(window, async move |this, cx| {
        let p = match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked };
        let Some(p) = p else { return };
        if let Err(e) = fdl_core::vfs::write(&p, json) { let _ = this.update(cx, |_, cx| error(&e.to_string(), cx)); }
    }).detach();
}

/// The menu's rows run.
pub(crate) fn menu_import(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) { super::chrome::set_pop(None, cx); pick_import(me, window, cx) }
pub(crate) fn menu_export(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) { super::chrome::set_pop(None, cx); export(me, window, cx) }

// ---------------------------------------------------------------------------
// thumbnails
// ---------------------------------------------------------------------------

/// The longer side of a thumbnail's bitmap (px; the cells are ~62pt, drawn at 2×).
const THUMB_PX: f32 = 128.;

enum Thumb { Pending, Ready(Arc<Image>), Failed }

thread_local! {
    /// Each picture by its elements' state and the appearance (`libraryItemSvgsCache`).
    static THUMBS: RefCell<FxHashMap<u64, Thumb>> = RefCell::default();
}

fn thumb_key(els: &[Element], dark: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    dark.hash(&mut h);
    for e in els { e.id.hash(&mut h); e.version.hash(&mut h); e.version_nonce.hash(&mut h); }
    h.finish()
}

/// The fonts thumbnails draw with: the system's and the bundled (made once).
fn fontdb() -> Arc<resvg::usvg::fontdb::Database> {
    static DB: std::sync::OnceLock<Arc<resvg::usvg::fontdb::Database>> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        super::fonts::load_into(&mut db, false);
        Arc::new(db)
    }).clone()
}

/// The elements as a PNG `THUMB_PX` on its longer side (`exportToSvg`
/// without the background or fonts inlined, as `useLibraryItemSvg`), the
/// dark look's filter applied per pixel.
fn render_thumb(els: &[Element], dark: bool, xiaolai: Option<&'static [u8]>) -> Option<Vec<u8>> {
    use super::export_svg::{SvgExportOpts, export_to_svg};
    let svg = export_to_svg(els, &Default::default(), &fdl_core::whiteboard::ApproxMeasure, &SvgExportOpts { paint_background: false, ..Default::default() });
    let mut o = resvg::usvg::Options { fontdb: fontdb(), ..Default::default() };
    o.font_resolver.select_fallback = super::run::emoji_first();
    if let Some(x) = xiaolai.filter(|_| super::text_wrapping::contains_cjk(&svg)) { o.fontdb_mut().load_font_source(resvg::usvg::fontdb::Source::Binary(Arc::new(x))); }
    let tree = resvg::usvg::Tree::from_str(&svg, &o).ok()?;
    let size = tree.size();
    let scale = THUMB_PX / size.width().max(size.height()).max(1.);
    let mut pm = resvg::tiny_skia::Pixmap::new((size.width() * scale).ceil().max(1.) as u32, (size.height() * scale).ceil().max(1.) as u32)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
    let px: Vec<u8> = pm.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        let c = super::color::Rgba { r: c.red(), g: c.green(), b: c.blue(), a: c.alpha() };
        let c = if dark { super::color::apply_dark_mode_filter(c) } else { c };
        [c.r, c.g, c.b, c.a]
    }).collect();
    let img = image::RgbaImage::from_raw(pm.width(), pm.height(), px)?;
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The picture of `els`, or None while it is being drawn (the cell shows its skeleton).
fn thumb(els: &[Element], cx: &mut Context<BoardView>) -> Option<Arc<Image>> {
    let dark = crate::theme::dark();
    let key = thumb_key(els, dark);
    let known = THUMBS.with(|t| match t.borrow().get(&key) { Some(Thumb::Ready(i)) => Some(Some(i.clone())), Some(_) => Some(None), None => None });
    if let Some(k) = known { return k; }
    THUMBS.with(|t| t.borrow_mut().insert(key, Thumb::Pending));
    let els = els.to_vec();
    let xiaolai = crate::font_downloads::font(crate::font_downloads::XIAOLAI);
    let task = cx.background_spawn(async move { render_thumb(&els, dark, xiaolai) });
    cx.spawn(async move |this, cx| {
        let png = task.await;
        THUMBS.with(|t| t.borrow_mut().insert(key, match png { Some(b) => Thumb::Ready(Arc::new(Image::from_bytes(ImageFormat::Png, b))), None => Thumb::Failed }));
        let _ = this.update(cx, |_, cx| cx.notify());
    }).detach();
    None
}

// ---------------------------------------------------------------------------
// drawing
// ---------------------------------------------------------------------------

/// Library items dragged out of the panel (`MIME_TYPES.excalidrawlibIds`): their ids, and the picture to show.
#[derive(Clone)]
pub struct LibraryDrag { pub ids: Vec<String>, thumb: Option<Arc<Image>> }

impl Render for LibraryDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(56.)).opacity(0.8).children(self.thumb.clone().map(|t| img(t).size_full().object_fit(ObjectFit::Contain)))
    }
}

/// Library items dropped on the canvas (`onDrop` with `excalidrawlibIds`): inserted where they fell.
pub(crate) fn dropped(me: &mut BoardView, d: &LibraryDrag, window: &mut Window, cx: &mut Context<BoardView>) {
    let pos = window.mouse_position();
    if me.library.as_ref().and_then(|p| p.bounds.get()).is_some_and(|b| b.contains(&pos)) { return; }
    let at = me.scene_point(pos);
    insert(me, &d.ids, Some(at), window, cx);
}

/// The tab triggers and the close button heading both tabs (`Sidebar.Header`
/// with `Sidebar.TabTriggers`).
pub(crate) fn tabs(active: Tab, cx: &mut Context<BoardView>) -> Div {
    let tab = |id: &'static str, icon: &'static str, label: &'static str, t: Tab, cx: &mut Context<BoardView>| {
        use super::chrome::tip::ExTip;
        Toggle::new(id).icon(icon).pressed(active == t).ex_tip(label, None).on_click(cx.listener(move |me, _, _, cx| {
            if t == Tab::Search && me.search.is_none() { close(me, cx); super::find::toggle(me, cx); }
            if t == Tab::Library && me.library.is_none() { open(me, cx); }
        }))
    };
    div().flex().items_center().justify_between()
        .child(div().flex().gap(px(2.)).child(tab("board-sidebar-search", "search", tr("在画布上查找", "Find on canvas"), Tab::Search, cx))
            .child(tab("board-sidebar-library", "excalidraw/library", tr("素材库", "Library"), Tab::Library, cx)))
        .child(Button::ghost("board-sidebar-close").sized(ButtonSize::Sm).icon("x").on_click(cx.listener(|me, _, _, cx| { super::find::close(me, cx); close(me, cx); })))
}

/// One cell (`LibraryUnit`): the picture (a skeleton while it is drawn), the
/// check box while hovered or selected, the + on the selection's cell;
/// `name` under it while searching.
fn unit(me: &BoardView, n: usize, id: Option<&str>, name: Option<&str>, els: &[Element], selected: bool, cx: &mut Context<BoardView>) -> AnyElement {
    let pic = thumb(els, cx);
    let key: SharedString = id.map_or("board-lib-pending".into(), |i| format!("board-lib-{i}").into());
    // scripts find the cells by their place (`board-lib-item-0` …)
    let probe: SharedString = if id.is_some() { format!("board-lib-item-{n}").into() } else { key.clone() };
    let hover = design::color::accent();
    let picture = match pic.clone() {
        Some(t) => img(t).w_full().flex_1().min_h_0().object_fit(ObjectFit::Contain).into_any_element(),
        None => div().w_full().flex_1().min_h_0().rounded(px(design::geo().button_r)).bg(design::color::muted()).opacity(0.5).into_any_element(),
    };
    let side = cell_side(name.is_some());
    let mut cell = div().id(key.clone()).relative().w(px(side)).h(px(side + if name.is_some() { 20. } else { 0. })).rounded(px(design::geo().button_r)).p(px(6.)).flex().flex_col().gap(px(4.)).cursor_pointer()
        .children(crate::devtools::anchor_probe(probe))
        .when(selected, |d| d.bg(design::color::secondary())).hover(move |s| s.bg(hover))
        .child(picture);
    if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
        cell = cell.child(div().flex_none().w_full().text_size(px(design::geo().text_xs)).text_center().overflow_hidden().whitespace_nowrap().text_ellipsis().child(n.to_string()));
    }
    let Some(id) = id.map(str::to_owned) else {
        // the selection on the canvas: + adds it (`library-unit__adder`)
        return cell.child(div().absolute().top(px(2.)).right(px(2.)).child(design::icon("plus", 14., design::color::foreground())))
            .on_click(cx.listener(|me, _, _, cx| add_selection(me, true, cx))).into_any_element();
    };
    let group = SharedString::from(format!("{key}-g"));
    let (toggle_id, click_id, drag_id) = (id.clone(), id.clone(), id.clone());
    let drag = LibraryDrag { ids: me.library.as_ref().map(|p| targets(p, &drag_id)).unwrap_or_default(), thumb: pic };
    let check = div().absolute().top(px(2.)).right(px(2.)).cursor_pointer().when(!selected, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
        .child(Checkbox::new(selected).size(px(16.)))
        .on_mouse_down(MouseButton::Left, cx.listener(move |me, ev: &MouseDownEvent, _, cx| { cx.stop_propagation(); toggle_item(me, &toggle_id, ev.modifiers.shift, cx) }));
    cell.group(group)
        .on_click(cx.listener(move |me, ev: &ClickEvent, window, cx| {
            if ev.modifiers().shift { return toggle_item(me, &click_id, true, cx); }
            let ids = me.library.as_ref().map(|p| targets(p, &click_id)).unwrap_or_default();
            insert(me, &ids, None, window, cx);
        }))
        .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
        .child(check).into_any_element()
}

/// `onItemSelectToggle`, in the order shown (personal, then published).
fn toggle_item(me: &mut BoardView, id: &str, shift: bool, cx: &mut Context<BoardView>) {
    let all = items(cx);
    let ordered: Vec<&str> = all.iter().filter(|i| i.status != LibraryStatus::Published).chain(all.iter().filter(|i| i.status == LibraryStatus::Published)).map(|i| i.id.as_str()).collect();
    let Some(p) = &me.library else { return };
    let (sel, last) = toggle_item_selection(&ordered, &p.selected, p.last.as_deref(), id, shift);
    let p = me.library.as_mut().unwrap();
    (p.selected, p.last) = (sel, last);
    cx.notify();
}

/// The grid's columns and gap: 4 apart 12, or 2 apart 8 with the names
/// (`.library-menu-items-container__grid`, `--named`).
fn columns(named: bool) -> (usize, f32) { if named { (2, 8.) } else { (4, 12.) } }

/// A cell's side: the panel's inner width shared out.
fn cell_side(named: bool) -> f32 {
    let (n, gap) = columns(named);
    (super::find::PANEL_W - 2. * design::geo().popover_pad - gap * (n - 1) as f32) / n as f32
}

fn grid(cells: Vec<AnyElement>, named: bool) -> Div {
    let (_, gap) = columns(named);
    div().flex().flex_wrap().gap(px(gap)).children(cells)
}

fn heading(t: &'static str) -> Div {
    div().text_size(px(design::geo().text_xs)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::muted_foreground()).child(t)
}

fn hint(t: &'static str) -> Div {
    div().py(px(16.)).px(px(8.)).flex().flex_col().items_center().text_center().text_size(px(design::geo().text_xs)).text_color(design::color::muted_foreground()).child(t)
}

/// The … menu (`LibraryDropdownMenu`) and the selected count beside it.
fn dropdown(me: &BoardView, cx: &mut Context<BoardView>) -> Div {
    use super::chrome::{Pop, pop, set_pop};
    let sel = me.library.as_ref().map_or(0, |p| p.selected.len());
    let open = pop(cx) == Some(Pop::LibraryMenu);
    let any = !items(cx).is_empty();
    let trigger = Button::ghost("board-library-menu").sized(ButtonSize::Sm).icon("ellipsis").has_popup().selected(open).relative().children(crate::devtools::anchor_probe("board-library-menu"))
        .on_click(cx.listener(move |_, _, _, cx| set_pop(if open { None } else { Some(Pop::LibraryMenu) }, cx)));
    let mut d = div().relative().flex().items_center().gap(px(4.))
        .when(sel > 0, |d| d.child(div().px(px(6.)).h(px(18.)).rounded_full().flex().items_center().bg(design::color::primary()).text_color(design::color::primary_foreground()).text_size(px(design::geo().text_xs)).child(sel.to_string())))
        .child(trigger);
    if open {
        let mut menu = super::chrome::eat(design::Popover::new("board-library-menu-list").menu().w(px(design::menu_w::SM))).keyboard(super::chrome::close_pop(cx))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| if pop(cx) == Some(Pop::LibraryMenu) { set_pop(None, cx) }));
        if sel == 0 { menu = menu.child(MenuItem::new("board-lib-load").icon("import").label(tr("加载", "Load")).on_click(cx.listener(|me, _, window, cx| menu_import(me, window, cx)))); }
        if any { menu = menu.child(MenuItem::new("board-lib-export").icon("export").label(tr("导出", "Export")).on_click(cx.listener(|me, _, window, cx| menu_export(me, window, cx)))); }
        if any {
            menu = menu.child(MenuItem::new("board-lib-remove").icon("bin").label(if sel > 0 { tr("移除", "Remove") } else { tr("重置库", "Reset library") })
                .on_click(cx.listener(|_, _, _, cx| set_pop(Some(Pop::LibraryRemove), cx))));
        }
        d = d.child(div().absolute().top(px(32. + design::menu::SIDE_OFFSET)).right_0()
            .child(deferred(anchored().anchor(Anchor::TopRight).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(3)));
    }
    d
}

/// The panel on the right (`DefaultSidebar` on its library tab, `LibraryMenuItems`).
pub(crate) fn panel(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let p = me.library.as_ref()?;
    let all = items(cx).to_vec();
    let pending = if me.app.view_mode_enabled { vec![] } else { pending(me) };
    let q = p.query(cx);
    let empty = all.is_empty() && pending.is_empty();
    let searching = !empty && !q.trim().is_empty();
    let selected = p.selected.clone();
    let is_sel = |id: &str| selected.iter().any(|s| s == id);
    let mut body = div().id("board-library-items").flex_1().min_h_0().overflow_y_scroll().track_scroll(&p.scroll).flex().flex_col().gap(px(12.));
    if searching {
        let found = filter_library_items(&all, &q);
        body = body.child(div().flex().items_center().justify_between().child(heading(tr("素材库中的匹配项", "Library matches")))
            .child(div().text_size(px(design::geo().text_xs)).text_color(design::color::muted_foreground()).child(tr("按 Esc 清除", "esc to clear"))));
        if found.is_empty() {
            body = body.child(hint(tr("未找到匹配的项目……", "No matching items found...")))
                .child(div().flex().justify_center().child(Button::outline("board-lib-clear-search").label(tr("清除搜索", "Clear search"))
                    .on_click(cx.listener(|me, _, _, cx| if let Some(p) = &me.library { p.field.update(cx, |f, cx| f.set_text("", cx)); cx.notify(); }))));
        } else {
            let cells = found.iter().enumerate().map(|(n, i)| unit(me, n, Some(&i.id), Some(i.name.as_deref().unwrap_or("")), &i.elements, is_sel(&i.id), cx)).collect();
            body = body.child(grid(cells, true));
        }
    } else {
        let personal: Vec<&LibraryItem> = all.iter().filter(|i| i.status != LibraryStatus::Published).collect();
        let published: Vec<&LibraryItem> = all.iter().filter(|i| i.status == LibraryStatus::Published).collect();
        if !empty { body = body.child(heading(tr("个人素材库", "Personal Library"))); }
        if pending.is_empty() && personal.is_empty() {
            body = body.child(div().flex().flex_col().items_center().when(published.is_empty(), |d| d.child(div().pt(px(16.)).text_color(design::color::muted_foreground()).child(tr("尚未添加任何项目……", "No items added yet..."))))
                .child(hint(tr("在画布上选中一项，将其添加到此处。", "Select an item on canvas to add it here."))));
        } else {
            let mut cells = vec![];
            if !pending.is_empty() { cells.push(unit(me, 0, None, None, &pending, false, cx)); }
            cells.extend(personal.iter().enumerate().map(|(n, i)| unit(me, n, Some(&i.id), None, &i.elements, is_sel(&i.id), cx)));
            body = body.child(grid(cells, false));
        }
        if !published.is_empty() {
            body = body.child(heading(tr("Excalidraw 素材库", "Excalidraw Library")));
            let k = personal.len();
            let cells = published.iter().enumerate().map(|(n, i)| unit(me, k + n, Some(&i.id), None, &i.elements, is_sel(&i.id), cx)).collect();
            body = body.child(grid(cells, false));
        }
    }
    // the field (when there is something to search) and the … menu
    let fh = p.field.read(cx).focus_handle(cx);
    let field = (!empty).then(|| design::Field::new("board-library-field").focused(fh.is_focused(window)).flex_1().relative().children(crate::devtools::anchor_probe("board-library-field"))
        .child(design::icon("search", 16., design::color::muted_foreground())).child(div().flex_1().min_w_0().child(p.field.clone())));
    let tools = div().flex().items_center().gap(px(8.)).children(field).when(empty, |d| d.justify_end()).child(dropdown(me, cx));
    let top = super::chrome::style::TOP_PADDING + design::toolbar::TOOLBAR_H + 12.;
    let bottom = super::chrome::style::PADDING + design::toolbar::TOOLBAR_H + 12.;
    let rec = p.bounds.clone();
    let body = super::chrome::panel("board-library").padded().w(px(super::find::PANEL_W)).h_full().flex().flex_col().gap(px(12.))
        .child(canvas(move |b, _, _| rec.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
        .child(tabs(Tab::Library, cx)).child(tools).child(body);
    Some(div().absolute().top(px(top)).bottom(px(bottom)).right(px(super::chrome::style::PADDING)).child(body).into_any_element())
}

/// The trigger (top right, `DefaultSidebar.Trigger`): none in view and zen mode.
pub(crate) fn trigger(me: &BoardView, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    use super::chrome::tip::ExTip;
    if me.app.view_mode_enabled || me.app.zen_mode_enabled { return None; }
    let open = me.library.is_some() || me.search.is_some();
    let b = super::chrome::bar("board-library-bar").children(crate::devtools::anchor_probe("board-library-trigger"))
        .child(Toggle::new("board-library-trigger").icon("excalidraw/sidebar-right").pressed(open).ex_tip(tr("素材库", "Library"), None)
            .on_click(cx.listener(|me, _, _, cx| toggle(me, cx))));
    Some(div().absolute().top(px(super::chrome::style::TOP_PADDING)).right(px(super::chrome::style::PADDING)).child(b).into_any_element())
}

/// The confirmation before 移除 / 重置库 (`ConfirmDialog`; the chrome puts it over the board).
pub(crate) fn confirm_remove(me: &BoardView, focus: &design::DialogFocus, cx: &mut Context<BoardView>) -> design::Dialog {
    use super::chrome::{close_pop, set_pop};
    let n = me.library.as_ref().map_or(0, |p| p.selected.len());
    let (title, text) = if n > 0 {
        (tr("从素材库中移除所选的项目", "Remove selected items from library"), crate::localized_format!("从素材库中删除 {n} 个项目？", "Delete {n} item(s) from library?"))
    } else { (tr("重置库", "Reset library"), tr("这将会清除你的素材库。你确定吗？", "This will clear your library. Are you sure?").to_string()) };
    let footer = div().flex().justify_end().gap(px(8.))
        .child(Button::outline("board-lib-remove-cancel").label(tr("取消", "Cancel")).autofocus().on_click(cx.listener(|_, _, _, cx| set_pop(None, cx))))
        .child(Button::destructive("board-lib-remove-confirm").label(tr("确定", "Confirm")).relative().children(crate::devtools::anchor_probe("board-lib-remove-confirm")).on_click(cx.listener(|me, _, _, cx| { set_pop(None, cx); remove(me, cx) })));
    design::Dialog::alert("board-lib-remove-dialog").title(title).description(text).footer(footer).keys(focus, close_pop(cx), None::<fn(&mut Window, &mut App)>)
}

/// For `board-state`: the panel, the items, the selected ones and the query.
#[cfg(feature = "devtools")]
pub(crate) fn state(me: &BoardView, cx: &App) -> String {
    let n = items(cx).len();
    match &me.library {
        None => format!("library=- lib_items={n}"),
        Some(p) => format!("library=[{}] lib_items={n} lib_selected={}", p.query(cx).replace(' ', "_"), p.selected.len()),
    }
}
