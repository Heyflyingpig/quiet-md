//! Export and files, after Excalidraw `components/ImageExportDialog.tsx`,
//! `actions/actionExport.tsx` (`actionSaveFileToDisk`, `actionLoadScene`,
//! the export toggles), `data/index.ts` `exportCanvas`, `data/json.ts`
//! `saveAsJSON` / `loadFromJSON` and `OverwriteConfirm/*` @ 3a317b5.
//!
//! - 导出图片… (⇧⌘E, the main menu, the palette): a `design::Dialog` with the
//!   picture as it will come out on the left (drawn off the main thread,
//!   again as the choices change) and the choices on the right: the file
//!   name, 仅导出所选 (with a selection; a lone frame selected exports just
//!   that frame: `exportingFrame`), 背景, 深色模式, 嵌入画布数据, the scale
//!   1× / 2× / 3×; then PNG, SVG and 复制到剪贴板 (PNG). The toggles and the
//!   scale stay for the run, as upstream keeps them for the browser.
//! - 另存为… (⇧⌘S, `actionSaveFileToDisk`): the board as a `.excalidraw`
//!   file where the user says, its pictures inside (`file_json_in`).
//! - 打开… (`actionLoadScene`): a `.excalidraw` (or a picture holding a
//!   scene) replaces the board as one undo step, after the overwrite
//!   confirmation when there is something to lose; a `.excalidrawlib` goes
//!   into the library, as `loadSceneOrLibraryFromBlob` sends it.
//!
//! Differs: no ⌘O (the app's 打开 Markdown 文件 keeps it) and no ⌘S (a board
//! saves as it is edited); the save dialog is the system's, which asks
//! before overwriting a file; files are written whole, not through the File
//! System Access API's handle.

use super::*;
use crate::board::history::CaptureUpdateAction;
use crate::board::restore::{LoadError, RestoreOpts, SceneData, load_from_blob};
use crate::board::types::Element;
use crate::design::{Button, ButtonSize, Dialog, Segment, Segmented, Switch};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use crate::ui::TipExt;
use crate::whiteboard::{Board, ImageExport};
use std::path::PathBuf;
use std::sync::Arc;

/// The choices that stay for the run (upstream's `export*` app state, `browser: true`).
#[derive(Clone, Copy, PartialEq)]
struct Choices { background: bool, dark: bool, embed: bool, scale: u8 }

thread_local! { static CHOICES: std::cell::Cell<Option<Choices>> = const { std::cell::Cell::new(None) }; }

pub struct Export {
    name: Entity<TextField>,
    _sub: Subscription,
    /// `exportSelectionOnly`: on when the dialog opens with a selection.
    only_selected: bool,
    choices: Choices,
    /// The picture shown, and what it was drawn for (`key`).
    preview: Option<Arc<Image>>,
    shown: u64,
    drawing: u64,
}

/// `appState.exportScale`'s default: the screen's pixel ratio, 1 to 3.
fn default_choices(window: &Window) -> Choices {
    Choices { background: true, dark: false, embed: false, scale: window.scale_factor().round().clamp(1., 3.) as u8 }
}

/// `actionChangeExportScale` … the dialog (`openDialog: { name: "imageExport" }`).
pub(crate) fn open(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    me.finish_pending(window, cx);
    me.palette = None;
    me.help = false;
    set_pop(None, cx);
    // CJK text embeds Xiaolai: ask for it now, so it's likely here by the export
    crate::font_downloads::want(crate::font_downloads::XIAOLAI, crate::font_downloads::Mode::Now);
    let name = me.title.clone();
    let field = cx.new(|cx| {
        let mut t = TextField::new(tr("文件名", "File name"), cx);
        t.size = 14.;
        t.line_height = 16.;
        t.placeholder_color = design::color::placeholder();
        t.set_text(&name, cx);
        t
    });
    let sub = cx.subscribe(&field, |me: &mut BoardView, _, ev: &TextFieldEvent, cx| if let TextFieldEvent::Cancel = ev { close(me, cx) });
    let choices = CHOICES.with(|c| c.get()).unwrap_or_else(|| default_choices(window));
    me.export = Some(Export { name: field, _sub: sub, only_selected: !me.app.selected_element_ids.is_empty(), choices, preview: None, shown: 0, drawing: 0 });
    cx.notify();
}

