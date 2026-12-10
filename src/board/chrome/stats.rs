//! The stats panel (画布与形状属性, ⌥/), after Excalidraw
//! `components/Stats/index.tsx`, `Collapsible.tsx`, `DragInput.tsx` and
//! `Stats.scss` @ 3a317b5: top right, 204 wide, under the tool bar's line;
//! a title with its close button, then two sections that open and close
//! (概况: the scene's shapes and size, the grid step while the grid shows;
//! 形状属性: the selection's position, size, angle and font size, each a
//! field whose label drags the value: Shift by steps). The numbers and the
//! edits are core's (`fdl_core::board::stats`). Looks: a `panel` with the
//! app's fields (`design::Field`, small) and text sizes. Differs: the angle
//! and font size fields are labelled A and F (upstream draws icons for
//! them); the scene's size isn't throttled; a field takes its value on ↩
//! or leaving it (as upstream), Esc puts the value back.

use super::*;
use crate::board::action::BoardAction;
use crate::board::app_state::{AppState, STATS_ELEMENT_PROPERTIES, STATS_GENERAL};
use crate::board::binding::BindingCtx;
use crate::board::history::CaptureUpdateAction;
use crate::board::scene::Scene;
use crate::board::stats::*;
use crate::board::types::{Element, ElementType};
use crate::board::Hooks;
use crate::design::{Button, ButtonSize, Field, FieldSize};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;

/// `.exc-stats { width: 204px }`.
const W: f32 = 204.;
/// `.drag-input-label`'s width (1.5rem) and the field's height (2rem: our small field's).
const LABEL_W: f32 = 24.;

thread_local! {
    /// Each board's fields, made with the panel and dropped when it closes.
    static FIELDS: RefCell<HashMap<(EntityId, StatsProperty), (Entity<TextField>, [Subscription; 2])>> = RefCell::default();
}

/// A label being dragged (`DragInput`'s pointer state): the field, and the
/// elements and app state as they were when it started.
pub(crate) struct StatsDrag { property: StatsProperty, multi: bool, originals: Vec<Element>, map: Scene, app: AppState, steps: DragSteps }

/// `getSelectedElements` without labels (a selected container's label isn't
/// counted).
fn selection(me: &BoardView) -> Vec<&Element> {
    let sel = me.selected_elements();
    sel.iter().filter(|e| !e.container_id().is_some_and(|c| me.app.selected_element_ids.contains(c))).copied().collect()
}

/// What field `p` shows; None: no such field now.
fn shown(me: &BoardView, sel: &[&Element], p: StatsProperty) -> Option<StatsValue> {
    if p == StatsProperty::GridStep { return me.app.grid_mode_enabled.then_some(StatsValue::Num(me.app.grid_step)); }
    match sel {
        [] => None,
        [e] => single_value(e, p, &me.scene, &me.app),
        _ => {
            let targets: Vec<Element> = sel.iter().map(|e| (*e).clone()).collect();
            multi_value(sel, p, &get_atomic_units(&targets, &me.app), &me.scene)
        }
    }
}

fn mixed() -> &'static str { tr("混合", "Mixed") }

/// A change to field `p` now (typed): from the board as it is.
fn change(me: &mut BoardView, p: StatsProperty, c: StatsChange, cx: &mut Context<BoardView>) {
    if p == StatsProperty::GridStep {
        if let Some(g) = next_grid_step(me.app.grid_step, c) { me.app.grid_step = g; me.commit(None, cx); }
        return;
    }
    let (originals, multi) = { let sel = selection(me); (field_elements(&sel, p, &me.scene), sel.len() > 1) };
    let (map, app) = (snapshot(&me.scene), me.app.clone());
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let ctx = BindingCtx { hooks: &hooks, ..BindingCtx::from_app(&app) };
    apply_stats_change(&mut me.scene, &StatsEdit { property: p, multi, originals: &originals, original_map: &map, original_app: &app }, c, &ctx, &*m);
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
}

