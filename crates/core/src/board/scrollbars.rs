//! The canvas scroll bars. Port of Excalidraw `scene/scrollbars.ts` @
//! 3a317b5 (`getScrollBars`, `isOverScrollBars`): where the viewport sits
//! in the box of the elements and the viewport together, as a bar along the
//! bottom and the right edge, and how far a bar drag moves the scroll
//! (`deltaMultiplier`). The elements' common bounds come from the caller.
//! Differs: no safe-area insets, no right-to-left side.

use super::viewport::{Bounds, Viewport};

pub const SCROLLBAR_MARGIN: f64 = 4.;
pub const SCROLLBAR_WIDTH: f64 = 6.;

/// One bar, in screen px from the canvas origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollBar { pub x: f64, pub y: f64, pub width: f64, pub height: f64, pub delta_multiplier: f64 }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollBars { pub horizontal: Option<ScrollBar>, pub vertical: Option<ScrollBar> }

/// `getScrollBars`: `elements` is the elements' common bounds (None: no
/// elements, no bars); the viewport `width` × `height` in screen px.
pub fn get_scroll_bars(elements: Option<Bounds>, width: f64, height: f64, v: Viewport) -> ScrollBars {
    let Some([min_x, min_y, max_x, max_y]) = elements else { return ScrollBars::default() };
    let (vw, vh) = (width / v.zoom, height / v.zoom);
    let (view_min_x, view_min_y) = (-v.scroll_x, -v.scroll_y);
    let (view_max_x, view_max_y) = (view_min_x + vw, view_min_y + vh);
    let (scene_min_x, scene_min_y) = (min_x.min(view_min_x), min_y.min(view_min_y));
    let (scene_max_x, scene_max_y) = (max_x.max(view_max_x), max_y.max(view_max_y));
    let (scene_width, scene_height) = (max_x - min_x, max_y - min_y);
    let (ext_width, ext_height) = (scene_max_x - scene_min_x, scene_max_y - scene_min_y);
    let offset_w = SCROLLBAR_MARGIN * 2. + SCROLLBAR_WIDTH * 2.;
    let bar_width = width * (vw / ext_width) - offset_w;
    let offset_h = SCROLLBAR_MARGIN * 2. + SCROLLBAR_WIDTH * 2.;
    let bar_height = height * (vh / ext_height) - offset_h;
    let h_mult = if ext_width > scene_width { ext_width * v.zoom / (bar_width + offset_w) } else { width / (bar_width + offset_w) };
    let v_mult = if ext_height > scene_height { ext_height * v.zoom / (bar_height + offset_h) } else { height / (bar_height + offset_h) };
    ScrollBars {
        horizontal: (!(view_min_x == scene_min_x && view_max_x == scene_max_x)).then(|| ScrollBar {
            x: SCROLLBAR_MARGIN + SCROLLBAR_WIDTH + (view_min_x - scene_min_x) / ext_width * width,
            y: height - SCROLLBAR_WIDTH - SCROLLBAR_MARGIN,
            width: bar_width, height: SCROLLBAR_WIDTH, delta_multiplier: h_mult,
        }),
        vertical: (!(view_min_y == scene_min_y && view_max_y == scene_max_y)).then(|| ScrollBar {
            x: width - SCROLLBAR_WIDTH - SCROLLBAR_MARGIN,
            y: SCROLLBAR_MARGIN + SCROLLBAR_WIDTH + (view_min_y - scene_min_y) / ext_height * height,
            width: SCROLLBAR_WIDTH, height: bar_height, delta_multiplier: v_mult,
        }),
    }
}

/// `isOverScrollBars`: (horizontal, vertical) at `(x, y)` (screen px from
/// the canvas origin).
pub fn is_over_scroll_bars(bars: &ScrollBars, x: f64, y: f64) -> (bool, bool) {
    let over = |b: &Option<ScrollBar>| b.is_some_and(|b| b.x <= x && x <= b.x + b.width && b.y <= y && y <= b.y + b.height);
    (over(&bars.horizontal), over(&bars.vertical))
}

/// `handlePointerMoveOverScrollbars`: the scroll after dragging a bar by
/// `d` screen px along it.
pub fn drag_scroll_bar(v: Viewport, bars: &ScrollBars, horizontal: bool, d: f64) -> Viewport {
    if horizontal {
        Viewport { scroll_x: v.scroll_x - d * bars.horizontal.map_or(1., |b| b.delta_multiplier) / v.zoom, ..v }
    } else {
        Viewport { scroll_y: v.scroll_y - d * bars.vertical.map_or(1., |b| b.delta_multiplier) / v.zoom, ..v }
    }
}