pub(crate) fn close(me: &mut BoardView, cx: &mut Context<BoardView>) { if me.export.take().is_some() { me.refocus = true; cx.notify(); } }

/// What gets exported: the selection (with its labels and frame children)
/// when asked and there is one, else the board; its pictures inside. With a
/// lone frame selected, that frame alone (`exportingFrame`).
fn target(me: &BoardView, only_selected: bool) -> (Board, Option<String>) {
    let sel = only_selected && !me.app.selected_element_ids.is_empty();
    let frame = sel.then(|| me.selected_elements()).filter(|s| s.len() == 1 && s[0].is_frame_like()).map(|s| s[0].id.clone());
    let els: Vec<Element> = if sel && frame.is_none() { crate::board::clipboard::get_elements_to_copy(me.scene.elements_including_deleted(), &me.app).into_iter().cloned().collect() }
        else { me.scene.non_deleted_elements().cloned().collect() };
    let used: rustc_hash::FxHashSet<&str> = els.iter().filter_map(|e| e.image().and_then(|i| i.file_id.as_deref())).collect();
    let files = me.files.iter().filter(|(k, _)| used.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    let bd = Board { elements: els, files, app: me.app.for_export(), height: me.height };
    (bd.with_inline_files(&crate::store::Store::active_dir(), false), frame)
}

fn options(c: Choices, frame: Option<String>, scale: f64) -> ImageExport { ImageExport { background: c.background, dark: c.dark, embed_scene: c.embed, scale, frame } }

/// The file name typed, without what the system won't take; the board's name when empty.
fn file_name(me: &BoardView, d: &Export, cx: &App, ext: &str) -> String {
    let typed = d.name.read(cx).text.trim().to_string();
    let base = if typed.is_empty() { me.title.to_string() } else { typed };
    let base: String = base.chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).collect();
    // `.excalidraw.png` / `.excalidraw.svg` when the scene is inside, as upstream names them
    format!("{base}{}.{ext}", if d.choices.embed && ext != "excalidraw" { ".excalidraw" } else { "" })
}

/// The PNG of `bd`: its SVG drawn at the scale, the scene in a `tEXt` chunk when embedded.
fn png_of(svg: &str, scene: Option<String>, scale: f32) -> Option<Vec<u8>> {
    let png = crate::board::run::rasterize(svg, scale)?;
    match scene { Some(s) => crate::board::encode::encode_png_metadata(&png, &s).ok(), None => Some(png) }
}

/// The picture with the dialog's choices: the SVG text, and the scene to put in a PNG.
fn render_export(me: &BoardView, d: &Export, svg_scale: f64) -> (String, Option<String>) {
    let (bd, frame) = target(me, d.only_selected);
    let svg = bd.export_svg(&*me.m, &options(d.choices, frame, svg_scale));
    (svg, d.choices.embed.then(|| bd.file_json()))
}

/// Where a file the user names lands: the save dialog (or the harness's answer), from Downloads.
fn ask_path(name: &str, cx: &mut Context<BoardView>) -> impl std::future::Future<Output = Option<PathBuf>> + 'static {
    let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
    let downloads = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
    let rx = picked.is_none().then(|| cx.prompt_for_new_path(&downloads, Some(name)));
    async move { match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked } }
}

fn error(msg: &str, cx: &mut Context<BoardView>) { cx.emit(crate::board::BoardEvent::Toast(crate::design::ToastTone::Error, msg.to_string())); }