/// The text in field `p` taken (`handleInputValue`): a number applies, else
/// the field shows the value again once it's left. (An emptied field is
/// left as it was: upstream's blur skips it.)
fn submit(me: &mut BoardView, p: StatsProperty, cx: &mut Context<BoardView>) {
    let Some(f) = FIELDS.with(|m| m.borrow().get(&(cx.entity_id(), p)).map(|(f, _)| f.clone())) else { return };
    let text = f.read(cx).text.clone();
    if text.trim().is_empty() { return; }
    let Some(cur) = shown(me, &selection(me), p) else { return };
    if let Ok(Some(v)) = typed_value(&text, cur.num()) { change(me, p, StatsChange::Typed(v), cx); }
}

/// Field `p`, made the first time the panel shows it: ↩ takes the text and
/// gives the keys back to the board (`app.focusContainer`), Esc puts the
/// value back first, leaving the field takes the text.
fn field(p: StatsProperty, window: &mut Window, cx: &mut Context<BoardView>) -> Entity<TextField> {
    let key = (cx.entity_id(), p);
    if let Some(f) = FIELDS.with(|m| m.borrow().get(&key).map(|(f, _)| f.clone())) { return f; }
    let f = cx.new(|cx| { let mut t = TextField::new("", cx); t.size = 14.; t.line_height = 20.; t.max_len = Some(24); t });
    let sub = cx.subscribe_in(&f, window, move |me, f, ev: &TextFieldEvent, window, cx| match ev {
        TextFieldEvent::Submit => { submit(me, p, cx); me.focus(window, cx); }
        TextFieldEvent::Cancel => {
            let want = shown(me, &selection(me), p).map(|v| v.text(mixed())).unwrap_or_default();
            f.update(cx, |t, cx| t.set_text(&want, cx));
            me.focus(window, cx);
        }
        _ => {}
    });
    let handle = f.read(cx).focus_handle(cx);
    let blur = cx.on_blur(&handle, window, move |me, _, cx| submit(me, p, cx));
    FIELDS.with(|m| m.borrow_mut().insert(key, (f.clone(), [sub, blur])));
    f
}

/// A press on field `p`'s label: the drag starts from the board as it is.
fn start_drag(me: &mut BoardView, p: StatsProperty, at: Point<Pixels>, window: &mut Window, cx: &mut Context<BoardView>) {
    if me.gesture.is_some() { return; }
    // a field being typed in takes its text first (its blur)
    me.focus(window, cx);
    let (originals, multi) = { let sel = selection(me); (field_elements(&sel, p, &me.scene), sel.len() > 1) };
    let mut steps = DragSteps::default();
    steps.moved(f32::from(at.x) as f64, p.sensitivity());
    me.gesture = Some(crate::board::canvas::Gesture::Stats(Box::new(StatsDrag { property: p, multi, originals, map: snapshot(&me.scene), app: me.app.clone(), steps })));
    cx.notify();
}

/// The pointer moved during a label drag: whole units of it change the value.
pub(crate) fn drag(me: &mut BoardView, d: &mut StatsDrag, at: Point<Pixels>, shift: bool, cx: &mut Context<BoardView>) {
    let Some(instant) = d.steps.moved(f32::from(at.x) as f64, d.property.sensitivity()) else { return };
    let c = StatsChange::Drag { accumulated: d.steps.accumulated, instant, by_step: shift };
    if d.property == StatsProperty::GridStep {
        if let Some(g) = next_grid_step(me.app.grid_step, c) { me.app.grid_step = g; }
    } else {
        let m = me.m.clone();
        let hooks = Hooks(&*m);
        let ctx = BindingCtx { hooks: &hooks, ..BindingCtx::from_app(&d.app) };
        apply_stats_change(&mut me.scene, &StatsEdit { property: d.property, multi: d.multi, originals: &d.originals, original_map: &d.map, original_app: &d.app }, c, &ctx, &*m);
    }
    me.commit(None, cx);
}

/// The label let go: a resized frame takes in what it encloses; the drag
/// is one undo step.
pub(crate) fn drag_end(me: &mut BoardView, d: &StatsDrag, cx: &mut Context<BoardView>) {
    finish_stats_drag(&mut me.scene, &StatsEdit { property: d.property, multi: d.multi, originals: &d.originals, original_map: &d.map, original_app: &d.app });
    me.store.schedule_capture();
    me.commit(None, cx);
}

