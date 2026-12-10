//! The paste-charts dialog, after Excalidraw `components/PasteChartDialog.tsx`
//! and `PasteChartDialog.scss` @ 3a317b5: spreadsheet data pasted (⌘V, not
//! ⇧⌘V: `route_paste`) offers a picture of each chart it makes (bar, line,
//! radar: the ones `is_spreadsheet_valid_for_chart_type` allows) and of the
//! text as text, a click putting that in at the view's center
//! (`onInsertElements`: `position: "center"`, one undo step); the bucket
//! next to the title deals the series colors anew (`colorSeed`).
//! Looks: a `design::Dialog` (closable, 800 wide) over the board's scrim,
//! the choices 260 wide, at least 190 tall, 10 in, the picture at most 144
//! tall over its name, a border that darkens on hover (upstream's blue: our
//! ring token), focus rings for the keyboard. The pictures are drawn by the
//! board's own painter (`render::paint_card`), in the theme's look.
//! Differs: none of upstream's analytics.

use super::*;
use crate::board::new_element::{ElementOpts, TextOpts, new_text_element};
use crate::board::types::Element;
use crate::design::{Button, ButtonSize, Dialog};
use crate::settings::tr;
use crate::whiteboard::Board;
use fdl_core::board::charts::{CHART_TYPES, ChartType, Spreadsheet, is_spreadsheet_valid_for_chart_type, render_spreadsheet};
use std::sync::Arc;

pub struct Charts { data: Spreadsheet, raw: String, previews: Vec<(Option<ChartType>, Arc<Board>)> }

/// `getChartTypeLabel` (None: the plain text).
fn label(t: Option<ChartType>) -> &'static str {
    match t { Some(ChartType::Bar) => tr("条形图", "Bar chart"), Some(ChartType::Line) => tr("折线图", "Line chart"), Some(ChartType::Radar) => tr("雷达图", "Radar chart"), None => tr("纯文本", "Plain text") }
}

/// `Math.random()` for the colors.
fn seed() -> f64 { crate::board::random::random_integer() as f64 / 2f64.powi(31) }

fn previews(me: &BoardView, data: &Spreadsheet, raw: &str, seed: f64) -> Vec<(Option<ChartType>, Arc<Board>)> {
    let board = |elements: Vec<Element>| Arc::new(Board { elements, files: Default::default(), app: me.app.for_export(), height: 0. });
    let mut v: Vec<(Option<ChartType>, Arc<Board>)> = CHART_TYPES.iter().filter(|&&t| is_spreadsheet_valid_for_chart_type(Some(data), t))
        .filter_map(|&t| render_spreadsheet(&*me.m, t, data, 0., 0., Some(seed)).map(|els| (Some(t), board(els)))).collect();
    if !raw.is_empty() { v.push((None, board(vec![new_text_element(TextOpts { text: raw.into(), ..Default::default() }, ElementOpts::default(), &*me.m)]))); }
    v
}

/// `openDialog: { name: "charts" }`.
pub(crate) fn open(me: &mut BoardView, data: Spreadsheet, raw: String, cx: &mut Context<BoardView>) {
    me.palette = None;
    me.help = false;
    set_pop(None, cx);
    let previews = previews(me, &data, &raw, seed());
    me.charts = Some(Charts { data, raw, previews });
    cx.notify();
}

fn close(me: &mut BoardView, cx: &mut Context<BoardView>) { me.charts = None; cx.notify(); }

/// `handleChartClick` / `handlePlainTextClick`.
fn pick(me: &mut BoardView, i: usize, cx: &mut Context<BoardView>) {
    let Some(c) = me.charts.take() else { return };
    cx.notify();
    let Some((_, b)) = c.previews.get(i) else { return };
    let at = crate::board::run::view_center(me);
    crate::board::run::insert_scene(me, &b.elements, None, at, false, cx);
}

/// The dialog over the board, when open.
pub(crate) fn render(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    let open = me.charts.is_some();
    me.charts_focus.get_or_insert_with(|| design::DialogFocus::new(cx)).sync(open, window, cx);
    let c = me.charts.as_ref()?;
    let g = design::geo();
    let mut list = div().flex().flex_wrap().items_center().justify_center().gap(px(16.));
    for (i, (t, b)) in c.previews.iter().enumerate() {
        let b = b.clone();
        let picture = div().flex_none().h(px(144.)).overflow_hidden().child(canvas(|_, _, _| {}, move |bounds, _, window, cx| crate::board::render::paint_card(&b, bounds, window, cx)).size_full());
        let tile = div().id(("board-chart", i)).relative().w(px(260.)).min_h(px(190.)).p(px(10.)).rounded(px(8.)).border_1().border_color(design::color::border()).cursor_pointer()
            .flex().flex_col().gap(px(10.)).hover(|d| d.border_color(design::color::ring()))
            .children(crate::devtools::anchor_probe(format!("board-chart-{}", match t { Some(t) => t.as_str(), None => "plaintext" })))
            .child(picture)
            .child(div().text_center().text_size(px(g.text)).line_height(px(g.text)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(label(*t)))
            .on_click(cx.listener(move |me, _, _, cx| pick(me, i, cx)));
        list = list.child(design::focus::control(tile, 8., true, false, window, cx));
    }
    // `PasteChartDialog__reshuffleBtn`, left of the ✕
    let reshuffle = Button::ghost("board-charts-reshuffle").sized(ButtonSize::Sm).icon("excalidraw/bucket-fill").absolute().top(px(16.)).right(px(52.))
        .on_click(cx.listener(|me, _, _, cx| {
            let Some(c) = me.charts.take() else { return };
            let previews = previews(me, &c.data, &c.raw, seed());
            me.charts = Some(Charts { previews, ..c });
            cx.notify();
        }));
    let board = cx.entity().downgrade();
    let scope = me.charts_focus.as_ref().unwrap();
    let dialog = Dialog::new("board-charts").title(tr("粘贴图表", "Paste charts")).w(px(800.)).max_w_full().max_h_full()
        .keys(scope, move |_, cx| { let _ = board.update(cx, close); }, None::<fn(&mut Window, &mut App)>)
        .closable(cx.listener(|me, _, _, cx| close(me, cx)))
        .child(div().id("board-charts-list").min_h_0().overflow_y_scroll().child(list)).child(reshuffle);
    Some(super::help::modal("board-charts", dialog, true, close, cx).into_any_element())
}

/// For `board-state`: the dialog and its choices.
#[cfg(feature = "devtools")]
pub(crate) fn state(me: &BoardView) -> String {
    match &me.charts {
        None => "charts=-".into(),
        Some(c) => format!("charts=[{}]", c.previews.iter().map(|(t, _)| t.map(|t| t.as_str()).unwrap_or("plaintext")).collect::<Vec<_>>().join(",")),
    }
}
