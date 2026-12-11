//! Pasted spreadsheets as charts. Port of Excalidraw
//! `packages/excalidraw/charts/*.ts` (`charts.parse`, `charts.helpers`,
//! `charts.bar`, `charts.line`, `charts.radar`, `charts.constants`,
//! `index.ts` `renderSpreadsheet`) @ 3a317b5: TSV / CSV / semicolon text
//! read into a title, labels and number series, and drawn as a bar, line or
//! radar chart of plain elements (no groups, as upstream) with `x`/`y` the
//! bottom left of the plot.
//!
//! Text is measured with a `Measure`; upstream's dev-only debug rectangle
//! (`isDevEnv()`) is never drawn. `toLocaleString` is the en-US format.

use super::consts::*;
use super::math::Point;
use super::new_element::*;
use super::random::random_integer;
use super::text_measure::{Font, Measure, get_approx_min_line_width, get_line_height, measure_text, Metrics};
use super::text_wrapping::wrap_text;
use super::types::*;

// ---------------------------------------------------------------------------
// charts.types / charts.constants
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct SpreadsheetSeries { pub title: Option<String>, pub values: Vec<f64> }

#[derive(Clone, Debug, PartialEq)]
pub struct Spreadsheet { pub title: Option<String>, pub labels: Option<Vec<String>>, pub series: Vec<SpreadsheetSeries> }

/// `ChartType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChartType { Bar, Line, Radar }
impl ChartType {
    pub fn as_str(self) -> &'static str { match self { ChartType::Bar => "bar", ChartType::Line => "line", ChartType::Radar => "radar" } }
}
/// The dialog's order (`PasteChartDialog`).
pub const CHART_TYPES: [ChartType; 3] = [ChartType::Bar, ChartType::Line, ChartType::Radar];

const CARTESIAN_BASE_SLOT_WIDTH: f64 = 44.;
const CARTESIAN_BAR_SLOT_EXTRA_PER_SERIES: f64 = 22.;
const CARTESIAN_BAR_SLOT_EXTRA_MAX: f64 = 66.;
const CARTESIAN_LINE_SLOT_WIDTH: f64 = 48.;
const CARTESIAN_GAP: f64 = 14.;
const CARTESIAN_BAR_HEIGHT: f64 = 304.;
const CARTESIAN_LINE_HEIGHT: f64 = 320.;
const CARTESIAN_LABEL_ROTATION: f64 = 5.87;
const CARTESIAN_LABEL_MIN_WIDTH: f64 = 28.;
const CARTESIAN_LABEL_SLOT_PADDING: f64 = 4.;
const CARTESIAN_LABEL_AXIS_CLEARANCE: f64 = 2.;
const CARTESIAN_LABEL_MAX_WIDTH_BUFFER: f64 = 10.;
const CARTESIAN_LABEL_ROTATED_WIDTH_BUFFER: f64 = 10.;
const CARTESIAN_LABEL_OVERFLOW_PREFERENCE_BUFFER: f64 = 8.;
const BAR_GAP: f64 = 12.;
const BAR_HEIGHT: f64 = 256.;
const GRID_OPACITY: f64 = 10.;
const RADAR_LABEL_OFFSET: f64 = BAR_GAP * 2.;
const RADAR_PADDING: f64 = BAR_GAP * 2.;
const RADAR_SINGLE_SERIES_LOG_SCALE_THRESHOLD: f64 = 100.;
const RADAR_AXIS_LABEL_MAX_WIDTH: f64 = 140.;
const RADAR_AXIS_LABEL_ALIGNMENT_THRESHOLD: f64 = 0.35;
const RADAR_AXIS_LABEL_CLEARANCE: f64 = BAR_GAP / 2.;
const RADAR_LEGEND_SWATCH_SIZE: f64 = 20.;
const RADAR_LEGEND_ITEM_GAP: f64 = BAR_GAP * 2.;
const RADAR_LEGEND_TEXT_GAP: f64 = BAR_GAP;

/// `COLOR_PALETTE.black`.
const BLACK: &str = "#1e1e1e";
/// `getAllColorsSpecificShade(DEFAULT_CHART_COLOR_INDEX)`: shade 4 of cyan,
/// blue, violet, grape, pink, green, teal, yellow, orange, red.
pub const BG_COLORS: [&str; 10] = ["#0c8599", "#1971c2", "#6741d9", "#9c36b5", "#c2255c", "#2f9e44", "#099268", "#f08c00", "#e8590c", "#e03131"];

/// `commonProps` over the defaults (`hachure`, black, roughness 1, no
/// roundness, solid 1px).
fn common(x: f64, y: f64, background: &str) -> ElementOpts {
    ElementOpts { x, y, background_color: background.into(), fill_style: FillStyle::Hachure, opacity: 100., roughness: 1., stroke_color: BLACK.into(),
        roundness: None, stroke_style: StrokeStyle::Solid, stroke_width: 1., locked: false, ..Default::default() }
}