/// `DragInput`: the label (dragged sideways) and the number.
fn drag_input(me: &BoardView, p: StatsProperty, label: &'static str, value: StatsValue, window: &mut Window, cx: &mut Context<BoardView>) -> impl IntoElement {
    let f = field(p, window, cx);
    let focused = f.read(cx).focus_handle(cx).is_focused(window);
    let want = value.text(mixed());
    if !focused && f.read(cx).text != want { f.update(cx, |t, cx| t.set_text(&want, cx)); }
    f.update(cx, |t, _| t.color = design::color::foreground());
    let _ = me;
    let label = div().id(("board-stats-label", p as usize)).relative().children(crate::devtools::anchor_probe(format!("board-stats-label-{p:?}"))).w(px(LABEL_W)).h_full().flex_none().flex().items_center().justify_center()
        .text_color(design::color::muted_foreground()).cursor(CursorStyle::ResizeLeftRight).child(label)
        .on_mouse_down(MouseButton::Left, cx.listener(move |me, ev: &MouseDownEvent, window, cx| { cx.stop_propagation(); start_drag(me, p, ev.position, window, cx) }));
    Field::new(("board-stats-field", p as usize)).relative().children(crate::devtools::anchor_probe(format!("board-stats-field-{p:?}"))).sized(FieldSize::Sm).focused(focused).w_full().pl(px(0.)).child(label).child(div().flex_1().min_w_0().child(f))
}

/// `Collapsible`: its heading opens and closes it (`stats.panels`).
fn section(id: &'static str, title: &'static str, open: bool, bit: u8, cx: &mut Context<BoardView>) -> Stateful<Div> {
    let g = design::geo();
    div().id(id).flex().items_center().justify_between().cursor_pointer().text_size(px(g.text)).font_weight(FontWeight::SEMIBOLD)
        .child(title).child(picture(if open { "collapse-up" } else { "collapse-down" }, 16., design::color::foreground()))
        .on_click(cx.listener(move |me, _, window, cx| me.run(BoardAction::ToggleStatsPanel(bit), window, cx)))
}

/// `StatsRow`: two columns, the second at the right.
fn pair(k: &'static str, v: String) -> Div { div().flex().justify_between().child(k).child(v) }
/// `StatsRow heading`.
fn heading(t: impl Into<SharedString>) -> Div { div().my(px(4.)).flex().justify_center().font_weight(FontWeight::SEMIBOLD).child(t.into()) }

fn type_name(t: ElementType) -> &'static str {
    match t {
        ElementType::Selection => tr("选择", "Selection"),
        ElementType::Rectangle => tr("矩形", "Rectangle"),
        ElementType::StickyNote => tr("便签", "Sticky note"),
        ElementType::Diamond => tr("菱形", "Diamond"),
        ElementType::Ellipse => tr("椭圆", "Ellipse"),
        ElementType::Embeddable => tr("嵌入网页", "Web Embed"),
        ElementType::Iframe => "IFrame",
        ElementType::Image => tr("图片", "Image"),
        ElementType::Frame => tr("画框", "Frame"),
        ElementType::MagicFrame => tr("线框图至代码", "Wireframe to code"),
        ElementType::Text => tr("文字", "Text"),
        ElementType::Line => tr("线条", "Line"),
        ElementType::Arrow => tr("箭头", "Arrow"),
        ElementType::FreeDraw => tr("自由书写", "Freedraw"),
    }
}

