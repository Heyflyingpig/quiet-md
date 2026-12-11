//! `BoardView::run`: every `BoardAction` through core's `actions/*` (one
//! function per upstream action), recorded per its `captureUpdate`, plus
//! what upstream's action manager does around them: undo / redo with the
//! history hooks, the clipboard (`actionClipboard.tsx`, `App.clipboard.ts`:
//! the `excalidraw/clipboard` JSON as text, which excalidraw.com pastes;
//! pasted text, HTML and images), copy / paste styles, grid and snapping.

use super::BoardView;
use super::action::{BoardAction, End, Layer};
use super::actions::*;
use super::align::Alignment;
use super::app_state::{StrokeRoundness, StrokeWidthKey, ToolType};
use super::binding::BindingHistoryHooks;
use super::clipboard::{PasteContent, PasteOpts, add_elements_from_paste_or_library, copy_to_clipboard, get_elements_to_copy, parse_clipboard, restore_pasted_elements, route_paste, text_elements_from_paste};
use super::history::CaptureUpdateAction;
use super::selection::{SelectedOpts, get_selected_elements};
use super::text::get_text_from_elements;
use super::text::TextHooks;
use super::types::StartOrEnd;
use super::{FIT_OFFSETS, Hooks};
use gpui::*;

pub fn run(me: &mut BoardView, a: BoardAction, window: &mut Window, cx: &mut Context<BoardView>) {
    // view mode runs only its own (`ActionManager`: `viewMode: true`)
    if me.app.view_mode_enabled && !a.in_view_mode() { return; }
    // the preferences kept in the app's (`prefs.rs`)
    let pref = matches!(a, BoardAction::ToggleSnap | BoardAction::ToggleGrid | BoardAction::ToggleArrowBinding | BoardAction::ToggleShowHints | BoardAction::ToggleMidpointSnapping
        | BoardAction::ToggleZenMode | BoardAction::ToggleStats | BoardAction::ToggleStatsPanel(_) | BoardAction::BoxSelection(_) | BoardAction::InputDevice(_));
    // viewport-only actions: no element copy, no store commit (its diff is
    // linear in the scene; the viewport isn't recorded anyway)
    match a {
        BoardAction::ZoomIn => return me.zoom_in(cx),
        BoardAction::ZoomOut => return me.zoom_out(cx),
        BoardAction::ResetZoom => return me.reset_zoom(cx),
        BoardAction::ZoomToFit => return me.zoom_to_fit(cx),
        BoardAction::ZoomToSelection | BoardAction::ZoomToFitSelection => {
            let f = if a == BoardAction::ZoomToSelection { action_zoom_to_fit_selection_in_viewport } else { action_zoom_to_fit_selection };
            let r = f(me.scene.elements_including_deleted(), &me.app, me.canvas(), Some(FIT_OFFSETS), None);
            if let Some(n) = r.app_state { me.set_viewport(n.viewport(), cx); }
            return;
        }
        BoardAction::ShowHelp => { me.help = !me.help; cx.notify(); return; }
        BoardAction::Link => { me.finish_pending(window, cx); return super::links::edit(me, window, cx); }
        BoardAction::CopyElementLink => return super::links::copy_element_link(me, cx),
        BoardAction::LinkToElement => {
            if !super::links::can_link_to_element(me) { return; }
            me.finish_pending(window, cx);
            let id = me.selected_elements()[0].id.clone();
            return super::links::open_dialog(me, &id, window, cx);
        }
        BoardAction::AddToLibrary => { me.finish_pending(window, cx); return super::library::add_selection(me, false, cx); }
        BoardAction::ToggleLibrary => return super::library::toggle(me, cx),
        BoardAction::ExportImage => return super::chrome::export::open(me, window, cx),
        BoardAction::SaveToDisk => return super::chrome::export::save_scene(me, window, cx),
        BoardAction::LoadScene => return super::chrome::export::pick_scene(me, window, cx),
        // `actionToggleTheme`: the app's 外观 (its own ⌘⇧D handler)
        BoardAction::ToggleAppearance => { cx.dispatch_action(&crate::app::ToggleDarkMode); return; }
        _ => {}
    }
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    // style changes reach the text being edited; others end it first
    let style = matches!(a, BoardAction::StrokeColor(_) | BoardAction::BackgroundColor(_) | BoardAction::FontSize(_) | BoardAction::FontFamily(_) | BoardAction::TextAlign(_) | BoardAction::VerticalAlign(_) | BoardAction::Opacity(_));
    if !style { me.finish_pending(window, cx); }
    // a pick applies to the elements as they were, not the preview
    if matches!(a, BoardAction::FontFamily(_)) { font_restore(me, cx); }
    let (els, app) = (me.scene.elements_including_deleted().to_vec(), me.app.clone());
    let r = match a {
        BoardAction::Undo | BoardAction::Redo => { history(me, a == BoardAction::Undo, cx); return; }
        BoardAction::SelectAll => action_select_all(&els, &app),
        BoardAction::Deselect => action_deselect(&els, &app),
        BoardAction::Delete => {
            if me.linear.as_ref().is_some_and(|l| l.is_editing) { delete_points(me, cx); return; }
            action_delete_selected(&els, &app, false)
        }
        BoardAction::Duplicate => { duplicate(me, cx); return; }
        BoardAction::Copy => { copy(me, cx); return; }
        BoardAction::CopyAsSvg => { copy_picture(me, false, cx); return; }
        BoardAction::CopyAsPng => { copy_picture(me, true, cx); return; }
        BoardAction::Cut => { copy(me, cx); action_delete_selected(&els, &app, false) }
        BoardAction::Paste => { paste(me, false, window, cx); return; }
        BoardAction::CopyStyles => { me.copied_styles = action_copy_styles(&els, &app); toast(Tone::Info, tr("样式已拷贝。", "Copied styles."), cx); return; }
        BoardAction::PasteStyles => action_paste_styles(&els, &app, &me.copied_styles.clone(), &*m, &hooks),
        BoardAction::Group => action_group(&els, &app),
        BoardAction::Ungroup => action_ungroup(&els, &app),
        BoardAction::Layer(Layer::Forward) => action_bring_forward(&els, &app),
        BoardAction::Layer(Layer::Backward) => action_send_backward(&els, &app),
        BoardAction::Layer(Layer::Front) => action_bring_to_front(&els, &app),
        BoardAction::Layer(Layer::Back) => action_send_to_back(&els, &app),
        BoardAction::Align(axis, position) => action_align(&els, &app, Alignment { position, axis }, &hooks),
        BoardAction::Distribute(axis) => action_distribute(&els, &app, axis, &hooks),
        BoardAction::FlipHorizontal => action_flip_horizontal(&els, &app, &*m, &hooks),
        BoardAction::FlipVertical => action_flip_vertical(&els, &app, &*m, &hooks),
        BoardAction::ToggleLock => action_toggle_element_lock(&els, &app),
        BoardAction::UnlockAll => action_unlock_all_elements(&els, &app),
        BoardAction::ToggleCrop => {
            // `actionToggleCropEditor`
            let sel = me.selected_elements();
            if me.app.cropping_element_id.is_some() || sel.len() != 1 || !sel[0].is_image() { return; }
            let mut a = app.clone();
            (a.is_cropping, a.cropping_element_id) = (false, Some(sel[0].id.clone()));
            ActionResult::new(None, Some(a), CaptureUpdateAction::Immediately)
        }
        BoardAction::FrameFromSelection => action_wrap_selection_in_frame(&els, &app),
        BoardAction::RemoveFromFrame => action_remove_all_elements_from_frame(&els, &app),
        BoardAction::StrokeColor(c) => action_change_stroke_color(&els, &app, &c),
        BoardAction::BackgroundColor(c) => action_change_background_color(&els, &app, &c),
        BoardAction::ViewBackgroundColor(c) => action_change_view_background_color(&app, &c),
        BoardAction::BucketFillColor(c) => { let mut a = app.clone(); a.current_item_background_color = c; ActionResult::new(None, Some(a), CaptureUpdateAction::Eventually) }
        BoardAction::CopyText => {
            let sel: Vec<_> = get_selected_elements(&els, &app.selected_element_ids, SelectedOpts { include_bound_text_element: true, ..Default::default() }).into_iter().cloned().collect();
            write_clipboard(get_text_from_elements(&sel, "\n\n"), cx);
            return;
        }
        BoardAction::SelectAllInFrame => action_select_all_elements_in_frame(&els, &app),
        BoardAction::TextAutoResize => action_text_auto_resize(&els, &app, None, &*m, &hooks),
        BoardAction::UnbindText | BoardAction::BindText | BoardAction::WrapTextInContainer => { bound_text(me, a, cx); return; }
        BoardAction::ToggleWrap => {
            let mut mem = std::mem::take(&mut me.wrap);
            let r = action_toggle_wrap(&els, &app, &mut mem, &*m, &hooks);
            me.wrap = mem;
            r
        }
        BoardAction::SwitchShape(to, back) => {
            let Some(open) = &me.convert else { return };
            let t = get_conversion_type_from_elements(&me.selected_elements());
            let r = convert_element_types(&els, &app, t, to, back, &open.cache, &*m, &hooks);
            // the converted line gets a new editor (its points changed)
            me.linear = None;
            r
        }
        BoardAction::FillStyle(f) => action_change_fill_style(&els, &app, f),
        BoardAction::StrokeWidth(w) => action_change_stroke_width(&els, &app, if w <= 1. { StrokeWidthKey::Thin } else if w <= 2. { StrokeWidthKey::Medium } else { StrokeWidthKey::Bold }),
        BoardAction::StrokeStyle(s) => action_change_stroke_style(&els, &app, s),
        BoardAction::Roughness(r) => action_change_sloppiness(&els, &app, r),
        BoardAction::ClearCanvas => action_clear_canvas(&els, &app),
        BoardAction::Opacity(o) => action_change_opacity(&els, &app, o),
        BoardAction::FontSize(s) => action_change_font_size(&els, &app, s, &*m, &hooks),
        BoardAction::FontFamily(f) => action_change_font_family(&els, &app, f, false, &*m, &hooks),
        BoardAction::TextAlign(t) => action_change_text_align(&els, &app, t, &*m, &hooks),
        BoardAction::VerticalAlign(v) => action_change_vertical_align(&els, &app, v, &*m, &hooks),
        BoardAction::Roundness(r) => action_change_roundness(&els, &app, if r { StrokeRoundness::Round } else { StrokeRoundness::Sharp }),
        BoardAction::TogglePolygon => action_toggle_polygon(&els, &app),
        BoardAction::FreedrawMode(v) => action_change_freedraw_mode(&els, &app, v),
        BoardAction::Arrowhead(end, h) => action_change_arrowhead(&els, &app, if end == End::Start { StartOrEnd::Start } else { StartOrEnd::End }, h),
        BoardAction::ArrowType(t) => action_change_arrow_type(&els, &app, t),
        BoardAction::ZoomIn | BoardAction::ZoomOut | BoardAction::ResetZoom | BoardAction::ZoomToFit | BoardAction::ZoomToSelection | BoardAction::ZoomToFitSelection | BoardAction::ShowHelp
            | BoardAction::Link | BoardAction::CopyElementLink | BoardAction::LinkToElement | BoardAction::AddToLibrary | BoardAction::ToggleLibrary
            | BoardAction::ExportImage | BoardAction::SaveToDisk | BoardAction::LoadScene => unreachable!(),
        BoardAction::ToggleGrid => {
            let mut a = app.clone();
            a.grid_mode_enabled = !a.grid_mode_enabled;
            a.objects_snap_mode_enabled = false;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Eventually)
        }
        BoardAction::ToggleSnap => {
            let mut a = app.clone();
            a.objects_snap_mode_enabled = !a.objects_snap_mode_enabled;
            a.grid_mode_enabled = false;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Eventually)
        }
        BoardAction::ToggleArrowBinding => {
            let mut a = app.clone();
            a.binding_preference = !a.binding_preference;
            a.is_binding_enabled = a.binding_preference;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
        }
        BoardAction::ToggleShowHints => {
            let mut a = app.clone();
            a.show_hints = !a.show_hints;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
        }
        BoardAction::ToggleMidpointSnapping => {
            let mut a = app.clone();
            a.is_midpoint_snapping_enabled = !a.is_midpoint_snapping_enabled;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
        }
        BoardAction::ToggleToolLock => {
            // `toggleLock`: locks the current tool; unlocking goes back to the
            // preferred selection tool
            let mut a = app.clone();
            let locked = !a.active_tool.locked;
            if !locked { a.active_tool = update_active_tool(&app, app.preferred_selection_tool.ty); }
            a.active_tool.locked = locked;
            if !locked && app.active_tool.ty != a.active_tool.ty {
                // what `setActiveTool` drops on leaving a drawing tool
                me.suggested = None;
                me.snap_lines.clear();
                a.frame_to_highlight = None;
            }
            ActionResult::new(None, Some(a), CaptureUpdateAction::Eventually)
        }
        BoardAction::ToggleZenMode => {
            let mut a = app.clone();
            a.zen_mode_enabled = !a.zen_mode_enabled;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
        }
        BoardAction::ToggleViewMode => view_mode(me, cx),
        BoardAction::ToggleStats => {
            let mut a = app.clone();
            a.stats.open = !a.stats.open;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
        }
        BoardAction::ToggleStatsPanel(bit) => {
            let mut a = app.clone();
            a.stats.panels ^= bit;
            ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
        }
        BoardAction::BoxSelection(m) => { let mut a = app.clone(); a.box_selection_mode = m; ActionResult::new(None, Some(a), CaptureUpdateAction::Never) }
        BoardAction::InputDevice(d) => { let mut a = app.clone(); a.input_device = d; ActionResult::new(None, Some(a), CaptureUpdateAction::Never) }
        BoardAction::ToggleAppearance => unreachable!(),
        BoardAction::InsertImage => { me.set_tool(super::action::Tool::Image, window, cx); return; }
        BoardAction::ToggleLinearEditor => {
            let sel = me.selected_elements();
            if !super::linear::can_toggle_linear_editor(&sel, me.linear.as_ref()) && !me.linear.as_ref().is_some_and(|l| l.is_editing) { return; }
            let id = me.linear.as_ref().map(|l| l.element_id.clone()).or_else(|| sel.first().map(|e| e.id.clone()));
            let l = me.linear.clone().or_else(|| id.and_then(|id| super::linear::LinearElementEditor::new(&id, &mut me.scene, false)));
            me.set_linear(l.map(|l| super::linear::toggle_linear_editor(&l)));
            me.commit(Some(CaptureUpdateAction::Immediately), cx);
            return;
        }
    };
    let mut r = r;
    if me.sliding() { r.capture_update = CaptureUpdateAction::Eventually; }
    me.apply(r, cx);
    if pref && let Err(e) = super::prefs::store(&me.app) { cx.emit(super::BoardEvent::Toast(crate::design::ToastTone::Error, format!("{}: {e}", crate::settings::tr("设置保存失败", "Saving settings failed")))); }
    // the editor follows style changes
    if style && let Some(t) = &mut me.text { t.restyle = true; }
}

