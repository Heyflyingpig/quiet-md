//! The grid under the scene in both backends, after Excalidraw
//! `renderer/staticScene.ts` `strokeGrid` @ 3a317b5 (the lines are core's
//! `grid::grid_lines`). Bold lines are filled rectangles; the dashed ones
//! are one bitmap per direction (a line's dashes, device pixel by device
//! pixel, with each pixel's coverage), shown once per line, so a grid is a
//! couple of hundred sprites whatever the zoom, and panning reuses the
//! bitmaps (the dashes start where each line starts, as upstream's do).
//! The bitmaps change with the zoom, the window's scale and the theme.
//! Only the board view draws it (`Painter::grid`); thumbnails don't.

use super::{View, color};
use crate::board::grid::{BOLD, GridLine, REGULAR, dash_coverage, grid_lines};
use gpui::{Bounds, Corners, Hsla, Pixels, RenderImage, Window, point, px, size};
use std::sync::Arc;
use vello_cpu::kurbo::{Affine, Rect};
use vello_cpu::peniko::{ImageAlphaType, ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, PixelMetadata, Pixmap, RenderContext};

/// One direction's dashed line as pixels: `w` × `h` device px, straight RGBA.
struct Strip { key: u64, w: u32, h: u32, rgba: Vec<u8>, image: Option<Arc<RenderImage>>, pixmap: Option<Arc<Pixmap>> }

#[derive(Default)]
pub struct Grid {
    /// Vertical, horizontal.
    strips: [Option<Strip>; 2],
    /// Bitmaps replaced since the last paint (freed from the atlas then).
    trash: Vec<Arc<RenderImage>>,
}

fn hsla_rgba(h: Hsla) -> [u8; 4] { let c = gpui::Rgba::from(h); [(c.r * 255.).round() as u8, (c.g * 255.).round() as u8, (c.b * 255.).round() as u8, (c.a * 255.).round() as u8] }

/// The lines over `clip` (the canvas) under `view`: grid `size` and `step`.
pub fn lines(grid: (f64, f64), view: View, clip: Bounds<Pixels>, sf: f32) -> Vec<GridLine> {
    let z = view.zoom as f64;
    let (sx, sy) = (f32::from(view.origin.x - clip.origin.x) as f64 / z, f32::from(view.origin.y - clip.origin.y) as f64 / z);
    grid_lines(grid.0, grid.1, sx, sy, z, f32::from(clip.size.width) as f64, f32::from(clip.size.height) as f64, sf as f64)
}

/// A dashed line's device-pixel size across, and how much of that pixel it covers.
fn across(l: &GridLine, sf: f64) -> (u32, f64) { let w = l.width * sf; if w < 1. { (1, w) } else { (w.round() as u32, 1.) } }

impl Grid {
    /// The strip for the dashed lines going `vertical` (made anew when its look changed).
    fn strip(&mut self, l: &GridLine, sf: f64, c: [u8; 4]) -> &mut Strip {
        use std::hash::{Hash, Hasher};
        let (wd, cover) = across(l, sf);
        let ld = (((l.end - l.start) * sf).ceil() as u32).clamp(1, 16384);
        let dash = l.dash.unwrap_or([1., 0.]);
        let mut k = rustc_hash::FxHasher::default();
        (wd, ld, cover.to_bits(), (dash[0] * sf).to_bits(), (dash[1] * sf).to_bits(), c).hash(&mut k);
        let key = k.finish();
        let slot = &mut self.strips[!l.vertical as usize];
        if slot.as_ref().is_none_or(|s| s.key != key) {
            let (w, h) = if l.vertical { (wd, ld) } else { (ld, wd) };
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            for i in 0..ld {
                let a = (dash_coverage(i as usize, dash[0] * sf, dash[1] * sf) * cover * c[3] as f64).round() as u8;
                if a == 0 { continue; }
                for j in 0..wd {
                    let (x, y) = if l.vertical { (j, i) } else { (i, j) };
                    let p = ((y * w + x) * 4) as usize;
                    rgba[p..p + 4].copy_from_slice(&[c[0], c[1], c[2], a]);
                }
            }
            if let Some(old) = slot.replace(Strip { key, w, h, rgba, image: None, pixmap: None }).and_then(|s| s.image) { self.trash.push(old); }
        }
        slot.as_mut().unwrap()
    }

