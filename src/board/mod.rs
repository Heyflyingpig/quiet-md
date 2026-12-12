//! 画板 view: the full-window board over the document (or a standalone
//! `.excalidraw` file), after Excalidraw's `components/App.tsx`. The model,
//! geometry, editing algorithms and history are `fdl_core::board`
//! (re-exported here, so `crate::board::scene` etc. name the core modules);
//! this module adds the GPUI side: `BoardView` (the live scene, the store and
//! history, the in-gesture state upstream keeps in `appState`), `canvas`
//! (pointer dispatch), `tools/*` (the tool state machines), `keys` (the
//! shortcut map), `run` (actions), `overlay` (selection, handles, snap lines:
//! upstream's interactive canvas), `text_editor` (the wysiwyg editor) and
//! `render` (the display-list backend). The chrome (toolbar, panels, menus)
//! is `chrome` and only uses the public methods below.
//!
//! Every change follows upstream's commit cycle: change the scene / app state,
//! then `commit` with the action's `CaptureUpdateAction` (None: an
//! in-gesture step, `Eventually`), which records undo history and, when the
//! elements changed, emits `BoardEvent::Changed` so the editor saves.

pub mod action;
pub mod canvas;
pub mod chrome;
pub mod eye_dropper;
pub mod find;
pub mod fonts;
pub mod font_hint;
pub mod frame_name;
pub mod keys;
pub mod library;
pub mod links;
pub mod overlay;
pub mod prefs;
pub mod render;
pub mod run;
pub mod text_editor;
pub mod tools;

pub use fdl_core::board::*;

use crate::whiteboard::Board;
use action::{BoardAction, Tool};
use app_state::{AppState, SelectedLinearElement, ToolType};
use flowchart::{FlowChartCreator, FlowChartNavigator};
use gpui::prelude::FluentBuilder;
use gpui::*;
use history::{CaptureUpdateAction, History, Store};
use linear::{LinearElementEditor, SuggestedBinding};
use render::GpuiMeasure;
use rustc_hash::FxHashMap;
use scene::Scene;
use snapping::SnapLine;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use types::{Element, FileData};
use viewport::{Canvas, Viewport};

pub use keys::{bind_keys, bind_late_keys};

pub enum BoardEvent {
    /// 退出 / Esc with nothing left to cancel: back to the document (or out
    /// of the file).
    Close,
    /// The elements or the canvas state a file keeps changed (a committed step): save.
    Changed,
    /// A note for the user (the window's toast; upstream's `appState.toast`, and
    /// `errorMessage` as an error).
    Toast(crate::design::ToastTone, String),
    /// A link of the board that leads out of it (`links::open`): a `quietmd://` link
    /// (another board, document or folder) or a relative one, for the window to follow.
    OpenLink(String),
    /// 问 Codex (an agent's panel): the selected elements, for the page to quote with where they are.
    Ask(Vec<crate::agent_panel::BoardItem>),
}

/// Room the chrome takes from the canvas edges when fitting (screen px):
/// upstream `viewport.getOffsets()` measures the `data-viewport-ui` toolbar
/// (its bottom: ours `TOP_PADDING` + `TOOLBAR_H`, upstream 16 + 44) and adds
/// 24 on every side.
pub(crate) const FIT_OFFSETS: viewport::Offsets = viewport::Offsets { top: (chrome::style::TOP_PADDING + crate::design::toolbar::TOOLBAR_H) as f64 + 24., right: 24., bottom: 24., left: 24. };

/// Elbow routing (core's default) plus arrow labels laid out with our
/// measurer: the hooks every core call that moves arrows gets.
pub struct Hooks<'a>(pub &'a dyn text_measure::Measure);
impl binding::BindingHooks for Hooks<'_> {
    fn handle_bind_text_resize(&self, arrow_id: &str, store: &mut dyn binding::BindingStore) {
        text::handle_bind_text_resize(store, arrow_id, self.0, None, false, false, false)
    }
}

/// What the linear editor reads from the app (with our hooks).
pub(crate) fn lctx<'a>(app: &AppState, hooks: &'a Hooks<'a>, new: bool) -> linear::LinearCtx<'a> {
    linear::LinearCtx { hooks, ..linear::LinearCtx::from_app(app, new) }
}