/// `actionToggleViewMode` (⌥R): what's going on ends (`App.tsx`
/// `componentDidUpdate` and the interaction resets on entering: the crop,
/// the menus and popups, the unlock popup); the selection goes either way;
/// a drawing tool gives way to the selection tool (view mode has no tool
/// bar; upstream keeps it, but the left button pans regardless).
fn view_mode(me: &mut BoardView, cx: &mut Context<BoardView>) -> ActionResult {
    let on = !me.app.view_mode_enabled;
    super::tools::crop::finish(me, cx);
    me.menu = None;
    me.help = false;
    me.convert = None;
    super::chrome::set_pop(None, cx);
    me.clear_selection();
    me.set_linear(None);
    let mut a = me.app.clone();
    a.view_mode_enabled = on;
    a.active_locked_id = None;
    if on && !matches!(a.active_tool.ty, ToolType::Selection | ToolType::Lasso | ToolType::Hand) {
        a.active_tool = update_active_tool(&me.app, a.preferred_selection_tool.ty);
        me.suggested = None;
        me.snap_lines.clear();
    }
    ActionResult::new(None, Some(a), CaptureUpdateAction::Never)
}

/// `actionDuplicateSelection` (⌘D): nothing mid-drag; the selected points
/// while a line is being edited (`duplicateSelectedPoints`); else the
/// selection, then (`advanceListMarkers`, after the commit, as its own undo
/// step) the duplicated list items numbered on.
fn duplicate(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if me.gesture.as_ref().is_some_and(|g| matches!(g, super::canvas::Gesture::Select(s) if s.dragged)) { return; }
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    if let Some(le) = me.linear.clone().filter(|l| l.is_editing) {
        let Some(next) = le.duplicate_selected_points(&mut me.scene, &hooks) else { return };
        me.set_linear(Some(next));
        me.commit(Some(CaptureUpdateAction::Immediately), cx);
        return;
    }
    let before: rustc_hash::FxHashSet<String> = me.scene.elements_including_deleted().iter().map(|e| e.id.clone()).collect();
    let r = action_duplicate_selection(me.scene.elements_including_deleted(), &me.app, &hooks);
    me.apply(r, cx);
    let dups: Vec<String> = me.scene.elements_including_deleted().iter().filter(|e| !before.contains(&e.id)).map(|e| e.id.clone()).collect();
    if !super::list_marker::advance_duplicated_list_markers(&dups, &mut me.scene, &*m).is_empty() {
        me.commit(Some(CaptureUpdateAction::Immediately), cx);
    }
}