/// The dialog's PNG / SVG button: drawn, then written where the user says.
fn save_image(me: &mut BoardView, png: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(d) = me.export.as_ref() else { return };
    let scale = d.choices.scale as f64;
    // the SVG at the scale's size (`exportScale`); a PNG drawn from the SVG at 1, times the scale
    let (svg, scene) = render_export(me, d, if png { 1. } else { scale });
    let name = file_name(me, d, cx, if png { "png" } else { "svg" });
    let path = ask_path(&name, cx);
    cx.spawn_in(window, async move |this, cx| {
        let Some(p) = path.await else { return };
        let bytes = if png { cx.background_executor().spawn(async move { png_of(&svg, scene, scale as f32) }).await } else { Some(svg.into_bytes()) };
        let r = match bytes { Some(b) => fdl_core::vfs::write(&p, b).map_err(|e| e.to_string()), None => Err(tr("无法导出图片", "Couldn't export the image").to_string()) };
        // the dialog stays, as upstream's does: PNG then SVG
        if let Err(e) = r { let _ = this.update(cx, |_, cx| error(&e, cx)); }
    }).detach();
}

/// 复制到剪贴板: the PNG with the dialog's choices (`exportCanvas("clipboard")`).
fn copy_png(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(d) = me.export.as_ref() else { return };
    let (svg, scene) = render_export(me, d, 1.);
    let (scale, sel, dark) = (d.choices.scale as f32, d.only_selected && !me.app.selected_element_ids.is_empty(), d.choices.dark);
    cx.spawn_in(window, async move |this, cx| {
        let bytes = cx.background_executor().spawn(async move { png_of(&svg, scene, scale) }).await;
        let _ = this.update(cx, |_, cx| {
            let Some(b) = bytes else { return error(tr("无法复制到剪贴板。", "Couldn't copy to clipboard."), cx) };
            crate::board::run::write_png_clipboard(b, cx);
            // `toast.copyToClipboardAsPng`: what, and in which look
            let msg = match (sel, dark) {
                (true, false) => tr("已将所选项作为 PNG 复制到剪贴板（浅色模式）", "Copied selection to clipboard as PNG (Light mode)"),
                (true, true) => tr("已将所选项作为 PNG 复制到剪贴板（深色模式）", "Copied selection to clipboard as PNG (Dark mode)"),
                (false, false) => tr("已将画布作为 PNG 复制到剪贴板（浅色模式）", "Copied canvas to clipboard as PNG (Light mode)"),
                (false, true) => tr("已将画布作为 PNG 复制到剪贴板（深色模式）", "Copied canvas to clipboard as PNG (Dark mode)"),
            };
            cx.emit(crate::board::BoardEvent::Toast(crate::design::ToastTone::Info, msg.into()));
        });
    }).detach();
}

/// What the preview shows, as a number: the choices, the selection and the scene.
fn key(me: &BoardView, d: &Export) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    (d.only_selected, d.choices.background, d.choices.dark, d.choices.embed, me.scene.content_nonce(), me.files.len(), &me.app.view_background_color).hash(&mut h);
    if d.only_selected { for id in &me.app.selected_element_ids { id.hash(&mut h); } }
    h.finish() | 1
}

/// The longer side of the preview bitmap (px).
const PREVIEW_PX: f64 = 1200.;

/// Draws the preview again when what it shows changed (off the main thread).
fn refresh_preview(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(d) = me.export.as_ref() else { return };
    let k = key(me, d);
    if k == d.shown || k == d.drawing { return; }
    let (svg, _) = render_export(me, d, 1.);
    let width = |s: &str| s.split("width=\"").nth(1).and_then(|w| w.split('"').next()).and_then(|w| w.parse::<f64>().ok());
    let height = |s: &str| s.split("height=\"").nth(1).and_then(|w| w.split('"').next()).and_then(|w| w.parse::<f64>().ok());
    let long = width(&svg).unwrap_or(1.).max(height(&svg).unwrap_or(1.)).max(1.);
    let scale = (PREVIEW_PX / long).min(2.) as f32;
    if let Some(d) = me.export.as_mut() { d.drawing = k; }
    cx.spawn_in(window, async move |this, cx| {
        let png = cx.background_executor().spawn(async move { crate::board::run::rasterize(&svg, scale) }).await;
        let _ = this.update(cx, |me, cx| {
            let Some(d) = me.export.as_mut().filter(|d| d.drawing == k) else { return };
            d.preview = png.map(|b| Arc::new(Image::from_bytes(ImageFormat::Png, b)));
            d.shown = k;
            d.drawing = 0;
            cx.notify();
        });
    }).detach();
}