/// `newTextElement` with `commonProps` (Excalifont 20, middle).
struct Txt { text: String, original: Option<String>, size: f64, family: u32, align: TextAlign, valign: VerticalAlign, line_height: Option<f64>, auto_resize: Option<bool> }
impl Txt {
    fn new(text: impl Into<String>) -> Txt { Txt { text: text.into(), original: None, size: DEFAULT_FONT_SIZE, family: DEFAULT_FONT_FAMILY, align: TextAlign::Left, valign: VerticalAlign::Middle, line_height: None, auto_resize: None } }
    fn make(self, o: ElementOpts, m: &dyn Measure) -> Element {
        new_text_element(TextOpts { text: self.text, original_text: self.original, font_size: Some(self.size), font_family: Some(self.family), text_align: Some(self.align),
            vertical_align: Some(self.valign), container_id: None, line_height: self.line_height, auto_resize: self.auto_resize, label_position: None, base_font_size: None }, o, m)
    }
}

#[derive(Clone, Copy, Debug)]
struct Layout { slot_width: f64, gap: f64, chart_height: f64, x_label_max_width: f64 }

// ---------------------------------------------------------------------------
// charts.parse
// ---------------------------------------------------------------------------

/// JS `parseFloat` over `[-+]?[\d.]*`: the longest number prefix, NaN if none.
fn parse_float(s: &str) -> f64 {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[-+]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)").unwrap());
    RE.find(s).and_then(|m| m.as_str().parse().ok()).unwrap_or(f64::NAN)
}

/// `tryParseNumber`: `$1`, `-$1`, `10,301`, `50%`; None if not a number (a
/// bare `.` parses to NaN, as upstream's `parseFloat`).
pub fn try_parse_number(s: &str) -> Option<f64> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^([-+]?)[$\x{20AC}\x{00A3}\x{00A5}\x{20A9}]?([-+]?)([0-9.,]+)%?$").unwrap());
    let c = RE.captures(s)?;
    let sign = if !c[1].is_empty() { &c[1] } else { &c[2] };
    Some(parse_float(&format!("{sign}{}", &c[3]).replace(',', "")))
}

fn is_numeric_column(lines: &[Vec<String>], col: usize) -> bool { lines.iter().skip(1).all(|l| try_parse_number(cell(l, col)).is_some()) }
fn cell(row: &[String], i: usize) -> &str { row.get(i).map_or("", String::as_str) }
fn num(row: &[String], i: usize) -> f64 { try_parse_number(cell(row, i)).unwrap_or(f64::NAN) }
/// JS `s.trim() || null`.
fn trimmed(s: &str) -> Option<String> { let t = s.trim(); (!t.is_empty()).then(|| t.to_string()) }

/// `tryParseCells`: a header row when no cell of it is a number; more value
/// columns than rows is "wide" data, read a series per row.
pub fn try_parse_cells(cells: &[Vec<String>]) -> Result<Spreadsheet, &'static str> {
    let num_cols = cells[0].len();
    if num_cols > 2 {
        let has_header = cells[0].iter().all(|c| try_parse_number(c).is_none());
        let rows = if has_header { &cells[1..] } else { cells };
        if rows.is_empty() { return Err("No data rows"); }
        if rows.iter().any(|r| r.iter().skip(1).any(|v| try_parse_number(v).is_none())) { return Err("Value is not numeric"); }
        if num_cols - 1 > rows.len() {
            let labels = has_header.then(|| cells[0][1..].iter().map(|h| h.trim().to_string()).collect());
            let series: Vec<SpreadsheetSeries> = rows.iter().map(|r| SpreadsheetSeries { title: trimmed(cell(r, 0)), values: (1..r.len()).map(|i| num(r, i)).collect() }).collect();
            let title = if series.len() == 1 { series[0].title.clone() } else if has_header { trimmed(&cells[0][0]) } else { None };
            return Ok(Spreadsheet { title, labels, series });
        }
        let series = cells[0][1..].iter().enumerate().map(|(i, t)| {
            let col = i + 1;
            let fallback = format!("Series {col}");
            SpreadsheetSeries { title: Some(if has_header { trimmed(t).unwrap_or(fallback) } else { fallback }), values: rows.iter().map(|r| num(r, col)).collect() }
        }).collect();
        return Ok(Spreadsheet { title: if has_header { trimmed(&cells[0][0]) } else { None }, labels: Some(rows.iter().map(|r| cell(r, 0).to_string()).collect()), series });
    }
    if num_cols == 1 {
        if !is_numeric_column(cells, 0) { return Err("Value is not numeric"); }
        let has_header = try_parse_number(&cells[0][0]).is_none();
        let title = has_header.then(|| cells[0][0].clone());
        let values: Vec<f64> = (if has_header { &cells[1..] } else { cells }).iter().map(|l| num(l, 0)).collect();
        if values.len() < 2 { return Err("Less than two rows"); }
        return Ok(Spreadsheet { title: title.clone(), labels: None, series: vec![SpreadsheetSeries { title, values }] });
    }
    let has_header = try_parse_number(cell(&cells[0], 1)).is_none();
    let rows = if has_header { &cells[1..] } else { cells };
    if rows.len() < 2 { return Err("Less than 2 rows"); }
    if rows.iter().any(|r| try_parse_number(cell(r, 1)).is_none()) { return Err("Value is not numeric"); }
    let title = has_header.then(|| cell(&cells[0], 1).to_string());
    Ok(Spreadsheet { title: title.clone(), labels: Some(rows.iter().map(|r| cell(r, 0).to_string()).collect()), series: vec![SpreadsheetSeries { title, values: rows.iter().map(|r| num(r, 1)).collect() }] })
}