pub struct BoardView {
    /// The live scene, deleted elements included (history needs them).
    pub scene: Scene,
    pub files: BTreeMap<String, FileData>,
    /// Tool, selection, viewport, defaults for new elements.
    pub app: AppState,
    /// The block's height in the page (kept as it came).
    pub height: f32,
    pub(crate) store: Store,
    pub(crate) history: History,
    pub(crate) m: Rc<GpuiMeasure>,
    pub(crate) painter: Rc<RefCell<render::Painter>>,
    /// The canvas's keys; a tab stop, so Tab goes on from it into the chrome (painted after it).
    pub(crate) focus: FocusHandle,
    /// The canvas in window coordinates, from the last layout.
    pub(crate) bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) gesture: Option<canvas::Gesture>,
    /// Space held: dragging pans.
    pub(crate) space: bool,
    /// Arrow keys moved the selection since they last came up (`keys::key_up`).
    pub(crate) nudged: bool,
    /// Zoomed to fit once the canvas had a size.
    fitted: bool,
    /// The selected line's editor (`appState.selectedLinearElement` in full;
    /// `app.selected_linear_element` is its observed part).
    pub(crate) linear: Option<LinearElementEditor>,
    /// `multiElement`: the line or arrow being drawn click by click.
    pub(crate) multi: Option<String>,
    pub(crate) suggested: Option<SuggestedBinding>,
    pub(crate) snap_lines: Vec<SnapLine>,
    /// `originSnapOffset`: where the hover snapped a new element's start to,
    /// from the pointer (`canvas::origin_snap`).
    pub(crate) origin_snap_offset: Option<[f64; 2]>,
    pub(crate) text: Option<text_editor::TextEditing>,
    /// What a text-tool click would act on (`appState.textToolHover`).
    pub(crate) text_tool_hover: Option<text_tool::TextToolHover>,
    /// The frame whose name is being edited (`editingFrame`).
    pub(crate) frame_name: Option<frame_name::FrameNameEditing>,
    /// The frame name labels' window rects, at the last render.
    pub(crate) frame_labels: Vec<(String, Bounds<Pixels>)>,
    /// The elements as they were when the font list opened (upstream's
    /// `cachedElements`), and whether a hovered font is being previewed.
    pub(crate) font_cache: Option<Vec<types::Element>>,
    pub(crate) font_previewing: bool,
    /// A popup with its own field closed: focus goes back to the board at
    /// the next render (unless a text or frame name is being edited).
    pub(crate) refocus: bool,
    /// The cursor the pointer position asks for (`cursor.ts`).
    pub(crate) hover_cursor: CursorStyle,
    /// The last pointer position (window px).
    pub(crate) pointer: Point<Pixels>,
    pub(crate) menu: Option<(Point<Pixels>, bool)>,
    pub(crate) help: bool,
    /// ⌥⌘C's elements.
    pub(crate) copied_styles: Vec<Element>,
    pub(crate) flowchart: FlowChartCreator,
    pub(crate) navigator: FlowChartNavigator,
    /// Elements drawn faded (about to be erased).
    pub(crate) faded: FxHashMap<String, f32>,
    /// What `Changed` last reported.
    saved: u64,
    /// A panel slider is being dragged: its steps are captured as one.
    slider: bool,
    /// Bounds cache for hit tests: id → (version, nonce, padded AABB).
    pub(crate) aabbs: RefCell<FxHashMap<String, (i64, i64, [f64; 4])>>,
    /// `aabbs` bucketed by place, for hit tests (`canvas::HitIndex`).
    pub(crate) hits: RefCell<canvas::HitIndex>,
    /// The scene's common bounds for the scroll bars, and the scene state
    /// (change nonce, length) they are for (`canvas::content_bounds`).
    pub(crate) content: RefCell<Option<((i64, usize), Option<[f64; 4]>)>>,
    /// `scrolledOutside`: there are elements but none shows (the painter
    /// tells after each paint); the 滚动回到内容 button shows.
    pub(crate) scrolled_outside: bool,
    /// The chrome's view (made on the first render).
    chrome: Option<Entity<chrome::ChromeView>>,
    /// The note while the CJK handwriting font downloads (`font_hint`).
    font_hint: Option<Entity<font_hint::FontHint>>,
    /// The next notify comes from a pointer move that leaves the chrome as
    /// it was (`chrome::ChromeView`).
    pub(crate) chrome_quiet: Cell<bool>,
    /// The hint beside the pointer, and when one last showed (`chrome::hints`).
    pub(crate) cursor_hint: Option<chrome::hints::CursorHintShown>,
    pub(crate) cursor_hint_at: Option<web_time::Instant>,
    /// W's memory of the containers an unwrap removed (`AppWrap`).
    pub(crate) wrap: actions::WrapMemory,
    /// The open shape-switch popup (`convertElementTypePopupAtom`).
    pub(crate) convert: Option<chrome::convert::Open>,
    /// Element links: the popup, the hovered icon, the link-to-element dialog (`links`).
    pub(crate) links: links::Links,
    /// The laser's trails (`laserTrails.localTrail`) and their outlines this frame (scene).
    pub(crate) laser: laser::LaserTrails,
    pub(crate) laser_paths: Vec<Vec<[f64; 2]>>,
    /// The open eye dropper (`activeEyeDropperAtom`).
    pub(crate) eye_dropper: Option<eye_dropper::EyeDropper>,
    /// The trackpad's last pressure (Force Touch, `MousePressureEvent`) while a pen stroke is drawn.
    pub(crate) pressure: Option<f32>,
    /// Find on canvas (⌘F, `find`), the last query (kept while the board is open), and a
    /// query the library search asked for before the canvas had its size.
    pub(crate) search: Option<find::Search>,
    pub(crate) search_query: String,
    search_pending: Option<String>,
    /// The command palette (⌘/, ⇧⌘P: `chrome::palette`) and the focus it holds.
    pub(crate) palette: Option<chrome::palette::Palette>,
    pub(crate) palette_focus: Option<crate::design::DialogFocus>,
    /// The library's tab of the sidebar (`library`), when open.
    pub(crate) library: Option<library::LibraryPanel>,
    /// The paste-charts dialog (`chrome::charts`) and the Mermaid dialog (`chrome::mermaid`), and their focus.
    pub(crate) charts: Option<chrome::charts::Charts>,
    pub(crate) charts_focus: Option<crate::design::DialogFocus>,
    pub(crate) mermaid: Option<chrome::mermaid::Mermaid>,
    pub(crate) mermaid_focus: Option<crate::design::DialogFocus>,
    /// The image export dialog (`chrome::export`), a loaded scene waiting for the
    /// overwrite confirmation, and their focus.
    pub(crate) export: Option<chrome::export::Export>,
    pub(crate) export_focus: Option<crate::design::DialogFocus>,
    pub(crate) loading: Option<restore::SceneData>,
    pub(crate) loading_focus: Option<crate::design::DialogFocus>,
    /// What exports are named after: the document's title (`set_title`).
    pub(crate) title: SharedString,
}