fn set_choices(me: &mut BoardView, f: impl FnOnce(&mut Choices), cx: &mut Context<BoardView>) {
    let Some(d) = me.export.as_mut() else { return };
    f(&mut d.choices);
    d.shown = 0;
    CHOICES.with(|c| c.set(Some(d.choices)));
    cx.notify();
}

/// The dialog over the board, when open.
pub(crate) fn render(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let open = me.export.is_some();
    me.export_focus.get_or_insert_with(|| design::DialogFocus::new(cx)).sync(open, window, cx);
    if !open { return None; }
    refresh_preview(me, window, cx);
    let d = me.export.as_ref()?;
    let g = design::geo();
    let muted = design::color::muted_foreground();
    let has_sel = !me.app.selected_element_ids.is_empty();
    // the picture on a checkerboard-free well (`ImageExportModal__preview__canvas`)
    let preview = div().flex_1().min_w_0().h(px(360.)).rounded(px(design::R)).bg(design::color::muted()).p(px(16.)).flex().items_center().justify_center()
        .children(crate::devtools::anchor_probe("board-export-preview"))
        .child(match &d.preview {
            Some(i) => img(i.clone()).max_w_full().max_h_full().object_fit(ObjectFit::Contain).into_any_element(),
            None => div().text_color(muted).child(tr("正在生成预览…", "Rendering preview…")).into_any_element(),
        });
    let focused = d.name.read(cx).focus_handle(cx).is_focused(window);
    let name = design::Field::new("board-export-name").focused(focused).relative().children(crate::devtools::anchor_probe("board-export-name")).child(div().flex_1().min_w_0().child(d.name.clone()));
    let row = |id: &'static str, label: &'static str, tip: Option<&'static str>, on: bool, f: fn(&mut BoardView, &mut Context<BoardView>)| {
        let control = div().id(id).flex_none().cursor_pointer().relative().children(crate::devtools::anchor_probe(id)).child(Switch::new(on).keyed(id)).on_click(cx.listener(move |me, _, _, cx| f(me, cx)));
        div().flex().items_center().justify_between().gap(px(12.)).min_h(px(32.))
            .child(div().flex().items_center().gap(px(6.)).child(label).when_some(tip, |d, t| d.child(div().id((id, 1usize)).child(design::icon("circle-question", 14., muted)).tip(t, None))))
            .child(control)
    };
    let c = d.choices;
    let mut scale = Segmented::new();
    for s in 1..=3u8 {
        scale = scale.child(Segment::new(("board-export-scale", s as usize), format!("{s}×")).selected(c.scale == s).on_click(cx.listener(move |me, _, _, cx| set_choices(me, |c| c.scale = s, cx))));
    }
    let settings = div().w(px(260.)).flex_none().flex().flex_col().gap(px(8.))
        .child(name)
        .when(has_sel, |el| el.child(row("board-export-selected", tr("仅导出所选", "Only selected"), None, d.only_selected, |me, cx| { if let Some(d) = &mut me.export { d.only_selected = !d.only_selected; d.shown = 0; } cx.notify(); })))
        .child(row("board-export-background", tr("背景", "Background"), None, c.background, |me, cx| set_choices(me, |c| c.background = !c.background, cx)))
        .child(row("board-export-dark", tr("深色模式", "Dark mode"), None, c.dark, |me, cx| set_choices(me, |c| c.dark = !c.dark, cx)))
        .child(row("board-export-embed", tr("嵌入画布数据", "Embed scene"), Some(tr("画布数据将被保存到导出的 PNG / SVG 文件中，以便从中恢复画布。\n这会增大导出文件的体积。", "Scene data will be saved into the exported PNG/SVG file so that the scene can be restored from it.\nWill increase exported file size.")), c.embed, |me, cx| set_choices(me, |c| c.embed = !c.embed, cx)))
        .child(div().flex().items_center().justify_between().gap(px(12.)).min_h(px(32.)).child(tr("缩放比例", "Scale")).child(scale))
        .child(div().flex_1())
        .child(div().flex().gap(px(8.)).pt(px(8.))
            .child(Button::primary("board-export-png").relative().children(crate::devtools::anchor_probe("board-export-png")).label("PNG").icon("export").flex_1().on_click(cx.listener(|me, _, window, cx| save_image(me, true, window, cx))))
            .child(Button::primary("board-export-svg").relative().children(crate::devtools::anchor_probe("board-export-svg")).label("SVG").icon("export").flex_1().on_click(cx.listener(|me, _, window, cx| save_image(me, false, window, cx)))))
        .child(Button::outline("board-export-copy").relative().children(crate::devtools::anchor_probe("board-export-copy")).label(tr("复制到剪贴板", "Copy to clipboard")).icon("copy").w_full().on_click(cx.listener(|me, _, window, cx| copy_png(me, window, cx))));
    let board = cx.entity().downgrade();
    let scope = me.export_focus.as_ref().unwrap();
    let dialog = Dialog::new("board-export").title(tr("导出图片", "Export image")).w(px(820.)).max_w_full().max_h_full()
        .keys(scope, move |_, cx| { let _ = board.update(cx, close); }, None::<fn(&mut Window, &mut App)>)
        .closable(cx.listener(|me, _, _, cx| close(me, cx)))
        .child(div().flex().gap(px(20.)).text_size(px(g.text)).child(preview).child(settings));
    Some(help::modal("board-export", dialog, true, close, cx).into_any_element())
}