/// `tryParseSpreadsheet`: tab, comma or semicolon separated, whichever gives
/// every row the same number of (most) columns.
pub fn try_parse_spreadsheet(text: &str) -> Result<Spreadsheet, &'static str> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let parse = |d: char| -> Vec<Vec<String>> {
        text.split('\n').filter(|l| !l.trim().is_empty()).map(|l| l.split(d).map(|c| c.trim().to_string()).collect()).collect()
    };
    let candidates: Vec<(Vec<Vec<String>>, usize, bool)> = ['\t', ',', ';'].into_iter().map(|d| {
        let p = parse(d);
        let n = p.first().map_or(0, Vec::len);
        let consistent = !p.is_empty() && p.iter().all(|l| l.len() == n);
        (p, n, consistent)
    }).collect();
    let best = candidates.iter().find(|c| c.2 && c.1 > 1).or_else(|| candidates.iter().find(|c| c.2)).unwrap_or(&candidates[0]);
    let lines = &best.0;
    if lines.is_empty() { return Err("No values"); }
    let n = lines[0].len();
    if !lines.iter().all(|l| l.len() == n) { return Err("All rows don't have same number of columns"); }
    try_parse_cells(lines)
}

// ---------------------------------------------------------------------------
// charts.helpers
// ---------------------------------------------------------------------------

fn dimension_count(s: &Spreadsheet) -> usize { s.labels.as_ref().map(Vec::len).or_else(|| s.series.first().map(|s| s.values.len())).unwrap_or(0) }

/// `isSpreadsheetValidForChartType`: two values at least, three for radar.
pub fn is_spreadsheet_valid_for_chart_type(s: Option<&Spreadsheet>, ty: ChartType) -> bool {
    let Some(s) = s else { return false };
    let n = dimension_count(s);
    if n < 2 { return false; }
    if ty == ChartType::Radar { return n >= 3; }
    true
}

fn series_aware_slot_width(base: f64, n: usize) -> f64 {
    base + if n <= 1 { 0. } else { CARTESIAN_BAR_SLOT_EXTRA_MAX.min((n - 1) as f64 * CARTESIAN_BAR_SLOT_EXTRA_PER_SERIES) }
}

fn cartesian_layout(line: bool, n: usize) -> Layout {
    let (base, h) = if line { (CARTESIAN_LINE_SLOT_WIDTH, CARTESIAN_LINE_HEIGHT) } else { (CARTESIAN_BASE_SLOT_WIDTH, CARTESIAN_BAR_HEIGHT) };
    let slot = series_aware_slot_width(base, n);
    Layout { slot_width: slot, gap: CARTESIAN_GAP, chart_height: h, x_label_max_width: slot + CARTESIAN_GAP * 3. + CARTESIAN_LABEL_MAX_WIDTH_BUFFER }
}

fn chart_dimensions(s: &Spreadsheet, l: &Layout) -> (f64, f64) {
    ((l.slot_width + l.gap) * s.series[0].values.len() as f64 + l.gap, l.chart_height + l.gap * 2.)
}

fn radar_dimensions() -> (f64, f64) { (BAR_HEIGHT + RADAR_PADDING * 2., BAR_HEIGHT + RADAR_PADDING * 2.) }

fn circular_distance(a: usize, b: usize, n: usize) -> usize { let d = a.abs_diff(b); d.min(n - d) }

/// `getSeriesColors`: from the offset on, each next color the farthest
/// (around the palette) from those taken.
pub fn get_series_colors(count: usize, offset: i64) -> Vec<&'static str> {
    if count == 0 { return vec![]; }
    let n = BG_COLORS.len();
    let start = offset.rem_euclid(n as i64) as usize;
    let mut picked = vec![start];
    let mut avail: Vec<usize> = (0..n).filter(|&i| i != start).collect();
    while picked.len() < count.min(n) {
        let (mut best, mut best_min, mut best_avg) = (usize::MAX, -1., -1.);
        for &c in &avail {
            let d: Vec<f64> = picked.iter().map(|&p| circular_distance(c, p, n) as f64).collect();
            let min = d.iter().cloned().fold(f64::INFINITY, f64::min);
            let avg = d.iter().sum::<f64>() / d.len() as f64;
            if min > best_min || (min == best_min && avg > best_avg) { (best, best_min, best_avg) = (c, min, avg); }
        }
        picked.push(best);
        avail.retain(|&i| i != best);
    }
    (0..count).map(|i| BG_COLORS[picked[i % picked.len()]]).collect()
}