/// `BoardView::scope_stamp`: the content nonce, and each element of the
/// selection scope with its version (None: too many to check one by one).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ScopeStamp { content: i64, items: Option<Vec<(String, i64, i64)>> }

impl EventEmitter<BoardEvent> for BoardView {}
impl Focusable for BoardView {
    fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() }
}

pub(crate) fn tool_type(t: Tool) -> ToolType {
    match t {
        Tool::Selection => ToolType::Selection, Tool::Lasso => ToolType::Lasso, Tool::Hand => ToolType::Hand, Tool::Rectangle => ToolType::Rectangle,
        Tool::Diamond => ToolType::Diamond, Tool::Ellipse => ToolType::Ellipse, Tool::Arrow => ToolType::Arrow, Tool::Line => ToolType::Line,
        Tool::FreeDraw => ToolType::FreeDraw, Tool::Text => ToolType::Text, Tool::Image => ToolType::Image, Tool::Eraser => ToolType::Eraser,
        Tool::Frame => ToolType::Frame, Tool::StickyNote => ToolType::StickyNote,
        Tool::Embeddable => ToolType::Embeddable, Tool::Autoshape => ToolType::Autoshape, Tool::Laser => ToolType::Laser, Tool::BucketFill => ToolType::BucketFill,
    }
}

pub(crate) fn tool_of(t: ToolType) -> Tool {
    match t {
        ToolType::Lasso => Tool::Lasso, ToolType::Hand => Tool::Hand, ToolType::Rectangle => Tool::Rectangle, ToolType::Diamond => Tool::Diamond,
        ToolType::Ellipse => Tool::Ellipse, ToolType::Arrow => Tool::Arrow, ToolType::Line => Tool::Line, ToolType::FreeDraw => Tool::FreeDraw,
        ToolType::Text => Tool::Text, ToolType::Image => Tool::Image, ToolType::Eraser => Tool::Eraser, ToolType::Frame | ToolType::MagicFrame => Tool::Frame,
        ToolType::StickyNote => Tool::StickyNote, ToolType::Embeddable => Tool::Embeddable, ToolType::Autoshape => Tool::Autoshape, ToolType::Laser => Tool::Laser, ToolType::BucketFill => Tool::BucketFill, _ => Tool::Selection,
    }
}

/// What a closed board leaves for when it opens again in this run: the
/// board as it closed, its scene with the deleted elements its undo steps
/// need, its files, and the history (upstream keeps it for the session; the
/// document's own undo takes a board session as one step).
pub struct Kept { pub board: Arc<Board>, elements: Vec<Element>, files: BTreeMap<String, FileData>, history: History }