/// `actionDeleteSelected` while a line is being edited: its selected points
/// (none: nothing, as deleting the line is most likely a slip), all of them
/// the line; the point before the first deleted one is selected after.
fn delete_points(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let Some(le) = me.linear.clone() else { return };
    let Some(sel) = le.selected_points_indices.clone().filter(|s| !s.is_empty()) else { return };
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let n = me.scene.get_non_deleted_element(&le.element_id).and_then(|e| e.points().map(|p| p.len())).unwrap_or(0);
    if sel.len() < n { super::linear::delete_points(&mut me.scene, &le.element_id, &sel, Some(&le), &hooks); }
    let gone = sel.len() >= n || me.scene.get_element(&le.element_id).is_none_or(|e| e.is_deleted || e.points().is_none_or(|p| p.len() < 2));
    if gone {
        me.scene.mutate_element(&le.element_id, true, |e| e.is_deleted = true);
        me.clear_selection();
        me.set_linear(None);
    } else {
        me.set_linear(Some(super::linear::LinearElementEditor { selected_points_indices: Some(vec![sel[0].saturating_sub(1)]), ..le }));
    }
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
}

/// The font list's hover (`onHover` / `onLeave`): back to the elements as
/// they were when it opened, then (`Some`) the hovered family previewed on
/// the selection, uncaptured.
pub(crate) fn font_preview(me: &mut BoardView, family: Option<u32>, cx: &mut Context<BoardView>) {
    font_restore(me, cx);
    let Some(f) = family else { return };
    if me.font_cache.is_none() { return; }
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let r = action_change_font_family(me.scene.elements_including_deleted(), &me.app, f, true, &*m, &hooks);
    me.apply(r, cx);
    me.font_previewing = true;
}