/// `getColorOffset`: from the seed's digits (`toString`), else at random.
pub fn get_color_offset(seed: Option<f64>) -> i64 {
    let n = BG_COLORS.len() as i64;
    let Some(seed) = seed.filter(|s| s.is_finite()) else { return random_integer().rem_euclid(n) };
    let mut hash: i32 = 0;
    for u in super::json::js_number(seed).encode_utf16() { hash = hash.wrapping_mul(31).wrapping_add(u as i32); }
    (hash as i64).abs() % n
}

fn background_color(offset: i64) -> &'static str { BG_COLORS[offset as usize] }

fn font(size: f64, family: u32) -> Font { Font::new(size, family) }
fn measure(m: &dyn Measure, t: &str, f: Font) -> Metrics { measure_text(m, t, f, get_line_height(f.family)) }

/// `getRadarDisplayText`: wrapped to `max` when it has spaces.
fn radar_display_text(m: &dyn Measure, text: &str, f: Font, max: f64) -> String {
    if text.trim().chars().any(char::is_whitespace) { wrap_text(m, text, f, max) } else { text.to_string() }
}

/// `createRadarAxisLabels`: each label past its spoke's end, aligned by
/// which way the spoke points.
fn radar_axis_labels(m: &dyn Measure, labels: &[String], angles: &[f64], cx: f64, cy: f64, radius: f64, bg: &str) -> (Vec<Element>, f64, f64) {
    let f = font(FONT_SIZES[0], font_family::EXCALIFONT);
    let lh = get_line_height(f.family);
    let base = RADAR_AXIS_LABEL_MAX_WIDTH.min(radius * if labels.len() > 8 { 0.56 } else { 0.72 });
    let min = get_approx_min_line_width(m, f, lh);
    let els: Vec<Element> = labels.iter().enumerate().map(|(i, label)| {
        let a = angles[i];
        let longest = label.split_whitespace().map(|w| measure_text(m, w, f, lh).width).fold(0., f64::max);
        let shown = radar_display_text(m, label, f, min.max(base).max(longest));
        let mt = measure_text(m, &shown, f, lh);
        let (cos, sin) = (a.cos(), a.sin());
        let align = if cos > RADAR_AXIS_LABEL_ALIGNMENT_THRESHOLD { TextAlign::Left } else if cos < -RADAR_AXIS_LABEL_ALIGNMENT_THRESHOLD { TextAlign::Right } else { TextAlign::Center };
        let cx_ext = if align == TextAlign::Center { mt.width / 2. } else { 0. };
        let proj = cos.abs() * cx_ext + sin.abs() * (mt.height / 2.);
        let off = RADAR_LABEL_OFFSET + proj + RADAR_AXIS_LABEL_CLEARANCE;
        let (ax, ay) = (cx + cos * (radius + off), cy + sin * (radius + off));
        let nudge = if sin > RADAR_AXIS_LABEL_ALIGNMENT_THRESHOLD { BAR_GAP / 3. } else if sin < -RADAR_AXIS_LABEL_ALIGNMENT_THRESHOLD { -BAR_GAP / 3. } else { 0. };
        Txt { original: Some(label.clone()), size: f.size, family: f.family, align, line_height: Some(lh), ..Txt::new(shown) }.make(common(ax, ay + nudge, bg), m)
    }).collect();
    let top = els.iter().map(|e| e.y).fold(f64::INFINITY, f64::min);
    let bottom = els.iter().map(|e| e.y + e.height).fold(f64::NEG_INFINITY, f64::max);
    (els, top, bottom)
}