// ---------------------------------------------------------------------------
// .excalidraw files
// ---------------------------------------------------------------------------

/// 另存为… (`actionSaveFileToDisk`): the whole board as a `.excalidraw` file,
/// its pictures inside, where the user says.
pub(crate) fn save_scene(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    me.finish_pending(window, cx);
    set_pop(None, cx);
    let json = me.board().file_json_in(&crate::store::Store::active_dir());
    let base: String = me.title.chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).collect();
    let path = ask_path(&format!("{base}.excalidraw"), cx);
    cx.spawn_in(window, async move |this, cx| {
        let Some(p) = path.await else { return };
        if let Err(e) = fdl_core::vfs::write(&p, json) { let _ = this.update(cx, |_, cx| error(&e.to_string(), cx)); }
    }).detach();
}

/// 打开… (`actionLoadScene`): picks a file, then loads it (`load_file`).
pub(crate) fn pick_scene(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    me.finish_pending(window, cx);
    set_pop(None, cx);
    let picked = crate::devtools::take_pick();
    let rx = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(tr("打开", "Open").into()), extensions: None }));
    cx.spawn_in(window, async move |this, cx| {
        let paths = match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked };
        let Some(p) = paths.and_then(|v| v.into_iter().next()) else { return };
        let _ = this.update(cx, |me, cx| load_file(me, &p, cx));
    }).detach();
}

/// `loadFromJSON` / `loadSceneOrLibraryFromBlob`: a scene asks before it
/// replaces a board with something on it; a library goes into the library.
pub(crate) fn load_file(me: &mut BoardView, p: &std::path::Path, cx: &mut Context<BoardView>) {
    let Ok(bytes) = fdl_core::vfs::read(p) else { return error(tr("无法加载无效的文件", "Couldn't load invalid file"), cx) };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let local = me.app.for_export();
    let map = crate::board::utils::array_to_map(me.scene.elements_including_deleted());
    match load_from_blob(&bytes, "", &name, Some(&local), Some(&map), &RestoreOpts::load()) {
        Ok(data) if me.scene.non_deleted_len() == 0 => apply_scene(me, data, cx),
        Ok(data) => { me.loading = Some(data); cx.notify(); }
        Err(LoadError::Library) => { crate::board::library::import_json(me, &String::from_utf8_lossy(&bytes), cx); }
        // `errors.imageDoesNotContainScene`
        Err(LoadError::ImageWithoutScene) => error(tr("导入图片失败：此图片不含画布数据。是否在导出时启用了嵌入画布数据？", "Importing images isn't supported at the moment.\n\nDid you want to import a scene? This image does not seem to contain any scene data. Have you enabled this during export?"), cx),
        Err(_) => error(tr("无法加载无效的文件", "Couldn't load invalid file"), cx),
    }
}