impl BoardView {
    /// `kept`: what this board left when it last closed; its history comes
    /// back when the board is still as it left it.
    pub fn new(board: Arc<Board>, kept: Option<Kept>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = AppState::default();
        app.apply_exported(&board.app);
        prefs::load(&mut app);
        // an interface in Chinese, Japanese or Korean will likely write it: Xiaolai, the handwriting
        // font's CJK half, starts coming now, quietly, so it is there before the first such text
        // (until then that text is drawn with the system's font, #618)
        if matches!(crate::settings::lang(), crate::settings::Lang::Zh | crate::settings::Lang::ZhTw | crate::settings::Lang::Ja | crate::settings::Lang::Ko) {
            crate::font_downloads::want(crate::font_downloads::XIAOLAI, crate::font_downloads::Mode::Fetch);
        }
        let kept = kept.filter(|k| *k.board == *board);
        let bd = Arc::unwrap_or_clone(board);
        let (elements, files, history) = match kept {
            Some(k) => (k.elements, k.files, k.history),
            None => (bd.elements, bd.files, History::new()),
        };
        let mut v = BoardView {
            scene: Scene::new(elements), files, app, height: bd.height, store: Store::new(), history,
            m: render::measure(window), painter: Rc::new(RefCell::new({ let mut p = render::Painter::default(); p.screen_frame_names = true; p })), focus: cx.focus_handle().tab_stop(true), bounds: Rc::default(), gesture: None, space: false, nudged: false, fitted: false,
            linear: None, multi: None, suggested: None, snap_lines: vec![], origin_snap_offset: None, text: None, text_tool_hover: None, frame_name: None, frame_labels: vec![], font_cache: None, font_previewing: false, refocus: false, hover_cursor: CursorStyle::Arrow, pointer: point(px(0.), px(0.)),
            menu: None, help: false, copied_styles: vec![], flowchart: FlowChartCreator::default(), navigator: FlowChartNavigator::default(),
            faded: FxHashMap::default(), saved: 0, slider: false, aabbs: RefCell::default(), hits: RefCell::default(), content: RefCell::default(), scrolled_outside: false, chrome: None, font_hint: None, chrome_quiet: Cell::new(false), cursor_hint: None, cursor_hint_at: None,
            wrap: Default::default(), convert: None, links: Default::default(), laser: Default::default(), laser_paths: vec![], eye_dropper: None, pressure: None, search: None, search_query: String::new(), search_pending: None, palette: None, palette_focus: None, library: None, charts: None, charts_focus: None, mermaid: None, mermaid_focus: None,
            export: None, export_focus: None, loading: None, loading_focus: None, title: crate::settings::tr("画板", "Board").into(),
        };
        // the loaded scene is the baseline, not an undoable step
        v.store.schedule_action(CaptureUpdateAction::Never);
        let _ = v.store.commit(Some(v.scene.elements_including_deleted()), Some(&v.app));
        v.saved = v.scene_version();
        cx.observe_global::<crate::font_downloads::Changed>(|me, cx| {
            if cx.global::<crate::font_downloads::Changed>().ok && cx.global::<crate::font_downloads::Changed>().id == crate::font_downloads::XIAOLAI { me.fonts_arrived(cx) }
        }).detach();
        // the library is the app's: another board's change shows in an open panel
        cx.observe_global::<library::Library>(|me, cx| if me.library.is_some() { cx.notify() }).detach();
        v
    }

    /// Xiaolai arrived (`font_downloads::Changed`): CJK texts measured with the
    /// fallbacks take their Xiaolai size (not an undo step; only texts whose
    /// box changes are touched, so a board measured with Xiaolai elsewhere
    /// stays as saved), and the cached shapes go.
    fn fonts_arrived(&mut self, cx: &mut Context<Self>) {
        use fdl_core::board::text::{redraw_text_bounding_box, refresh_text_dimensions};
        let m = self.m.clone();
        let stale: Vec<Element> = self.scene.non_deleted_elements().filter(|e| e.text().is_some_and(|t| fonts::needs_xiaolai(&t.original_text, t.font_family))).filter(|e| {
            let t = e.text().unwrap();
            let container = e.container_id().and_then(|c| self.scene.get_element(c));
            refresh_text_dimensions(e, container, &self.scene, Some(&t.original_text), None, &*m)
                .is_some_and(|d| d.text != t.text || (d.width - e.width).abs() > 0.01 || (d.height - e.height).abs() > 0.01)
        }).cloned().collect();
        for e in &stale { redraw_text_bounding_box(&mut self.scene, e, e.container_id(), &*m); }
        self.painter.borrow_mut().clear();
        if stale.is_empty() { cx.notify(); } else { self.commit(Some(CaptureUpdateAction::Never), cx); }
    }

    /// In the middle of something a scene from outside would pull from
    /// under it: a gesture, a text or frame name being edited, a line drawn
    /// click by click, a slider being dragged.
    pub fn busy(&self) -> bool { self.gesture.is_some() || self.text.is_some() || self.frame_name.is_some() || self.multi.is_some() || self.slider }