/// `createSeriesLegend`: with several series, a pill below the chart of a
/// swatch and the title per series.
fn series_legend(m: &dyn Measure, series: &[SpreadsheetSeries], colors: &[&str], cx: f64, min_top: f64, fallback_y: f64, _bg: &str) -> Vec<Element> {
    if series.len() <= 1 { return vec![]; }
    let f = font(FONT_SIZES[2], font_family::LILITA_ONE);
    let lh = get_line_height(f.family);
    let items: Vec<(String, String, &str, f64, f64)> = series.iter().enumerate().map(|(i, s)| {
        let label = s.title.as_deref().and_then(trimmed).unwrap_or_else(|| format!("Series {}", i + 1));
        let shown = radar_display_text(m, &label, f, BAR_HEIGHT);
        let mt = measure_text(m, &shown, f, lh);
        (label, shown, colors[i], RADAR_LEGEND_SWATCH_SIZE + RADAR_LEGEND_TEXT_GAP + mt.width, mt.height)
    }).collect();
    let half = items.iter().map(|i| i.4 / 2.).fold(RADAR_LEGEND_SWATCH_SIZE / 2., f64::max);
    let y = fallback_y.max(min_top + half + RADAR_LABEL_OFFSET);
    let (pad_x, pad_y) = (RADAR_LEGEND_ITEM_GAP, RADAR_LEGEND_SWATCH_SIZE * 0.6);
    let total = items.iter().map(|i| i.3).sum::<f64>() + RADAR_LEGEND_ITEM_GAP * (items.len() as f64 - 1.).max(0.);
    let (pw, ph) = (total + pad_x * 2., half * 2. + pad_y * 2.);
    let round = Some(Roundness { kind: roundness::PROPORTIONAL_RADIUS, value: None });
    let mut out = vec![new_element(ElementType::Rectangle, ElementOpts { fill_style: FillStyle::Solid, stroke_color: BLACK.into(), width: pw, height: ph,
        roughness: ROUGHNESS_ARCHITECT, roundness: round, ..common(cx - pw / 2., y - ph / 2., "transparent") })];
    let mut x = cx - total / 2.;
    for (label, shown, color, w, _) in items {
        out.push(new_element(ElementType::Rectangle, ElementOpts { width: RADAR_LEGEND_SWATCH_SIZE, height: RADAR_LEGEND_SWATCH_SIZE, fill_style: FillStyle::Solid,
            stroke_color: color.into(), roughness: ROUGHNESS_ARCHITECT, roundness: round, ..common(x, y - RADAR_LEGEND_SWATCH_SIZE / 2., color) }));
        // (commonProps' background: upstream spreads them after none)
        out.push(Txt { original: Some(label), size: f.size, family: f.family, align: TextAlign::Left, line_height: Some(lh), auto_resize: Some(false), ..Txt::new(shown) }
            .make(common(x + RADAR_LEGEND_SWATCH_SIZE + RADAR_LEGEND_TEXT_GAP, y, DEFAULT_BACKGROUND_COLOR), m));
        x += w + RADAR_LEGEND_ITEM_GAP;
    }
    out
}

fn ellipsify(m: &dyn Measure, text: &str, max: f64, f: Font) -> String {
    if measure(m, text, f).width <= max { return text.into(); }
    let u: Vec<char> = text.chars().collect();
    let mut end = u.len();
    while end > 1 {
        let c = format!("{}...", u[..end].iter().collect::<String>());
        if measure(m, &c, f).width <= max { return c; }
        end -= 1;
    }
    u.first().map_or(text.into(), |c| format!("{c}..."))
}

/// `wrapOrEllipsifyTextToWidth`: (wrapped, text).
fn wrap_or_ellipsify(m: &dyn Measure, text: &str, max: f64, f: Font) -> (bool, String) {
    if measure(m, text, f).width <= max { return (false, text.into()); }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() > 1 && !words.iter().any(|w| measure(m, w, f).width > max) && max >= get_approx_min_line_width(m, f, get_line_height(f.family)) {
        return (true, wrap_text(m, text, f, max));
    }
    (false, ellipsify(m, text, max, f))
}

fn rotated_box(w: f64, h: f64, a: f64) -> (f64, f64) { let (c, s) = (a.cos().abs(), a.sin().abs()); (w * c + h * s, w * s + h * c) }

#[derive(Clone)]
struct LabelSpec { text: String, wrapped: bool, metrics: Metrics, rotated_h: f64 }

fn label_rank(s: &LabelSpec) -> (bool, usize, usize) {
    (s.text.contains("..."), s.text.replace("...", "").replace('\n', "").encode_utf16().count(), s.text.split('\n').count())
}
fn prefer(c: &LabelSpec, cur: &LabelSpec) -> bool {
    let (a, b) = (label_rank(c), label_rank(cur));
    if a.0 != b.0 { return !a.0; }
    if a.1 != b.1 { return a.1 > b.1; }
    if a.2 != b.2 { return a.2 < b.2; }
    c.rotated_h < cur.rotated_h
}

/// `getCartesianAxisLabelSpec`: the widest-first width (4 at a time) whose
/// wrapped or shortened label fits its slot turned; else the least overflow,
/// unshortened if nearly as good.
fn axis_label_spec(m: &dyn Measure, label: &str, max_label: f64, max_rot: f64, f: Font) -> LabelSpec {
    let lh = get_line_height(f.family);
    let min = CARTESIAN_LABEL_MIN_WIDTH.max(get_approx_min_line_width(m, f, lh).ceil());
    let max = min.max(max_label.floor());
    let mut widths = vec![];
    let mut w = max;
    while w >= min { widths.push(w); w -= 4.; }
    if widths.last() != Some(&min) { widths.push(min); }
    let (mut fit, mut any, mut plain): (Option<LabelSpec>, Option<(f64, LabelSpec)>, Option<(f64, LabelSpec)>) = (None, None, None);
    for w in widths {
        let (wrapped, text) = wrap_or_ellipsify(m, label, w, f);
        let metrics = measure_text(m, &text, f, lh);
        let (rw, rh) = rotated_box(metrics.width, metrics.height, CARTESIAN_LABEL_ROTATION);
        let s = LabelSpec { text, wrapped, metrics, rotated_h: rh };
        let over = rw - max_rot;
        if over <= 0. {
            if fit.as_ref().is_none_or(|b| prefer(&s, b)) { fit = Some(s); }
            continue;
        }
        if any.as_ref().is_none_or(|(o, b)| over < *o || (over == *o && prefer(&s, b))) { any = Some((over, s.clone())); }
        if !s.text.contains("...") && plain.as_ref().is_none_or(|(o, b)| over < *o || (over == *o && prefer(&s, b))) { plain = Some((over, s)); }
    }
    if let Some(f) = fit { return f; }
    if let (Some(p), Some(a)) = (&plain, &any) && p.0 <= a.0 + CARTESIAN_LABEL_OVERFLOW_PREFERENCE_BUFFER { return p.1.clone(); }
    any.unwrap().1
}

