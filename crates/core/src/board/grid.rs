//! The canvas grid as lines to draw. Port of Excalidraw
//! `renderer/staticScene.ts` `strokeGrid` and `GridLineColor` @ 3a317b5:
//! a line every `gridSize`, every `gridStep`-th solid and darker (bold),
//! the others dashed and left out below 10 screen px apart; each line at
//! most a device pixel wide (bold: up to 4 × the zoom), snapped to whole
//! device pixels once it is one wide. Drawn by the board view only
//! (`renderGrid` is off for exports and thumbnails).
//!
//! Differs: positions come out in screen px from the canvas origin (upstream
//! strokes scene units under `context.scale(zoom)`; the numbers are the
//! same times the zoom), and the scroll isn't snapped to device pixels
//! first (`snapScrollToDevicePixels`: our renderer draws the elements at
//! the unsnapped scroll, the grid keeps to them).

use super::color::Rgba;

/// `GridLineColor` (light; the dark theme puts them through
/// `applyDarkModeFilter` as every canvas color).
pub const BOLD: Rgba = Rgba { r: 0xdd, g: 0xdd, b: 0xdd, a: 255 };
pub const REGULAR: Rgba = Rgba { r: 0xe5, g: 0xe5, b: 0xe5, a: 255 };

/// One grid line, in screen px from the canvas origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLine {
    pub vertical: bool,
    /// Its center across (x of a vertical line, y of a horizontal one).
    pub pos: f64,
    pub width: f64,
    /// Along: from `start` to `end`.
    pub start: f64,
    pub end: f64,
    pub bold: bool,
    /// Dash and gap lengths (regular lines), the pattern starting at `start`.
    pub dash: Option<[f64; 2]>,
}

/// `strokeGrid`: the lines over a `width` × `height` (screen px) canvas
/// at this scroll and zoom; `scale` is device pixels per screen px.
#[allow(clippy::too_many_arguments)]
pub fn grid_lines(grid_size: f64, grid_step: f64, scroll_x: f64, scroll_y: f64, zoom: f64, width: f64, height: f64, scale: f64) -> Vec<GridLine> {
    if !(grid_size > 0. && zoom > 0. && scale > 0.) { return vec![]; }
    // scene units under the zoom
    let (width, height) = (width / zoom, height / zoom);
    let offset_x = (scroll_x % grid_size) - grid_size;
    let offset_y = (scroll_y % grid_size) - grid_size;
    let actual_grid_size = grid_size * zoom;
    let space_width = 1. / zoom;
    let device_pixels = zoom * scale;
    // a line at least a device pixel wide is a whole number of them, centered
    // to cover them exactly (on the half pixel when odd); thinner lines keep
    // their sub-pixel width
    let snap = |position: f64, max_width: f64| -> (f64, f64) {
        let w = scale.min(max_width * device_pixels);
        if w < 1. { return (position, w / device_pixels); }
        let whole = js_round(w);
        let center = if whole % 2. != 0. { 0.5 } else { 0. };
        ((js_round(position * device_pixels - center) + center) / device_pixels, whole / device_pixels)
    };
    let mut out = vec![];
    let mut push = |vertical: bool, at: f64, scroll: f64, from: f64, to: f64| {
        let bold = grid_step > 1. && js_round(at - scroll) % (grid_step * grid_size) == 0.;
        // regular lines barely show zoomed out
        if !bold && actual_grid_size < 10. { return; }
        let (position, line_width) = snap(at, if bold { 4. } else { 1. });
        let dash = (!bold).then_some([line_width * 3. * zoom, (space_width + (line_width + space_width)) * zoom]);
        out.push(GridLine { vertical, pos: position * zoom, width: line_width * zoom, start: from * zoom, end: to * zoom, bold, dash });
    };
    let mut x = offset_x;
    while x < offset_x + width + grid_size * 2. {
        push(true, x, scroll_x, offset_y - grid_size, (offset_y + height + grid_size * 2.).ceil());
        x += grid_size;
    }
    let mut y = offset_y;
    while y < offset_y + height + grid_size * 2. {
        push(false, y, scroll_y, offset_x - grid_size, (offset_x + width + grid_size * 2.).ceil());
        y += grid_size;
    }
    out
}

/// `Math.round` (halves up).
fn js_round(v: f64) -> f64 { (v + 0.5).floor() }

/// The coverage (0..=1) of the device pixel `[i, i + 1)` along a dashed
/// line by its dashes: `dash` / `gap` in device px, the pattern starting
/// at 0.
pub fn dash_coverage(i: usize, dash: f64, gap: f64) -> f64 {
    let period = dash + gap;
    if period <= 0. { return 1.; }
    let (a, b) = (i as f64, i as f64 + 1.);
    let mut k = (a / period).floor();
    let mut c = 0.;
    while k * period < b {
        let (s, e) = (k * period, k * period + dash);
        c += (e.min(b) - s.max(a)).max(0.);
        k += 1.;
    }
    c.min(1.)
}