    /// The file changed outside (another program, an agent): its scene comes
    /// in as upstream takes a collaborator's (`updateScene` with
    /// `CaptureUpdateAction.NEVER`): not an undo step, nothing saved, the
    /// viewport, tool and what is still selected left as they were. The
    /// file's canvas color and grid come with it. Nothing happens when it is
    /// what is shown already (a sibling window's edit coming back).
    pub fn reload(&mut self, board: &Board, cx: &mut Context<Self>) {
        if *self.board() == (Board { height: self.height, ..board.clone() }) { return }
        let came: rustc_hash::FxHashSet<&str> = board.elements.iter().map(|e| e.id.as_str()).collect();
        // Deleted elements stay for the undo history; those the file has again are its.
        let gone = self.scene.elements_including_deleted().iter().filter(|e| e.is_deleted && !came.contains(e.id.as_str())).cloned();
        let elements: Vec<Element> = board.elements.iter().cloned().chain(gone).collect();
        self.scene.replace_all_elements(elements);
        self.files.extend(board.files.iter().map(|(k, v)| (k.clone(), v.clone())));
        self.app.apply_exported(&board.app);
        let here: rustc_hash::FxHashSet<String> = self.scene.non_deleted_elements().map(|e| e.id.clone()).collect();
        self.app.selected_element_ids.retain(|id| here.contains(id));
        if self.app.selected_element_ids.is_empty() { self.app.selected_group_ids.clear(); self.app.editing_group_id = None; }
        self.sync_linear();
        self.menu = None;
        // An outside writer may change an element without bumping its version: nothing cached by version holds.
        self.aabbs.borrow_mut().clear();
        *self.hits.borrow_mut() = canvas::HitIndex::default();
        *self.content.borrow_mut() = None;
        self.painter.borrow_mut().clear();
        self.store.schedule_action(CaptureUpdateAction::Never);
        let _ = self.store.commit(Some(self.scene.elements_including_deleted()), Some(&self.app));
        self.saved = self.scene_version();
        cx.notify();
    }

    // ---- what the chrome reads and calls