/// `getRotatedTextElementBottom`.
fn rotated_text_bottom(e: &Element) -> f64 {
    if !e.is_text() { return e.y + e.height; }
    e.y + e.height / 2. + rotated_box(e.width, e.height, e.angle).1 / 2.
}

/// `chartXLabels`: under each slot, turned a little.
fn x_labels(m: &dyn Measure, s: &Spreadsheet, x: f64, y: f64, bg: &str, l: &Layout) -> Vec<Element> {
    let f = font(FONT_SIZES[0], DEFAULT_FONT_FAMILY);
    let lh = get_line_height(f.family);
    let max_rot = (l.slot_width + l.gap - CARTESIAN_LABEL_SLOT_PADDING * 2. + CARTESIAN_LABEL_ROTATED_WIDTH_BUFFER).max(1.);
    s.labels.iter().flatten().enumerate().map(|(i, label)| {
        let spec = axis_label_spec(m, label, l.x_label_max_width, max_rot, f);
        let cx = x + i as f64 * (l.slot_width + l.gap) + l.gap + l.slot_width / 2.;
        let ly = y + CARTESIAN_LABEL_AXIS_CLEARANCE + (spec.rotated_h - spec.metrics.height) / 2.;
        let original = if spec.wrapped { label.clone() } else { spec.text.clone() };
        Txt { original: Some(original), size: f.size, align: TextAlign::Center, valign: VerticalAlign::Top, line_height: Some(lh), auto_resize: Some(!spec.wrapped), ..Txt::new(spec.text) }
            .make(ElementOpts { angle: CARTESIAN_LABEL_ROTATION, ..common(cx, ly, bg) }, m)
    }).collect()
}

/// `Number.prototype.toLocaleString()` in en-US: grouped, up to 3 decimals.
pub fn to_locale_string(v: f64) -> String {
    if !v.is_finite() { return if v.is_nan() { "NaN".into() } else if v > 0. { "∞".into() } else { "-∞".into() }; }
    let s = format!("{:.3}", v.abs());
    let (int, frac) = s.split_once('.').unwrap();
    let frac = frac.trim_end_matches('0');
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 { g.push(','); }
        g.push(c);
    }
    let neg = v < 0. && (int != "0" || !frac.is_empty());
    format!("{}{g}{}{frac}", if neg { "-" } else { "" }, if frac.is_empty() { "" } else { "." })
}

/// `chartYLabels`: 0 and the maximum, right of the axis' left.
fn y_labels(m: &dyn Measure, x: f64, y: f64, bg: &str, l: &Layout, max: f64) -> Vec<Element> {
    let min = Txt { align: TextAlign::Right, ..Txt::new("0") }.make(common(x - l.gap, y - l.gap, bg), m);
    let h = min.height;
    vec![min, Txt { align: TextAlign::Right, ..Txt::new(to_locale_string(max)) }.make(common(x - l.gap, y - l.chart_height - h / 2., bg), m)]
}

fn line(o: ElementOpts, pts: Vec<Point>) -> Element { new_linear_element(o, pts, None) }

/// `chartLines`: the x and y axes and the dotted line at the maximum.
fn chart_lines(s: &Spreadsheet, x: f64, y: f64, bg: &str, l: &Layout) -> Vec<Element> {
    let (w, h) = chart_dimensions(s, l);
    vec![
        line(ElementOpts { width: w, ..common(x, y, bg) }, vec![[0., 0.], [w, 0.]]),
        line(ElementOpts { height: h, ..common(x, y, bg) }, vec![[0., 0.], [0., -h]]),
        line(ElementOpts { stroke_style: StrokeStyle::Dotted, width: w, opacity: GRID_OPACITY, ..common(x, y - l.chart_height - l.gap, bg) }, vec![[0., 0.], [w, 0.]]),
    ]
}

/// `chartBaseElements`: the title, the axes' labels, the axes.
fn base_elements(m: &dyn Measure, s: &Spreadsheet, x: f64, y: f64, bg: &str, l: &Layout, max: f64) -> Vec<Element> {
    let (w, _) = chart_dimensions(s, l);
    let mut out = vec![];
    if let Some(t) = s.title.as_deref().filter(|t| !t.is_empty()) {
        out.push(Txt { size: FONT_SIZES[3], family: font_family::LILITA_ONE, align: TextAlign::Center, ..Txt::new(t) }
            .make(common(x + w / 2., y - l.chart_height - l.gap * 2. - DEFAULT_FONT_SIZE, bg), m));
    }
    out.extend(x_labels(m, s, x, y, bg, l));
    out.extend(y_labels(m, x, y, bg, l, max));
    out.extend(chart_lines(s, x, y, bg, l));
    out
}