/// Undoes a preview: the elements it changed go back to their cached state.
pub(crate) fn font_restore(me: &mut BoardView, cx: &mut Context<BoardView>) {
    if !std::mem::take(&mut me.font_previewing) { return; }
    let Some(cache) = me.font_cache.as_ref() else { return };
    let changed: Vec<super::types::Element> = cache.iter()
        .filter(|c| me.scene.get_element(&c.id).is_some_and(|e| e.version != c.version || e.version_nonce != c.version_nonce)).cloned().collect();
    for c in changed { me.scene.mutate_element(&c.id.clone(), true, move |e| *e = c); }
    me.commit(Some(CaptureUpdateAction::Eventually), cx);
}

/// `actionBoundText.tsx`: unbind the selection's labels (the freed texts
/// join the selection), bind a text to a container, or wrap free texts in
/// new rectangles (selected).
fn bound_text(me: &mut BoardView, a: BoardAction, cx: &mut Context<BoardView>) {
    use super::text::{bind_text_pair, bind_text_to_container, can_bind_text, unbind_text, wrap_texts_in_containers};
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let sel: Vec<String> = me.selected_elements().iter().map(|e| e.id.clone()).collect();
    let select: Vec<String> = match a {
        BoardAction::UnbindText => {
            let mut freed = vec![];
            for id in &sel {
                let sticky = me.scene.get_element(id).is_some_and(|e| e.is_sticky_note());
                if let Some(t) = unbind_text(&mut me.scene, id, &*m) {
                    freed.push(t);
                    if sticky { super::binding::update_bound_elements(id, &mut me.scene, &Default::default(), &hooks); }
                }
            }
            if freed.is_empty() { return; }
            sel.into_iter().chain(freed).collect()
        }
        BoardAction::BindText => {
            let pair = { let s = me.selected_elements(); can_bind_text(&s, &me.scene).then(|| bind_text_pair(&s)).flatten() };
            let Some((t, c)) = pair else { return };
            bind_text_to_container(&mut me.scene, &t, &c, &*m);
            vec![c]
        }
        _ => {
            let texts: Vec<String> = me.selected_elements().iter().filter(|e| e.is_text() && !e.is_bound_to_container()).map(|e| e.id.clone()).collect();
            if texts.is_empty() { return; }
            // upstream rounds per the default app state, not the current item's
            wrap_texts_in_containers(&mut me.scene, &texts, super::app_state::AppState::default().current_item_roundness == StrokeRoundness::Round, &*m)
        }
    };
    let els = me.scene.elements_including_deleted().to_vec();
    let targets: Vec<&super::types::Element> = select.iter().filter_map(|id| els.iter().find(|e| e.id == *id && !e.is_deleted)).collect();
    if a == BoardAction::WrapTextInContainer {
        me.app.selected_element_ids = select.iter().cloned().collect();
        me.app.selected_group_ids.clear();
    } else {
        super::selection::get_selection_state_for_elements(&targets, &els, &me.app, false).apply(&mut me.app);
    }
    me.sync_linear();
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
}

/// ⌘Z / ⇧⌘Z: not mid-gesture or while editing text.
fn history(me: &mut BoardView, undo: bool, cx: &mut Context<BoardView>) {
    if me.gesture.is_some() || me.text.is_some() || me.multi.is_some() { return; }
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let mut hh = BindingHistoryHooks { text: TextHooks(&*m), hooks: &hooks };
    let els = me.scene.elements_including_deleted().to_vec();
    let out = if undo { me.history.undo(&mut me.store, &els, &me.app, &mut hh) } else { me.history.redo(&mut me.store, &els, &me.app, &mut hh) };
    let Some((next, app)) = out else { return };
    me.scene.replace_all_elements(next);
    // undo restores the observed part (selection, editing group, line editor)
    let vp = me.app.viewport();
    let keep = me.app.clone();
    me.app = super::app_state::AppState { active_tool: keep.active_tool, scroll_x: vp.scroll_x, scroll_y: vp.scroll_y, zoom: vp.zoom, ..app };
    me.sync_linear();
    me.commit(Some(CaptureUpdateAction::Never), cx);
}