    pub fn tool(&self) -> Tool { tool_of(self.app.active_tool.ty) }
    pub fn tool_locked(&self) -> bool { self.app.active_tool.locked }
    pub fn app_state(&self) -> &AppState { &self.app }
    /// The scene in z-order, deleted elements included (what core's actions take).
    pub fn elements(&self) -> &[Element] { self.scene.elements_including_deleted() }
    /// `getSelectedElements` (default options): looked up by id and put in
    /// scene order instead of walking every element (the same list; upstream
    /// scans, which costs milliseconds per call on big boards mid-drag).
    pub fn selected_elements(&self) -> Vec<&Element> {
        let all = self.scene.elements_including_deleted();
        let mut idx: Vec<usize> = self.app.selected_element_ids.iter().filter_map(|id| self.scene.get_element_index(id)).filter(|&i| !all[i].is_deleted).collect();
        idx.sort_unstable();
        idx.into_iter().map(|i| &all[i]).collect()
    }
    /// What the properties panel's predicates read (`getTargetElements`,
    /// `getFormValue`, color targets, grouping): the selection, its labels and
    /// label containers and the edited text, in scene order. Upstream hands them
    /// every element; the answers are the same. A big selection keeps the
    /// whole scene (copying it would cost more than scanning).
    pub fn selection_scope(&self) -> Option<Vec<Element>> {
        if self.app.selected_element_ids.len() > 256 { return None; }
        let all = self.scene.elements_including_deleted();
        let mut idx: Vec<usize> = vec![];
        for id in self.app.selected_element_ids.iter().chain(self.app.editing_text_element.iter()) {
            let Some(i) = self.scene.get_element_index(id) else { continue };
            idx.push(i);
            let e = &all[i];
            idx.extend(e.bound_text_id().into_iter().chain(e.container_id()).filter_map(|r| self.scene.get_element_index(r)));
        }
        idx.sort_unstable();
        idx.dedup();
        Some(idx.into_iter().map(|i| all[i].clone()).collect())
    }
    /// What `selection_scope` holds now, to tell later whether it changed
    /// other than by moves (`scope_unchanged`).
    pub(crate) fn scope_stamp(&self) -> ScopeStamp {
        let items = self.selection_scope().map(|v| v.into_iter().map(|e| (e.id, e.version, e.version_nonce)).collect());
        ScopeStamp { content: self.scene.content_nonce(), items }
    }
    /// The scene's content is as at `stamp`, or (with the selection as it
    /// was: the caller checks the app state) its selection scope is, but
    /// for moves: an arrow bound to a dragged shape bends, the panel and
    /// chrome stay as they were.
    pub(crate) fn scope_unchanged(&self, stamp: &ScopeStamp) -> bool {
        stamp.content == self.scene.content_nonce() || stamp.items.as_ref().is_some_and(|v| v.iter().all(|(id, ver, n)| {
            self.scene.get_element(id).is_some_and(|e| (e.version, e.version_nonce) == (*ver, *n) || self.scene.translation(id).is_some_and(|t| t.from == (*ver, *n)))
        }))
    }
    pub fn can_undo(&self) -> bool { !self.history.is_undo_stack_empty() }
    pub fn can_redo(&self) -> bool { !self.history.is_redo_stack_empty() }
    pub fn context_menu(&self) -> Option<(Point<Pixels>, bool)> { self.menu }
    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) { if self.menu.take().is_some() { cx.notify(); } }
    pub fn help_open(&self) -> bool { self.help }
    /// A slider drag starts: until `end_slider`, its steps aren't undo steps.
    pub fn begin_slider(&mut self) { self.slider = true; }
    pub fn sliding(&self) -> bool { self.slider }
    /// The slider released: the drag's change becomes one undo step.
    pub fn end_slider(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.slider, false) { return; }
        self.store.schedule_capture();
        self.commit(None, cx);
    }
    pub fn set_help_open(&mut self, open: bool, cx: &mut Context<Self>) { if self.help != open { self.help = open; cx.notify(); } }

    /// `setActiveTool`: other tools than selection / lasso clear the
    /// selection; the image tool asks for files and goes back. The keys go
    /// to the board.
    pub fn set_tool(&mut self, t: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_tool(t, window, cx);
        self.focus(window, cx);
    }

    /// `set_tool` from the tool bar's keyboard: the keys stay on the bar.
    pub fn pick_tool(&mut self, t: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_pending(window, cx);
        let ty = tool_type(t);
        let toggle = matches!(ty, ToolType::Hand | ToolType::Eraser);
        let mut next = actions::update_active_tool(&self.app, ty);
        if toggle && self.app.active_tool.ty != ty { next.last_active_tool = Some(self.app.active_tool.ty); }
        if !toggle { next.last_active_tool = None; }
        if !matches!(ty, ToolType::Arrow | ToolType::Line) { self.suggested = None; }
        if !matches!(ty, ToolType::Selection | ToolType::Lasso) { self.set_linear(None); }
        self.snap_lines.clear();
        self.origin_snap_offset = None;
        self.app.frame_to_highlight = None;
        self.app.active_tool = next;
        if !matches!(ty, ToolType::Selection) {
            self.clear_selection();
            self.multi = None;
        }
        if ty == ToolType::FreeDraw { self.store.schedule_capture(); }
        self.commit(None, cx);
        if ty == ToolType::Image { tools::image::pick_images(self, window, cx); }
    }

    /// `run`: one user action (toolbar, panel, menu or shortcut).
    pub fn run(&mut self, a: BoardAction, window: &mut Window, cx: &mut Context<Self>) { run::run(self, a, window, cx) }

    pub fn focus(&self, window: &mut Window, cx: &mut App) { window.focus(&self.focus, cx); }

    // ---- state helpers

    pub fn viewport(&self) -> Viewport { self.app.viewport() }

    pub(crate) fn canvas(&self) -> Canvas {
        let b = self.bounds.get();
        Canvas { offset_left: f32::from(b.origin.x) as f64, offset_top: f32::from(b.origin.y) as f64, width: f32::from(b.size.width) as f64, height: f32::from(b.size.height) as f64 }
    }

    /// What the painter draws with: `screen = canvas origin + (scene + scroll) * zoom`.
    pub(crate) fn view(&self) -> render::View {
        let (v, b) = (self.viewport(), self.bounds.get());
        let z = v.zoom as f32;
        render::View { zoom: z, origin: point(b.origin.x + px(v.scroll_x as f32 * z), b.origin.y + px(v.scroll_y as f32 * z)) }
    }

    /// A window position in scene coordinates.
    pub(crate) fn scene_point(&self, p: Point<Pixels>) -> [f64; 2] { self.view().to_scene(p) }

    pub(crate) fn set_viewport(&mut self, v: Viewport, cx: &mut Context<Self>) {
        if v != self.viewport() {
            self.app.set_viewport(v);
            if let Some(t) = &mut self.text { t.restyle = true; }
            cx.notify();
        }
    }

    /// The selection's line editor follows `app.selected_linear_element`
    /// (undo, actions and selection changes set only that).
    pub(crate) fn sync_linear(&mut self) {
        match &self.app.selected_linear_element {
            None => self.linear = None,
            Some(s) => {
                if self.linear.as_ref().is_none_or(|l| l.element_id != s.element_id) {
                    self.linear = LinearElementEditor::new(&s.element_id, &mut self.scene, s.is_editing);
                }
                if let Some(l) = &mut self.linear { l.is_editing = s.is_editing; }
                if self.linear.is_none() { self.app.selected_linear_element = None; }
            }
        }
    }

    pub(crate) fn set_linear(&mut self, l: Option<LinearElementEditor>) {
        self.app.selected_linear_element = l.as_ref().map(|l| SelectedLinearElement { element_id: l.element_id.clone(), is_editing: l.is_editing });
        self.linear = l;
    }

    pub(crate) fn clear_selection(&mut self) {
        self.app.selected_element_ids.clear();
        self.app.selected_group_ids.clear();
        self.app.editing_group_id = None;
    }

    /// Applies an action's result and records it (`syncActionResult`).
    pub(crate) fn apply(&mut self, r: actions::ActionResult, cx: &mut Context<Self>) {
        if let Some(els) = r.elements { self.scene.replace_all_elements(els); }
        if let Some(a) = r.app_state {
            let vp = self.viewport();
            self.app = a;
            if self.viewport() != vp && let Some(t) = &mut self.text { t.restyle = true; }
        }
        self.sync_linear();
        self.commit(Some(r.capture_update), cx);
    }

    /// Upstream's store commit after a state update: `action` scheduled
    /// (None: `Eventually`), increments recorded, a save asked for when the
    /// elements changed.
    pub(crate) fn commit(&mut self, action: Option<CaptureUpdateAction>, cx: &mut Context<Self>) {
        if let Some(a) = action { self.store.schedule_action(a); }
        let incs = self.store.commit(Some(self.scene.elements_including_deleted()), Some(&self.app));
        self.history.record_increments(&incs);
        // another selection: W makes new containers again
        self.wrap.observe(&self.app.selected_element_ids);
        let v = self.scene_version();
        if v != self.saved {
            self.saved = v;
            cx.emit(BoardEvent::Changed);
        }
        links::follow_selection(self, cx);
        cx.notify();
    }

    /// What a save writes changed: an element, the files, or the canvas
    /// state a file carries (`for_export`: its color, the grid, locked
    /// groups; upstream's `onChange` fires for those too).
    fn scene_version(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let els = self.scene.elements_including_deleted();
        let n = els.iter().fold(els.len() as u64 ^ (self.files.len() as u64) << 40, |n, e| n.wrapping_mul(31).wrapping_add(e.version as u64 ^ (e.version_nonce as u64) << 1 ^ e.is_deleted as u64));
        let a = &self.app;
        let mut h = rustc_hash::FxHasher::default();
        (&a.view_background_color, a.grid_size.to_bits(), a.grid_step.to_bits(), a.grid_mode_enabled, &a.locked_multi_selections).hash(&mut h);
        n ^ h.finish().rotate_left(17)
    }

    /// What the board leaves as it closes (`Kept`), for its next opening.
    pub fn keep(&self) -> Kept {
        Kept { board: self.board(), elements: self.scene.elements_including_deleted().to_vec(), files: self.files.clone(), history: self.history.clone() }
    }

    /// The board as it is now (non-deleted elements, their files): what
    /// the block and the file save.
    pub fn board(&self) -> Arc<Board> {
        let elements: Vec<Element> = self.scene.non_deleted_elements().cloned().collect();
        let used: rustc_hash::FxHashSet<&str> = elements.iter().filter_map(|e| e.image().and_then(|i| i.file_id.as_deref())).collect();
        let files = self.files.iter().filter(|(k, _)| used.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        Arc::new(Board { elements, files, app: self.app.for_export(), height: self.height })
    }

    /// Ends what's pending before another action: text editing, a line
    /// drawn click by click.
    pub(crate) fn finish_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.is_some() { text_editor::submit(self, false, window, cx); }
        if self.frame_name.is_some() { frame_name::end(self, cx); }
        if self.multi.is_some() { tools::linear::finalize(self, cx); }
    }

    /// `actionZoomToFit` (⇧1); an empty board goes back to 100% at the origin.
    pub fn zoom_to_fit(&mut self, cx: &mut Context<Self>) {
        let r = actions::action_zoom_to_fit(self.scene.elements_including_deleted(), &self.app, self.canvas(), Some(FIT_OFFSETS), None);
        match r.app_state {
            Some(a) if self.scene.non_deleted_len() > 0 => self.set_viewport(a.viewport(), cx),
            _ => self.set_viewport(Viewport { scroll_x: self.canvas().width / 2., scroll_y: self.canvas().height / 2., zoom: 1. }, cx),
        }
    }

    pub fn zoom_in(&mut self, cx: &mut Context<Self>) { let v = viewport::zoom_in(self.viewport(), self.canvas(), None, None); self.set_viewport(v, cx); }
    pub fn zoom_out(&mut self, cx: &mut Context<Self>) { let v = viewport::zoom_out(self.viewport(), self.canvas(), None, None); self.set_viewport(v, cx); }
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) { let v = viewport::reset_zoom(self.viewport(), self.canvas(), None, None); self.set_viewport(v, cx); }

    /// What exports are named after (the editor tells: its document's title).
    pub fn set_title(&mut self, t: impl Into<SharedString>) { let t = t.into(); if !t.trim().is_empty() { self.title = t; } }

    /// Where the board is in the library, for its element links (the editor tells).
    pub fn set_link_place(&mut self, place: links::PlaceFn) { self.links.place = Some(place); }

    /// A link to element (or group) `id` followed into this board: it is shown
    /// and selected, once the canvas has its size.
    pub fn go_to_element(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.fitted { links::go_to(self, id, cx); } else { self.links.pending = Some(id.to_string()); }
    }

    /// The first view: the element a link asked for, else everything fit.
    pub(crate) fn first_view(&mut self, cx: &mut Context<Self>) {
        self.fitted = true;
        match self.links.pending.take() {
            Some(id) if links::go_to(self, &id, cx) => {}
            _ => self.zoom_to_fit(cx),
        }
        if let Some(q) = self.search_pending.take() { find::find_on_open(self, &q, cx); }
    }

    /// The library search found `q` in this board's text: find it on the canvas, the first match shown.
    pub fn find_on_open(&mut self, q: &str, cx: &mut Context<Self>) { find::find_on_open(self, q, cx) }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_pending(window, cx);
        cx.emit(BoardEvent::Close);
    }
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        text_editor::restyle(self, window, cx);
        tools::laser::tick(self, window, cx);
        find::follow_scene(self);
        let palette = chrome::palette::render(self, window, cx);
        let charts = chrome::charts::render(self, window, cx);
        let mermaid = chrome::mermaid::render(self, window, cx);
        let export = chrome::export::render(self, window, cx);
        let loading = chrome::export::render_confirm(self, window, cx);
        // and when the keys are nobody's (a menu or popup that held them closed): they come back to
        // the board, not to nothing until a click on it
        let refocus = std::mem::take(&mut self.refocus) || window.focused(cx).is_none();
        if refocus && self.text.is_none() && self.frame_name.is_none() { self.focus(window, cx); }
        let canvas_el = canvas::canvas_element(self, cx).into_any_element();
        let editor = text_editor::element(self, window, cx);
        let labels = frame_name::labels(self, window);
        let frame_name = frame_name::element(self, cx);
        let unlock = chrome::unlock::render(self, cx);
        let convert = chrome::convert::render(self, cx);
        let link_popup = links::popup(self, window, cx);
        let link_tip = links::hotspot(self);
        let link_dialog = links::dialog(self, window, cx);
        find::grab(self, window, cx);
        let search = find::panel(self, window, cx);
        library::grab(self, window, cx);
        let library = library::panel(self, window, cx);
        let me = cx.entity();
        let chrome = self.chrome.get_or_insert_with(|| cx.new(|cx| chrome::ChromeView::new(&me, cx))).clone();
        let hint = self.font_hint.get_or_insert_with(|| cx.new(font_hint::FontHint::new)).clone();
        div()
            .id("board")
            // view mode leaves out the editing keys (`keys::bind_keys`)
            .key_context(if self.app.view_mode_enabled { "Board ViewMode" } else { "Board" })
            .track_focus(&self.focus)
            .occlude()
            .relative()
            .size_full()
            .bg(render::color(color::color_or_black(&self.app.view_background_color), 1.))
            .font_family(crate::theme::DOC_UI_FONT)
            .cursor(canvas::cursor(self))
            .map(|d| keys::listeners(d, cx))
            .map(|d| canvas::listeners(d, cx))
            .child(canvas_el)
            // frame names (and the rename field) stay inside the board: a
            // frame scrolled off the left edge would put its name over the sidebar
            .child(div().absolute().top_0().left_0().size_full().overflow_hidden().children(labels).children(frame_name).children(unlock).children(convert))
            .children(editor)
            .child(AnyView::from(chrome).cached(StyleRefinement::default().absolute().top_0().left_0().size_full()))
            // the link popup over the chrome (upstream's `--zIndex-hyperlinkContainer` is over the UI layer)
            .child(div().absolute().top_0().left_0().size_full().overflow_hidden().children(link_tip).children(link_popup))
            .children(link_dialog)
            // find on canvas and the library, on the right over the chrome (upstream's sidebar's two tabs)
            .children(search)
            .children(library)
            .children(palette)
            .children(charts)
            .children(mermaid)
            .children(export)
            .children(loading)
            // the hint line follows gestures the cached chrome doesn't redraw for
            .children(chrome::hints::line(self))
            .children(chrome::hints::cursor(self))
            .child(hint)
            .children(canvas::capture_layer(self, cx))
            // over the chrome, under its popovers (upstream's `--zIndex-eyeDropperBackdrop`)
            .children(eye_dropper::render(self, cx))
    }
}