/// The legend under a cartesian chart, below its labels.
fn cartesian_legend(m: &dyn Measure, s: &Spreadsheet, x: f64, y: f64, bg: &str, l: &Layout, colors: &[&str]) -> Vec<Element> {
    let labels = x_labels(m, s, x, y, bg, l);
    let bottom = labels.iter().map(rotated_text_bottom).fold(y + l.gap / 2., f64::max);
    let (w, _) = chart_dimensions(s, l);
    series_legend(m, &s.series, colors, x + w / 2., bottom, y + l.gap * 5., bg)
}

// ---------------------------------------------------------------------------
// charts.bar / charts.line / charts.radar
// ---------------------------------------------------------------------------

/// `renderBarChart`: a bar per value (one hachured color), or clusters of
/// solid bars, a color per series.
pub fn render_bar_chart(m: &dyn Measure, s: &Spreadsheet, x: f64, y: f64, seed: Option<f64>) -> Vec<Element> {
    let series = &s.series;
    let n = series.len();
    let l = cartesian_layout(false, n);
    let max = series.iter().flat_map(|s| s.values.iter().map(|v| v.max(0.))).fold(1., f64::max);
    let off = get_color_offset(seed);
    let bg = background_color(off);
    let colors = get_series_colors(n, off);
    let gap = if n > 1 { (l.gap / (n as f64 + 1.)).floor().max(1.) } else { 0. };
    let bw = if n > 1 { ((l.slot_width - gap * (n as f64 - 1.)) / n as f64).max(2.) } else { l.slot_width };
    let cluster = n as f64 * bw + gap * (n as f64 - 1.);
    let coff = (l.slot_width - cluster) / 2.;
    let mut bars = vec![];
    for ci in 0..series[0].values.len() {
        for (si, sd) in series.iter().enumerate() {
            let v = sd.values.get(ci).copied().unwrap_or(0.).max(0.);
            let h = v / max * l.chart_height;
            let color = if n > 1 { colors[si] } else { bg };
            bars.push(new_element(ElementType::Rectangle, ElementOpts {
                fill_style: if n > 1 { FillStyle::Solid } else { FillStyle::Hachure }, stroke_color: if n > 1 { color.into() } else { BLACK.into() }, width: bw, height: h,
                ..common(x + ci as f64 * (l.slot_width + l.gap) + l.gap + coff + si as f64 * (bw + gap), y - h - l.gap, color)
            }));
        }
    }
    let mut out = base_elements(m, s, x, y, bg, &l, max);
    out.extend(bars);
    out.extend(cartesian_legend(m, s, x, y, bg, &l, &colors));
    out
}

/// `renderLineChart`: a line per series, a dot per value, dotted guides
/// down from the highest value of each slot.
pub fn render_line_chart(m: &dyn Measure, s: &Spreadsheet, x: f64, y: f64, seed: Option<f64>) -> Vec<Element> {
    let series = &s.series;
    let l = cartesian_layout(true, series.len());
    let max = series.iter().flat_map(|s| s.values.iter().copied()).fold(1., f64::max);
    let off = get_color_offset(seed);
    let bg = background_color(off);
    let colors = get_series_colors(series.len(), off);
    let lines: Vec<Element> = series.iter().enumerate().map(|(si, sd)| {
        let pts: Vec<Point> = sd.values.iter().enumerate().map(|(i, v)| [i as f64 * (l.slot_width + l.gap), -(v / max) * l.chart_height]).collect();
        let (minx, maxx) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[0]), b.max(p[0])));
        let (miny, maxy) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[1]), b.max(p[1])));
        line(ElementOpts { height: maxy - miny, width: maxx - minx, stroke_color: colors[si].into(), stroke_width: 2., ..common(x + l.gap + l.slot_width / 2., y - l.gap, "transparent") }, pts)
    }).collect();
    let dots: Vec<Element> = series.iter().enumerate().flat_map(|(si, sd)| sd.values.iter().enumerate().map(move |(i, v)| (si, i, *v))).map(|(si, i, v)| {
        let cx = i as f64 * (l.slot_width + l.gap) + l.gap / 2.;
        let cy = -(v / max) * l.chart_height + l.gap / 2.;
        new_element(ElementType::Ellipse, ElementOpts { fill_style: FillStyle::Solid, stroke_color: colors[si].into(), stroke_width: 2., width: l.gap, height: l.gap,
            ..common(x + cx + l.slot_width / 2., y + cy - l.gap * 2., colors[si]) })
    }).collect();
    let guides: Vec<Element> = (0..series[0].values.len()).map(|i| {
        let v = series.iter().map(|s| s.values.get(i).copied().unwrap_or(0.)).fold(0., f64::max);
        let cx = i as f64 * (l.slot_width + l.gap) + l.gap / 2.;
        let cy = v / max * l.chart_height + l.gap / 2. + l.gap;
        line(ElementOpts { height: cy, stroke_style: StrokeStyle::Dotted, opacity: GRID_OPACITY, ..common(x + cx + l.slot_width / 2. + l.gap / 2., y - cy, bg) }, vec![[0., 0.], [0., cy]])
    }).collect();
    let mut out = base_elements(m, s, x, y, bg, &l, max);
    out.extend(lines);
    out.extend(guides);
    out.extend(dots);
    out.extend(cartesian_legend(m, s, x, y, bg, &l, &colors));
    out
}