    /// Paints `lines` with GPUI (under the scene; the caller clips to the canvas).
    pub fn paint(&mut self, lines: &[GridLine], clip: Bounds<Pixels>, window: &mut Window) {
        for im in self.trash.drain(..) { let _ = window.drop_image(im); }
        let sf = window.scale_factor() as f64;
        let (bold, regular) = (color(BOLD, 1.), color(REGULAR, 1.));
        let o = clip.origin;
        for l in lines {
            if l.bold {
                let half = l.width / 2.;
                let b = if l.vertical { Bounds::new(point(o.x + px((l.pos - half) as f32), o.y + px(l.start as f32)), size(px(l.width as f32), px((l.end - l.start) as f32))) }
                    else { Bounds::new(point(o.x + px(l.start as f32), o.y + px((l.pos - half) as f32)), size(px((l.end - l.start) as f32), px(l.width as f32))) };
                window.paint_quad(gpui::fill(b, bold));
                continue;
            }
            let s = self.strip(l, sf, hsla_rgba(regular));
            let img = s.image.get_or_insert_with(|| {
                let mut bgra = s.rgba.clone();
                for p in bgra.as_chunks_mut::<4>().0 { p.swap(0, 2); }
                Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(s.w, s.h, bgra).expect("strip size"))]))
            }).clone();
            let (w, h) = (s.w as f64 / sf, s.h as f64 / sf);
            let b = if l.vertical { Bounds::new(point(o.x + px((l.pos - w / 2.) as f32), o.y + px(l.start as f32)), size(px(w as f32), px(h as f32))) }
                else { Bounds::new(point(o.x + px(l.start as f32), o.y + px((l.pos - h / 2.) as f32)), size(px(w as f32), px(h as f32))) };
            let _ = window.paint_image(b, b, Corners::default(), img, 0, false);
        }
    }

    /// Draws `lines` into a vello frame whose device pixels start at the
    /// canvas origin (`sf` device px per screen px).
    pub fn paint_vello(&mut self, lines: &[GridLine], ctx: &mut RenderContext, sf: f64) {
        let rgba = |h: Hsla| { let c = gpui::Rgba::from(h); vello_cpu::color::AlphaColor::<vello_cpu::color::Srgb>::new([c.r, c.g, c.b, c.a]) };
        let (bold, regular) = (color(BOLD, 1.), color(REGULAR, 1.));
        ctx.reset_transform();
        for l in lines {
            let (across, along) = ([(l.pos - l.width / 2.) * sf, (l.pos + l.width / 2.) * sf], [l.start * sf, l.end * sf]);
            if l.bold {
                ctx.set_paint(rgba(bold));
                ctx.fill_rect(&if l.vertical { Rect::new(across[0], along[0], across[1], along[1]) } else { Rect::new(along[0], across[0], along[1], across[1]) });
                continue;
            }
            let s = self.strip(l, sf, hsla_rgba(regular));
            let (w, h) = (s.w as f64, s.h as f64);
            let pm = s.pixmap.get_or_insert_with(|| Arc::new(Pixmap::from_parts(s.rgba.clone(), s.w as u16, s.h as u16, PixelMetadata { may_have_transparency: true, alpha_type: ImageAlphaType::Alpha }))).clone();
            // whole device pixels, as the GPUI sprite lands
            let (x, y) = if l.vertical { ((l.pos * sf - w / 2.).round(), along[0].round()) } else { (along[0].round(), (l.pos * sf - h / 2.).round()) };
            ctx.set_paint_transform(Affine::translate((x, y)));
            ctx.set_paint(Image { image: ImageSource::Pixmap(pm), sampler: ImageSampler { quality: ImageQuality::Low, ..ImageSampler::default() } });
            ctx.fill_rect(&Rect::new(x, y, x + w, y + h));
            ctx.reset_paint_transform();
        }
    }
}
