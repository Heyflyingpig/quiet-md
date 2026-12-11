//! The tool state machines, split as upstream splits `App.tsx`:
//! `selection` (App.selectionTool / App.selection), `shape` (generic
//! shapes, frames, sticky notes: App.drawshape / App.toolDrag),
//! `linear` (lines and arrows, click by click or dragged), `freedraw`,
//! `autoshape` (App.drawshape: draw to shape),
//! `text` (App.text / App.textTool), `eraser`, `lasso`, `laser`, `bucket` (App.bucketFill), `image` (picker and
//! drops), `crop` (the image crop editor), `flowchart` (App.flowchart). Each takes the pointer in scene
//! coordinates; `canvas` routes events to the active tool.

pub mod autoshape;
pub mod bucket;
pub mod crop;
pub mod eraser;
pub mod flowchart;
pub mod freedraw;
pub mod image;
pub mod lasso;
pub mod laser;
pub mod linear;
pub mod selection;
pub mod shape;
pub mod text;

use super::BoardView;
use super::app_state::ToolType;

/// After drawing: back to the selection tool unless the tool is locked.
pub(crate) fn tool_done(me: &mut BoardView) {
    if !me.app.active_tool.locked {
        me.app.active_tool = super::actions::update_active_tool(&me.app, me.app.preferred_selection_tool.ty);
        if me.app.active_tool.ty != ToolType::Selection { me.app.active_tool.ty = ToolType::Selection; }
    }
}
