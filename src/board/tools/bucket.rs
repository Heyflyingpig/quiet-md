//! The bucket fill, after Excalidraw `App.bucketFill.ts` @ 3a317b5: a press
//! arms the fill at its point, the release commits it there (`handlePointerDown`
//! / `handlePointerUp`; anything taking the gesture over cancels it); core's
//! `bucket_fill` decides between a new fill (a transparent-stroked polygon
//! line placed by the region's owner), restyling the fill already there, or
//! a note (`bucketfill.tooComplex` / `noRegion`). One undo step; nothing is
//! selected and the tool stays on, locked or not. B pressed again cycles the
//! color (`cycleBackgroundColor`); held ⌥ opens the eye dropper for it
//! (`openTemporaryEyeDropper`). Differs: the cursor is the crosshair (GPUI has
//! no image cursors for `createBucketFillCursorDataURL`).

use super::super::BoardView;
use super::super::bucket_fill::{BucketFillOutcome, BucketFillStyle, BucketFillToast, bucket_fill, get_bucket_fill_background_color, next_bucket_fill_background_color};
use super::super::action::BoardAction;
use super::super::canvas::Gesture;
use gpui::*;
use std::collections::BTreeSet;

pub fn down(me: &mut BoardView, p: [f64; 2], cx: &mut Context<BoardView>) {
    me.gesture = Some(Gesture::Bucket(p));
    cx.notify();
}

/// `fill` at the press's point.
pub fn up(me: &mut BoardView, p: [f64; 2], cx: &mut Context<BoardView>) {
    let hit = me.element_at(p, false, false).cloned();
    let frame = me.top_frame_at(p, &BTreeSet::new());
    let a = &me.app;
    let style = BucketFillStyle { background_color: get_bucket_fill_background_color(&a.current_item_background_color), fill_style: a.current_item_fill_style, opacity: a.current_item_opacity };
    match bucket_fill(p, me.scene.elements_including_deleted(), &me.scene, hit.as_ref(), &style, frame) {
        BucketFillOutcome::New { element, insert_at } => {
            me.scene.insert_elements_at_index(vec![element], insert_at);
        }
        BucketFillOutcome::Restyle(id) => {
            me.scene.mutate_element(&id, true, |e| { e.background_color = style.background_color.clone(); e.fill_style = style.fill_style; e.opacity = style.opacity; });
        }
        BucketFillOutcome::Toast(t) => {
            let m = match t {
                BucketFillToast::TooComplex => crate::settings::tr("这个区域太复杂，无法填充。", "This region is too complex to fill."),
                BucketFillToast::NoRegion => crate::settings::tr("这里找不到可填充的封闭区域。", "Couldn't find an enclosed region to fill here."),
            };
            cx.emit(super::super::BoardEvent::Toast(crate::design::ToastTone::Info, m.into()));
            return;
        }
        BucketFillOutcome::Nothing => return,
    }
    me.store.schedule_capture();
    me.commit(None, cx);
}

/// B with the bucket on: the next keyboard pick (white left out).
pub fn cycle(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let c = next_bucket_fill_background_color(&me.app.current_item_background_color);
    me.run(BoardAction::BucketFillColor(c), window, cx);
}
