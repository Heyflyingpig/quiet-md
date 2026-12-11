//! The pen, after Excalidraw `App.tsx` @ 3a317b5
//! (`handleFreeDrawElementOnPointerDown`, the freedraw branches of the
//! pointer move / up handlers, `actionFinalize`). A mouse has no pressure:
//! `simulatePressure` is set and the outline (core `freehand.rs`) thins the
//! stroke by speed. A Force Touch trackpad does (GPUI's `MousePressureEvent`,
//! macOS only): once it reports one the stroke records `pressures`, one per
//! point, as upstream does with `event.pressure` (the points so far take the
//! first; the force-click stage counts as full pressure). Pens and tablets
//! report none through GPUI, and the pointer counts as a mouse, so the
//! streamline stays `DEFAULT_STROKE_STREAMLINE`. The tool stays on after a stroke.

use super::super::BoardView;
use super::super::canvas::{Gesture, Mods};
use super::super::history::CaptureUpdateAction;
use super::super::linear::{FinalizeElement, finalize_element};
use super::super::new_element::new_free_draw_element;
use super::super::types::{ElementType, StrokeOptions};
use super::super::Hooks;
use gpui::Context;
use std::collections::BTreeSet;

pub struct FreeDrawGesture { pub id: String }

pub fn down(me: &mut BoardView, p: [f64; 2], _: Mods, cx: &mut Context<BoardView>) {
    let frame = me.top_frame_at(p, &BTreeSet::new());
    let mut o = me.current_opts(ElementType::FreeDraw, p[0], p[1]);
    o.frame_id = frame;
    let opts = StrokeOptions { variability: me.app.current_item_stroke_variability, streamline: super::super::consts::DEFAULT_STROKE_STREAMLINE };
    // `simulatePressure = event.pressure === 0.5`: a trackpad pressing already gives one
    let p0 = me.pressure.map(|p| p as f64);
    let e = new_free_draw_element(o, vec![[0., 0.]], p0.into_iter().collect(), p0.is_none(), Some(opts));
    let id = e.id.clone();
    me.scene.insert_element(e);
    me.gesture = Some(Gesture::FreeDraw(FreeDrawGesture { id }));
    cx.notify();
}

pub fn drag(me: &mut BoardView, g: FreeDrawGesture, p: [f64; 2], cx: &mut Context<BoardView>) -> Option<Gesture> {
    if let Some(e) = me.scene.get_element(&g.id) {
        let d = [p[0] - e.x, p[1] - e.y];
        if e.points().and_then(|q| q.last()) != Some(&d) {
            let p = me.pressure;
            me.scene.mutate_element(&g.id, true, |e| push(e, d, p));
        }
    }
    cx.notify();
    Some(Gesture::FreeDraw(g))
}

pub fn up(me: &mut BoardView, g: FreeDrawGesture, p: [f64; 2], cx: &mut Context<BoardView>) {
    let Some(e) = me.scene.get_element(&g.id).cloned() else { return };
    let pts = e.points().unwrap_or(&[]);
    let mut d = [p[0] - e.x, p[1] - e.y];
    // a dot: two points apart
    if pts.first() == Some(&d) { d[0] += 0.0001; d[1] += 0.0001; }
    let pr = me.pressure;
    me.scene.mutate_element(&g.id, true, |e| push(e, d, pr));
    me.pressure = None;
    let m = me.m.clone();
    let hooks = Hooks(&*m);
    let ctx = crate::board::lctx(&me.app, &hooks, true);
    let _ = finalize_element(&g.id, None, &FinalizeElement::default(), &mut me.scene, &ctx);
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
}

/// A point, and its pressure unless simulated.
fn push(e: &mut super::super::types::Element, d: [f64; 2], p: Option<f32>) {
    if let super::super::types::Kind::FreeDraw(f) = &mut e.kind {
        f.points.push(d);
        if !f.simulate_pressure { f.pressures.push(p.map_or(f.pressures.last().copied().unwrap_or(0.5), |p| p as f64)); }
    }
}

/// The trackpad's pressure changed (`MousePressureEvent`): kept for the next
/// point; the first while a stroke simulates it turns that stroke to real
/// pressure. Stage 2 (a force click) is full pressure; stage 0 none.
pub fn pressure(me: &mut BoardView, ev: &gpui::MousePressureEvent) {
    use gpui::PressureStage;
    // `clamp` keeps a NaN: a trackpad's odd reading is no reading
    let p = match ev.stage { PressureStage::Zero => None, PressureStage::Normal => ev.pressure.is_finite().then(|| ev.pressure.clamp(0., 1.)), PressureStage::Force => Some(1.) };
    me.pressure = p;
    let (Some(p), Some(Gesture::FreeDraw(g))) = (p, &me.gesture) else { return };
    let id = g.id.clone();
    me.scene.mutate_element(&id, false, |e| if let super::super::types::Kind::FreeDraw(f) = &mut e.kind && f.simulate_pressure {
        f.simulate_pressure = false;
        f.pressures = vec![p as f64; f.points.len()];
    });
}