/// The panel (`LayerUI`: while `stats.open`, not in zen or view mode, no
/// dialog open); its fields go when it does.
pub(crate) fn render(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let a = me.app_state();
    let id = cx.entity_id();
    if !a.stats.open || a.zen_mode_enabled || a.view_mode_enabled || me.help_open() || pop(cx) == Some(Pop::ClearCanvas) {
        FIELDS.with(|m| m.borrow_mut().retain(|k, _| k.0 != id));
        return None;
    }
    let g = design::geo();
    let sel = selection(me);
    let input = |p: StatsProperty, window: &mut Window, cx: &mut Context<BoardView>| shown(me, &sel, p).map(|v| drag_input(me, p, p.label(), v, window, cx).into_any_element());
    let title = div().flex().items_center().justify_between().mb(px(12.))
        .child(div().text_size(px(g.text + 2.)).font_weight(FontWeight::SEMIBOLD).child(tr("属性", "Properties")))
        .child(Button::ghost("board-stats-close").sized(ButtonSize::Xs).icon("x").on_click(cx.listener(|me, _, window, cx| me.run(BoardAction::ToggleStats, window, cx))));
    // 概况
    let general_open = a.stats.panels & STATS_GENERAL != 0;
    let mut body = div().flex().flex_col().text_size(px(g.text_xs)).child(title).child(section("board-stats-general", tr("概况", "General"), general_open, STATS_GENERAL, cx));
    if general_open {
        let (n, w, h) = scene_stats(&me.scene);
        let mut rows = div().flex().flex_col().gap(px(5.)).child(heading(tr("画布", "Scene")))
            .child(pair(tr("形状", "Shapes"), n.to_string())).child(pair(tr("宽度", "Width"), js_number(w))).child(pair(tr("高度", "Height"), js_number(h)));
        if a.grid_mode_enabled {
            rows = rows.child(heading(tr("网格", "Grid"))).children(shown(me, &sel, StatsProperty::GridStep).map(|v| drag_input(me, StatsProperty::GridStep, tr("网格步长", "Grid step"), v, window, cx)));
        }
        body = body.child(rows);
    }
    // 形状属性
    let elements: Vec<&Element> = sel.clone();
    let together = Selection::new(elements).frame_with_children;
    let mut used = vec![StatsProperty::GridStep];
    if !together && !sel.is_empty() {
        let open = a.stats.panels & STATS_ELEMENT_PROPERTIES != 0;
        body = body.child(div().mt(px(12.)).child(section("board-stats-element", tr("形状属性", "Shape properties"), open, STATS_ELEMENT_PROPERTIES, cx)));
        if open {
            let mut rows = div().flex().flex_col().gap(px(5.));
            if let [e] = sel.as_slice() {
                let cropping = a.cropping_element_id.as_deref() == Some(e.id.as_str()) && e.is_image();
                if cropping {
                    let (uw, uh) = crate::board::crop::get_uncropped_width_and_height(e);
                    rows = rows.child(heading(tr("未裁剪的尺寸", "Uncropped dimension")))
                        .child(pair(tr("宽度", "Width"), js_number((uw * 100.).round() / 100.))).child(pair(tr("高度", "Height"), js_number((uh * 100.).round() / 100.)));
                }
                rows = rows.child(heading(if a.cropping_element_id.is_some() { tr("图片裁剪", "Image cropping") } else { type_name(e.ty()) }));
            } else {
                if crate::board::groups::elements_are_in_same_group(&sel) { rows = rows.child(heading(tr("组", "Group"))); }
                rows = rows.child(pair(tr("形状", "Shapes"), sel.len().to_string()));
            }
            for p in [StatsProperty::X, StatsProperty::Y, StatsProperty::Width, StatsProperty::Height, StatsProperty::Angle, StatsProperty::FontSize] {
                if let Some(el) = input(p, window, cx) { rows = rows.child(el); used.push(p); }
            }
            body = body.child(rows);
        }
    }
    // the fields not shown go (a hidden field keeps no stale text or focus)
    FIELDS.with(|m| m.borrow_mut().retain(|k, _| k.0 != id || used.contains(&k.1)));
    let max_h = f32::from((me.bounds.get().size.height - px(166.)).max(px(120.)));
    Some(div().absolute().right(px(style::PADDING)).top(px(style::TOP_PADDING + design::toolbar::TOOLBAR_H + g.popover_gap))
        .child(panel("board-stats").fit(max_h).inset(12.).w(px(W)).child(div().p(px(12.)).child(body)))
        .into_any_element())
}