/// `getRadarValueScale`'s `normalize`: one series spanning 100× or more is
/// drawn on a log scale.
fn radar_normalize(series: &[SpreadsheetSeries]) -> impl Fn(f64) -> f64 {
    let all: Vec<f64> = series.iter().flat_map(|s| s.values.iter().map(|v| v.max(0.))).collect();
    let max = all.iter().cloned().fold(1., f64::max);
    let min_pos = all.iter().cloned().filter(|v| *v > 0.).fold(f64::INFINITY, f64::min);
    let min_pos = if min_pos.is_finite() { min_pos } else { 1. };
    let log = series.len() == 1 && min_pos > 0. && max / min_pos >= RADAR_SINGLE_SERIES_LOG_SCALE_THRESHOLD;
    move |v: f64| { let v = v.max(0.); if log { (v + 1.).log10() / (max + 1.).log10() } else { v / max } }
}

/// `renderRadarChart`: spokes, a closed line per series, labels around;
/// None with fewer than three values.
pub fn render_radar_chart(m: &dyn Measure, s: &Spreadsheet, x: f64, y: f64, seed: Option<f64>) -> Option<Vec<Element>> {
    if !is_spreadsheet_valid_for_chart_type(Some(s), ChartType::Radar) { return None; }
    let labels: Vec<String> = s.labels.clone().unwrap_or_else(|| (0..s.series[0].values.len()).map(|i| format!("Value {}", i + 1)).collect());
    let series = &s.series;
    let normalize = radar_normalize(series);
    let off = get_color_offset(seed);
    let bg = background_color(off);
    let colors = get_series_colors(series.len(), off);
    let (cw, ch) = radar_dimensions();
    let (cx, cy) = (x + cw / 2., y - ch / 2.);
    let radius = BAR_HEIGHT / 2.;
    let angles: Vec<f64> = (0..labels.len()).map(|i| -std::f64::consts::PI / 2. + std::f64::consts::PI * 2. * i as f64 / labels.len() as f64).collect();
    let (axis, top, bottom) = radar_axis_labels(m, &labels, &angles, cx, cy, radius, bg);
    let tf = font(FONT_SIZES[3], font_family::LILITA_ONE);
    let tlh = get_line_height(tf.family);
    let title = s.title.as_deref().filter(|t| !t.is_empty()).map(|t| {
        let shown = radar_display_text(m, t, tf, cw + RADAR_LABEL_OFFSET * 2.);
        let h = measure_text(m, &shown, tf, tlh).height;
        Txt { original: Some(t.to_string()), size: tf.size, family: tf.family, align: TextAlign::Center, line_height: Some(tlh), ..Txt::new(shown) }
            .make(common(x + cw / 2., top - RADAR_LABEL_OFFSET - h / 2., bg), m)
    });
    // (`renderSteps` is false: no grid rings)
    let spokes = angles.iter().map(|a| {
        let (px, py) = (a.cos() * radius, a.sin() * radius);
        line(ElementOpts { width: px.abs(), height: py.abs(), roughness: ROUGHNESS_ARCHITECT, opacity: GRID_OPACITY, ..common(cx, cy, "transparent") }, vec![[0., 0.], [px, py]])
    });
    let polygons = series.iter().enumerate().map(|(i, sd)| {
        let mut pts: Vec<Point> = angles.iter().enumerate().map(|(k, a)| { let r = normalize(sd.values.get(k).copied().unwrap_or(0.)) * radius; [a.cos() * r, a.sin() * r] }).collect();
        pts.push(pts[0]);
        new_linear_element(ElementOpts { width: radius * 2., height: radius * 2., stroke_color: colors[i].into(), stroke_width: 2., ..common(cx, cy, "transparent") }, pts, Some(true))
    });
    let mut out: Vec<Element> = title.into_iter().collect();
    out.extend(axis);
    out.extend(spokes);
    out.extend(polygons);
    out.extend(series_legend(m, series, &colors, cx, bottom, y + BAR_GAP * 5., bg));
    Some(out)
}

/// `renderSpreadsheet`.
pub fn render_spreadsheet(m: &dyn Measure, ty: ChartType, s: &Spreadsheet, x: f64, y: f64, seed: Option<f64>) -> Option<Vec<Element>> {
    match ty {
        ChartType::Line => Some(render_line_chart(m, s, x, y, seed)),
        ChartType::Radar => render_radar_chart(m, s, x, y, seed),
        ChartType::Bar => Some(render_bar_chart(m, s, x, y, seed)),
    }
}