/// Writes text where the next paste reads it: the harness's stand-in
/// clipboard when a script set one, else the system clipboard.
pub(crate) fn write_clipboard(text: String, cx: &mut Context<BoardView>) {
    let mut fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap();
    if let Some(f) = fake.as_mut() {
        *f = crate::clipboard::FakeClipboard { text, ..Default::default() };
        return;
    }
    drop(fake);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

/// `actionCopy`: the selection (with labels and frame children) and its
/// files as `excalidraw/clipboard` JSON. Each picture goes along as a data
/// URL (`dataURL`, as upstream's), so it shows when pasted on
/// excalidraw.com or into another library; its library path stays beside
/// it, so a paste here finds the file it has.
fn copy(me: &mut BoardView, cx: &mut Context<BoardView>) {
    let els = me.scene.elements_including_deleted();
    let sel = get_elements_to_copy(els, &me.app);
    if sel.is_empty() { return; }
    let root = crate::store::Store::active_dir();
    let used: rustc_hash::FxHashSet<&str> = sel.iter().filter_map(|e| e.image().and_then(|i| i.file_id.as_deref())).collect();
    let files: std::collections::BTreeMap<String, super::types::FileData> = me.files.iter().filter(|(k, _)| used.contains(k.as_str())).map(|(k, f)| {
        let mut f = f.clone();
        if f.data_url.is_none() { f.data_url = fdl_core::whiteboard::data_url_in(&root, &f); }
        (k.clone(), f)
    }).collect();
    let out = copy_to_clipboard(&sel, Some(&files));
    if let Some((_, json)) = out.into_iter().find(|(t, _)| *t == super::image::mime::TEXT) { write_clipboard(json, cx); }
}

/// `actionCopyAsSvg` / `actionCopyAsPng` (`exportCanvas("clipboard-svg" |
/// "clipboard")`): the selection with its labels and frame children, or
/// the whole board, as an SVG (text) or a 2× PNG (image). Unlike upstream's
/// clipboard copies the scene goes along (the SVG `<metadata>` payload, the
/// PNG `tEXt` chunk, as its file exports embed it), so pasting the picture
/// back gives the elements.
///
/// CJK text embeds Xiaolai (`export_svg`, `fonts::load_into`): while it is
/// still being fetched (`crate::font_downloads`) the copy waits for it a few
/// seconds, then goes ahead with the fallback fonts and says so.
fn copy_picture(me: &mut BoardView, png: bool, cx: &mut Context<BoardView>) {
    let all = me.scene.elements_including_deleted();
    let els: Vec<super::types::Element> = if me.app.selected_element_ids.is_empty() { me.scene.non_deleted_elements().cloned().collect() }
        else { get_elements_to_copy(all, &me.app).into_iter().cloned().collect() };
    if els.is_empty() { return; }
    let used: rustc_hash::FxHashSet<&str> = els.iter().filter_map(|e| e.image().and_then(|i| i.file_id.as_deref())).collect();
    let files: std::collections::BTreeMap<_, _> = me.files.iter().filter(|(k, _)| used.contains(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    let bd = crate::whiteboard::Board { elements: els, files, app: me.app.for_export(), height: me.height };
    let cjk = crate::font_downloads::font(XL).is_none() && bd.elements.iter().any(|e| e.text().is_some_and(|t| super::fonts::needs_xiaolai(&t.text, t.font_family)));
    if !cjk { return write_picture(me, &bd, png, cx); }
    crate::font_downloads::want(XL, crate::font_downloads::Mode::Now);
    cx.spawn(async move |this, cx| {
        let t0 = web_time::Instant::now();
        while crate::font_downloads::font(XL).is_none() && crate::font_downloads::pending(XL) && t0.elapsed() < std::time::Duration::from_secs(EXPORT_FONT_WAIT) {
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
        }
        let _ = this.update(cx, |me, cx| {
            write_picture(me, &bd, png, cx);
            if crate::font_downloads::font(XL).is_none() {
                cx.emit(super::BoardEvent::Toast(crate::design::ToastTone::Info, crate::settings::tr("中文手写字体还没下载好，已用系统字体代替", "The CJK handwriting font isn't downloaded yet, so the system font was used.").into()));
            }
        });
    }).detach();
}

use crate::font_downloads::XIAOLAI as XL;

/// How long a copy as picture waits for Xiaolai (seconds).
const EXPORT_FONT_WAIT: u64 = 8;

fn write_picture(me: &mut BoardView, bd: &crate::whiteboard::Board, png: bool, cx: &mut Context<BoardView>) {
    let root = crate::store::Store::active_dir();
    let href = |f: &super::types::FileData| -> Option<String> {
        use base64::Engine;
        if let Some(u) = &f.data_url { return Some(u.clone()); }
        let bytes = fdl_core::vfs::read(crate::store::image_path_in(&root, f.path.as_deref()?)?).ok()?;
        Some(format!("data:{};base64,{}", f.mime_type, base64::engine::general_purpose::STANDARD.encode(bytes)))
    };
    let scene = super::json::serialize_as_json(&bd.elements, &bd.app, &bd.files, crate::whiteboard::FILE_SOURCE);
    let svg = bd.svg(&*me.m, &href);
    // `toast.copyToClipboardAsPng` / `…AsSvg`: the selection or the canvas, in the light look (ours always)
    let sel = !me.app.selected_element_ids.is_empty();
    if !png {
        let svg = svg.replacen("<metadata></metadata>", &format!("<metadata>{}</metadata>", super::encode::encode_svg_base64_payload(&scene)), 1);
        write_clipboard(svg, cx);
        toast(Tone::Info, if sel { tr("已将所选项作为 SVG 复制到剪贴板（浅色模式）", "Copied selection to clipboard as SVG (Light mode)") } else { tr("已将画布作为 SVG 复制到剪贴板（浅色模式）", "Copied canvas to clipboard as SVG (Light mode)") }, cx);
        return;
    }
    let Some(bytes) = rasterize(&svg, 2.).and_then(|p| super::encode::encode_png_metadata(&p, &scene).ok()) else {
        // `errors.copyToSystemClipboardFailed`
        return toast(Tone::Error, tr("无法复制到剪贴板。", "Couldn't copy to clipboard."), cx);
    };
    toast(Tone::Info, if sel { tr("已将所选项作为 PNG 复制到剪贴板（浅色模式）", "Copied selection to clipboard as PNG (Light mode)") } else { tr("已将画布作为 PNG 复制到剪贴板（浅色模式）", "Copied canvas to clipboard as PNG (Light mode)") }, cx);
    write_png_clipboard(bytes, cx);
}

/// PNG bytes where the next paste reads a picture: the harness's stand-in
/// clipboard when a script set one, else the system clipboard.
pub(crate) fn write_png_clipboard(bytes: Vec<u8>, cx: &mut Context<BoardView>) {
    let img = Image::from_bytes(ImageFormat::Png, bytes);
    let mut fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap();
    if let Some(f) = fake.as_mut() {
        *f = crate::clipboard::FakeClipboard { images: vec![img], ..Default::default() };
        return;
    }
    drop(fake);
    cx.write_to_clipboard(ClipboardItem::new_image(&img));
}

/// An SVG drawn at `scale` as PNG bytes.
pub(crate) fn rasterize(svg: &str, scale: f32) -> Option<Vec<u8>> {
    let mut o = resvg::usvg::Options::default();
    o.fontdb_mut().load_system_fonts();
    super::fonts::load_into(o.fontdb_mut(), super::text_wrapping::contains_cjk(svg));
    o.font_resolver.select_fallback = emoji_first();
    let tree = resvg::usvg::Tree::from_str(svg, &o).ok()?;
    let size = tree.size();
    let mut pm = resvg::tiny_skia::Pixmap::new((size.width() * scale).ceil() as u32, (size.height() * scale).ceil() as u32)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
    // tiny-skia keeps premultiplied pixels
    let px: Vec<u8> = pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    let img = image::RgbaImage::from_raw(pm.width(), pm.height(), px)?;
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// usvg's fallback, but an emoji goes to this system's colour face first (Apple Color Emoji, Segoe
/// UI Emoji, Noto Color Emoji): the SVG names upstream's `Segoe UI Emoji` after the text's own
/// face, which usvg never reads past, and its own pick is any face with the glyph, often a
/// monochrome one (#511: emoji in an exported PNG as on the canvas).
pub(crate) fn emoji_first() -> resvg::usvg::FallbackSelectionFn<'static> {
    let default = resvg::usvg::FontResolver::default_fallback_selector();
    Box::new(move |c, exclude, db| {
        if c as u32 >= 0x2000 {
            let q = |name| db.query(&resvg::usvg::fontdb::Query { families: &[resvg::usvg::fontdb::Family::Name(name)], ..Default::default() });
            let face = ["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"].into_iter().find_map(q);
            let has = |id: resvg::usvg::fontdb::ID| db.with_face_data(id, |d, i| ttf_parser::Face::parse(d, i).ok().and_then(|f| f.glyph_index(c)).is_some()).unwrap_or(false);
            if let Some(id) = face.filter(|id| !exclude.contains(id) && has(*id)) { return Some(id) }
        }
        default(c, exclude, db)
    })
}

/// A scene from a file or a picture put in at `at` (`addElementsFromPasteOrLibrary`).
pub fn insert_scene(me: &mut BoardView, els: &[super::types::Element], files: Option<&std::collections::BTreeMap<String, super::types::FileData>>, at: [f64; 2], retain_seed: bool, cx: &mut Context<BoardView>) {
    insert_scene_as(me, els, files, at, retain_seed, false, cx)
}

/// `insert_scene` of something made in one piece (a chart, a Mermaid
/// diagram): into the frame there only if all of it fits inside.
pub fn insert_whole(me: &mut BoardView, els: &[super::types::Element], files: Option<&std::collections::BTreeMap<String, super::types::FileData>>, at: [f64; 2], cx: &mut Context<BoardView>) {
    insert_scene_as(me, els, files, at, false, true, cx)
}

#[allow(clippy::too_many_arguments)]
fn insert_scene_as(me: &mut BoardView, els: &[super::types::Element], files: Option<&std::collections::BTreeMap<String, super::types::FileData>>, at: [f64; 2], retain_seed: bool, whole: bool, cx: &mut Context<BoardView>) {
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let frame = me.top_frame_at(at, &Default::default());
    let o = PasteOpts { scene_point: at, grid_size: me.grid(Default::default()), retain_seed, preserve_frame_children_order: false, top_layer_frame: frame.as_deref(), whole, measure: &*m, hooks: &hooks };
    let app = me.app.clone();
    // pictures that came inline (excalidraw.com's, another library's) go into `.assets`
    let mut files = files.cloned();
    if let Some(f) = &mut files { super::tools::image::store_inline_files(f, None); }
    if let Some(r) = add_elements_from_paste_or_library(&mut me.scene, &mut me.files, els, files.as_ref(), &app, &o) {
        r.selection.apply(&mut me.app);
        me.sync_linear();
        me.app.active_tool = update_active_tool(&me.app, ToolType::Selection);
        me.commit(Some(CaptureUpdateAction::Immediately), cx);
    }
}

/// The middle of the canvas, in scene coordinates (`position: "center"`).
pub(crate) fn view_center(me: &BoardView) -> [f64; 2] {
    let c = me.canvas();
    me.scene_point(point(px((c.offset_left + c.width / 2.) as f32), px((c.offset_top + c.height / 2.) as f32)))
}

/// `insertToEditor` (the Mermaid dialog): put in at the view's center, then the view
/// fit to them if they don't fit (`fit: "scale-down"`, `offsets: { ui: true }`).
pub(crate) fn insert_scene_fitted(me: &mut BoardView, els: &[super::types::Element], files: &std::collections::BTreeMap<String, super::types::FileData>, cx: &mut Context<BoardView>) {
    use super::viewport::{Fit, FitOpts, zoom_to_fit_bounds};
    let at = view_center(me);
    insert_whole(me, els, Some(files), at, cx);
    let b = { let sel = me.selected_elements(); if sel.is_empty() { return; } super::bounds::get_common_bounds(sel.iter().copied(), &me.scene) };
    let v = zoom_to_fit_bounds(b, me.viewport(), me.canvas(), FitOpts { fit: Fit::ScaleDown, offsets: Some(FIT_OFFSETS), ..Default::default() });
    me.set_viewport(v, cx);
}

/// `parseMermaidToExcalidraw` and `convertToExcalidrawElements`: the
/// definition's elements, and the picture a type that isn't converted
/// becomes (Pele's SVG drawn as a PNG: our pictures don't show SVG), its
/// file as a data URL until it's put in (`store_files`). `quotes`: the
/// dialog's retry with `"` as `'` (`convertMermaidToExcalidraw`), the first
/// error kept.
pub(crate) fn mermaid_scene(me: &BoardView, def: &str, quotes: bool) -> Result<(Vec<super::types::Element>, std::collections::BTreeMap<String, super::types::FileData>), String> {
    use super::mermaid::Parsed;
    use super::types::{FileData, ImageStatus};
    let m = me.m.clone();
    #[cfg(not(target_family = "wasm"))]
    let parse = |d: &str| super::mermaid::parse_mermaid_to_excalidraw(d, m.clone());
    // the web: in Mermaid's own part, fetched with the dialog (`chrome::mermaid::open`)
    #[cfg(target_family = "wasm")]
    let parse = |d: &str| crate::web_parts::mermaid_board(d, m.clone()).unwrap_or_else(|| Err(crate::settings::tr("正在载入 Mermaid…", "Loading Mermaid…").into()));
    let parsed = match parse(def) {
        Err(e) if quotes && def.contains('"') => parse(&def.replace('"', "'")).map_err(|_| e),
        r => r,
    }?;
    let mut files = std::collections::BTreeMap::new();
    let els = match parsed {
        Parsed::Elements(v) => {
            let hooks = Hooks(&*m);
            super::transform::convert_to_excalidraw_elements(&v, &super::transform::TransformOpts { regenerate_ids: true, measure: &*m, hooks: &hooks })?
        }
        Parsed::Image { svg, width, height } => {
            use base64::Engine;
            let png = rasterize(&svg, 2.).ok_or_else(|| "rasterize".to_string())?;
            let id = super::image::generate_id_from_file(&png);
            let now = super::mutate::get_updated_timestamp();
            let url = format!("data:{};base64,{}", super::image::mime::PNG, base64::engine::general_purpose::STANDARD.encode(&png));
            files.insert(id.clone(), FileData { id: id.clone(), mime_type: super::image::mime::PNG.into(), data_url: Some(url), path: None, created: now, last_retrieved: Some(now), version: None, extra: Default::default() });
            vec![super::new_element::new_image_element(super::new_element::ElementOpts { width, height, ..Default::default() }, Some(ImageStatus::Saved), Some(id), None, None)]
        }
    };
    Ok((els, files))
}

/// The Mermaid dialog's picture written into the library (`store_inline_files`).
pub(crate) fn store_files(files: &mut std::collections::BTreeMap<String, super::types::FileData>) { super::tools::image::store_inline_files(files, Some("mermaid")) }

/// The scene embedded in a pasted PNG or SVG (`loadFromBlob`), if any.
fn embedded_scene(bytes: &[u8], mime: &str) -> Option<super::restore::SceneData> {
    super::restore::load_from_blob(bytes, mime, "", None, None, &super::restore::RestoreOpts::load()).ok()
}

/// ⌘V (⇧⌘V: text as one element): elements, images, text.
pub fn paste(me: &mut BoardView, plain: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    me.finish_pending(window, cx);
    let fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().clone();
    let mut paths = vec![];
    let (text, html, images): (Option<String>, Option<String>, Vec<Image>) = match fake {
        Some(f) => ((!f.text.is_empty()).then_some(f.text), f.html, f.images),
        None => {
            let item = cx.read_from_clipboard();
            // pictures copied as files (the Finder's, a named one on the web): in under their names
            if let Some(p) = item.as_ref().and_then(|i| i.entries().iter().find_map(|e| if let ClipboardEntry::ExternalPaths(p) = e { Some(p.paths().to_vec()) } else { None })) { paths = p }
            let text = item.as_ref().and_then(|i| i.text());
            let html = if plain { None } else { crate::clipboard::clipboard_html(item.as_ref()) };
            let images = item.map(|i| i.entries().iter().filter_map(|e| if let ClipboardEntry::Image(img) = e { Some(img.clone()) } else { None }).collect()).unwrap_or_default();
            (text, html, images)
        }
    };
    let data = parse_clipboard(text.as_deref(), html.as_deref(), plain);
    let mimes: Vec<&str> = images.iter().map(|i| i.format.mime_type()).collect();
    let at = if me.bounds.get().contains(&me.pointer) { me.scene_point(me.pointer) } else { view_center(me) };
    if images.is_empty() && !plain && !paths.is_empty() && paths.iter().all(|p| crate::editor::image::is_local_image_file(p)) {
        super::tools::image::insert_files(me, paths, at, window, cx);
        return;
    }
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    match route_paste(&data, &mimes, plain) {
        PasteContent::Elements { elements, files, skeletons } => {
            let els = if skeletons {
                super::transform::convert_to_excalidraw_elements(&elements, &super::transform::TransformOpts { regenerate_ids: true, measure: &*m, hooks: &hooks }).unwrap_or_default()
            } else { restore_pasted_elements(&elements) };
            let files = files.as_ref().map(|f| super::restore::restore_files(Some(f)));
            insert_scene(me, &els, files.as_ref(), at, plain, cx);
        }
        PasteContent::ImageFiles(ix) => {
            // a lone PNG with a scene in it pastes the scene (`insertClipboardContent`)
            if let [i] = ix.as_slice() && let Some(img) = images.get(*i).filter(|i| i.format == ImageFormat::Png)
                && let Some(s) = embedded_scene(&img.bytes, super::image::mime::PNG) {
                insert_scene(me, &s.elements, Some(&s.files), at, false, cx);
                return;
            }
            let imgs: Vec<(Vec<u8>, String, Option<String>)> = ix.iter().filter_map(|i| images.get(*i)).filter_map(|img| {
                crate::editor::image::clipboard_image_data(img).ok().map(|(b, ext)| (b.into_owned(), ext.to_string(), None))
            }).collect();
            // `errors.imageInsertError`: none of them could be read
            if imgs.is_empty() && !ix.is_empty() { return toast(Tone::Error, tr("无法插入图像。请稍后再试……", "Couldn't insert image. Try again later..."), cx); }
            super::tools::image::insert_images(me, imgs, at, window, cx);
        }
        // the charts dialog (`openDialog: charts`)
        PasteContent::Spreadsheet { data, raw } => super::chrome::charts::open(me, data, raw, cx),
        // "Successful Mermaid": its elements at the pointer, else the text as text
        PasteContent::Mermaid(t) => match mermaid_scene(me, &t, false) {
            Ok((els, mut files)) => { store_files(&mut files); insert_whole(me, &els, Some(&files), at, cx) }
            Err(_) => if !paste_embeds(me, &t, plain, at, cx) { paste_text(me, &t, plain, at, cx) },
        },
        PasteContent::Text(t) => if !paste_embeds(me, &t, plain, at, cx) { paste_text(me, &t, plain, at, cx) },
        PasteContent::MixedContent(items) => {
            let t: Vec<String> = items.into_iter().filter_map(|i| if let super::clipboard::MixedItem::Text(t) = i { Some(t) } else { None }).collect();
            paste_text(me, &t.join("\n"), plain, at, cx);
        }
        PasteContent::SvgText(t) => match embedded_scene(t.as_bytes(), super::image::mime::SVG) {
            Some(s) => insert_scene(me, &s.elements, Some(&s.files), at, false, cx),
            // (upstream inserts other SVG code as an SVG image, which our pictures can't show)
            None => paste_text(me, &t, true, at, cx),
        },
        PasteContent::Nothing => {}
    }
}

/// "Pure embeddable URLs" (`App.clipboard.ts`): text whose every line is a
/// link that can embed pastes as web embeds, side by side 20 apart from the
/// pointer (`insertEmbeddableElement`: top left there, on the grid), selected.
fn paste_embeds(me: &mut BoardView, t: &str, plain: bool, at: [f64; 2], cx: &mut Context<BoardView>) -> bool {
    use super::embeddable::{embeddable_urls_from_paste, new_embeddable_for_link, EmbedToast};
    let urls = embeddable_urls_from_paste(t, plain);
    if urls.is_empty() { return false; }
    let grid = me.app.grid_mode_enabled.then_some(me.app.grid_size);
    let (mut ids, mut malformed, mut x) = (vec![], false, at[0]);
    for u in &urls {
        let [gx, gy] = super::utils::get_grid_point(x, at[1], grid);
        let Some((e, bad)) = new_embeddable_for_link(&super::utils::normalize_link(u), gx, gy, &me.app) else { continue };
        malformed |= bad;
        x = e.x + e.width + 20.;
        ids.push(e.id.clone());
        me.scene.insert_element(e);
    }
    if malformed { super::links::embed_toast(EmbedToast::UnrecognizedLinkFormat, cx); }
    if ids.is_empty() { return true; }
    super::tools::selection::select_only(me, &ids, false);
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
    true
}

fn paste_text(me: &mut BoardView, t: &str, plain: bool, at: [f64; 2], cx: &mut Context<BoardView>) {
    let m = me.m.clone();
    let pad = super::consts::TEXT_VIEWPORT_PADDING;
    let max = super::text_edit::get_max_text_width(me.canvas().width, pad, pad, me.app.zoom);
    let frames = |p: [f64; 2]| me.top_frame_at(p, &Default::default());
    let els = text_elements_from_paste(t, plain, at, &me.app, max, &*m, &frames);
    if els.is_empty() { return; }
    let ids: Vec<String> = els.iter().map(|e| e.id.clone()).collect();
    me.scene.insert_elements_at_index(els, None);
    super::tools::selection::select_only(me, &ids, false);
    me.app.active_tool = update_active_tool(&me.app, ToolType::Selection);
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
    // `toast.pasteAsSingleElement`, once a run (`PLAIN_PASTE_TOAST_SHOWN`)
    if !plain && ids.len() > 1 && !PLAIN_PASTE_TOAST_SHOWN.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let k = super::chrome::shortcut("CtrlOrCmd+Shift+V");
        cx.emit(super::BoardEvent::Toast(Tone::Info, crate::localized_format!("使用 {} 粘贴为单个元素，或粘贴到现有的文本编辑器里", "Use {} to paste as a single element, or paste into an existing text editor", k)));
    }
}

static PLAIN_PASTE_TOAST_SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

use crate::design::ToastTone as Tone;
use crate::settings::tr;

/// A toast over the board (`appState.toast`, an `errorMessage` as `Tone::Error`).
pub(crate) fn toast(tone: Tone, msg: &str, cx: &mut Context<BoardView>) { cx.emit(super::BoardEvent::Toast(tone, msg.to_string())); }

/// ⇧⌘> / ⇧⌘<.
pub fn font_step(me: &mut BoardView, bigger: bool, window: &mut Window, cx: &mut Context<BoardView>) {
    let _ = window;
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let els = me.scene.elements_including_deleted().to_vec();
    let r = if bigger { action_increase_font_size(&els, &me.app, &*m, &hooks) } else { action_decrease_font_size(&els, &me.app, &*m, &hooks) };
    me.apply(r, cx);
    // (⌘⇧> / ⌘⇧< in the text editor: the edited text's size)
    if let Some(t) = &mut me.text { t.restyle = true; }
}

#[cfg(test)]
mod raster_tests {
    /// An exported PNG keeps the board's pictures: an `<image>` with a data URL is drawn (resvg's
    /// `raster-images`; without it the picture is left out). After #511.
    #[test]
    fn rasterize_draws_embedded_pictures() {
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        use base64::Engine as _;
        let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.into_inner()));
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><image x="0" y="0" width="10" height="10" xlink:href="{url}"/></svg>"#);
        let out = image::load_from_memory(&super::rasterize(&svg, 1.).unwrap()).unwrap().to_rgba8();
        assert_eq!(out.get_pixel(5, 5).0, [255, 0, 0, 255]);
    }

    /// A colour emoji in a text element comes out in colour (Apple Color Emoji's sbix bitmaps,
    /// Segoe UI Emoji's COLR layers), not as a blank or a black outline.
    #[cfg(target_os = "macos")]
    #[test]
    fn rasterize_draws_colour_emoji() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><text x="2" y="32" font-size="32" font-family="Virgil, Segoe UI Emoji">🍎</text></svg>"#;
        let out = image::load_from_memory(&super::rasterize(svg, 1.).unwrap()).unwrap().to_rgba8();
        assert!(out.pixels().any(|p| p.0[3] > 200 && p.0[0] > 150 && p.0[1] < 90), "no red apple drawn");
    }
}