/// The loaded scene in place of the board (`actionLoadScene`'s result, one
/// undo step): what isn't in it is deleted, its canvas state taken over,
/// its pictures put into `.assets`, the view fit to it.
fn apply_scene(me: &mut BoardView, mut data: SceneData, cx: &mut Context<BoardView>) {
    crate::board::tools::image::store_inline_files(&mut data.files, None);
    let came: rustc_hash::FxHashSet<&str> = data.elements.iter().map(|e| e.id.as_str()).collect();
    let gone: Vec<Element> = me.scene.elements_including_deleted().iter().filter(|e| !came.contains(e.id.as_str()))
        .map(|e| if e.is_deleted { e.clone() } else { crate::board::mutate::new_element_with(e, |n| n.is_deleted = true, false) }).collect();
    let elements: Vec<Element> = data.elements.into_iter().chain(gone).collect();
    me.scene.replace_all_elements(elements);
    me.files.extend(data.files);
    me.app.apply_exported(&data.app_state);
    me.clear_selection();
    me.set_linear(None);
    me.painter.borrow_mut().clear();
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
    me.zoom_to_fit(cx);
}

/// The overwrite confirmation (`OverwriteConfirmDialog` for a file loaded
/// over a board): back the board up first (另存为…, 导出图片…), or load.
pub(crate) fn render_confirm(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let shown = me.loading.is_some();
    me.loading_focus.get_or_insert_with(|| design::DialogFocus::new(cx)).sync(shown, window, cx);
    if !shown { return None; }
    let cancel = |me: &mut BoardView, cx: &mut Context<BoardView>| { me.loading = None; me.refocus = true; cx.notify(); };
    let footer = div().flex().flex_wrap().justify_end().gap(px(8.))
        .child(Button::ghost("board-load-save").sized(ButtonSize::Default).icon("export").label(tr("另存为…", "Save to disk")).on_click(cx.listener(|me, _, window, cx| save_scene(me, window, cx))))
        .child(Button::ghost("board-load-export").sized(ButtonSize::Default).icon("excalidraw/image").label(tr("导出图片…", "Export image")).on_click(cx.listener(|me, _, window, cx| open(me, window, cx))))
        .child(div().flex_1())
        .child(Button::outline("board-load-cancel").label(tr("取消", "Cancel")).autofocus().on_click(cx.listener(move |me, _, _, cx| cancel(me, cx))))
        .child(Button::destructive("board-load-confirm").relative().children(crate::devtools::anchor_probe("board-load-confirm")).label(tr("从文件加载", "Load from file")).on_click(cx.listener(|me, _, _, cx| {
            let Some(data) = me.loading.take() else { return };
            me.refocus = true;
            apply_scene(me, data, cx);
        })));
    let board = cx.entity().downgrade();
    let scope = me.loading_focus.as_ref().unwrap();
    let dialog = Dialog::alert("board-load-dialog").title(tr("从文件加载", "Load from file"))
        .description(tr("从文件加载会替换画板上现有的全部内容。可以先用下面的方式备份当前画板。", "Loading from a file will replace your existing content. You can back up your drawing first using one of the options below."))
        .footer(footer).w(px(560.)).max_w_full()
        .keys(scope, move |_, cx| { let _ = board.update(cx, |me, cx| cancel(me, cx)); }, None::<fn(&mut Window, &mut App)>);
    Some(help::modal("board-load-dialog", dialog, false, cancel, cx).into_any_element())
}

/// For `board-state`: the export dialog's choices, a scene waiting for the confirmation.
#[cfg(feature = "devtools")]
pub(crate) fn state(me: &BoardView, cx: &App) -> String {
    let e = match &me.export {
        None => "export=-".to_string(),
        Some(d) => format!("export=[sel={} bg={} dark={} embed={} scale={} preview={} name={:?}]", d.only_selected, d.choices.background, d.choices.dark, d.choices.embed, d.choices.scale, d.preview.is_some(), d.name.read(cx).text),
    };
    format!("{e} loading={}", me.loading.as_ref().map_or(0, |d| d.elements.len()))
}
