//! What the board's chrome and keyboard can ask of `BoardView`: the tool
//! set (Excalidraw `TOOL_TYPE`) and every user action (Excalidraw
//! `actions/*`). The chrome only builds these and calls `BoardView::run` /
//! `set_tool`; `BoardView` turns them into core calls and history entries.

use super::align::{Axis, Position};
use super::actions::ConvertibleType;
use super::app_state::{ArrowType, BoxSelectionMode, InputDevice};
use super::types::{Arrowhead, FillStyle, StrokeStyle, StrokeVariability, TextAlign, VerticalAlign};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Selection,
    Lasso,
    Hand,
    Rectangle,
    Diamond,
    Ellipse,
    Arrow,
    Line,
    FreeDraw,
    Text,
    Image,
    Eraser,
    Frame,
    StickyNote,
    /// `embeddable`: a web embed, dragged out like a rectangle.
    Embeddable,
    /// `autoshape` (⇧X): a sketch recognized as a shape (`convert_to_shape`).
    Autoshape,
    /// `laser`: a fading trail, nothing drawn into the scene.
    Laser,
    /// `bucketfill`: a click fills the region under it.
    BucketFill,
}

impl Tool {
    /// Upstream shortcuts: letter and number keys (`TOOL_TYPE` order); the
    /// pen also takes X (`TOOLS.freedraw.letterKey`, `keys::key_down`).
    pub fn shortcut(self) -> Option<(&'static str, Option<u8>)> {
        Some(match self {
            Tool::Selection => ("v", Some(1)),
            Tool::Rectangle => ("r", Some(2)),
            Tool::Diamond => ("d", Some(3)),
            Tool::Ellipse => ("o", Some(4)),
            Tool::Arrow => ("a", Some(5)),
            Tool::Line => ("l", Some(6)),
            Tool::FreeDraw => ("p", Some(7)),
            Tool::Text => ("t", Some(8)),
            Tool::Image => ("9", Some(9)),
            Tool::Eraser => ("e", Some(0)),
            Tool::Hand => ("h", None),
            Tool::Frame => ("f", None),
            Tool::StickyNote => ("n", None),
            Tool::Laser => ("k", None),
            Tool::BucketFill => ("b", None),
            Tool::Lasso | Tool::Embeddable | Tool::Autoshape => return None,
        })
    }
}

/// Which arrowhead a `SetArrowhead` changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End { Start, End }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer { Forward, Backward, Front, Back }

#[derive(Clone, Debug, PartialEq)]
pub enum BoardAction {
    // history
    Undo,
    Redo,
    // selection and clipboard
    SelectAll,
    Deselect,
    Delete,
    Duplicate,
    Copy,
    /// `actionCopyAsSvg` / `actionCopyAsPng`: the selection (or the board)
    /// as a picture, the scene embedded.
    CopyAsSvg,
    CopyAsPng,
    Cut,
    Paste,
    CopyStyles,
    PasteStyles,
    // arrangement
    Group,
    Ungroup,
    Layer(Layer),
    Align(Axis, Position),
    Distribute(Axis),
    FlipHorizontal,
    FlipVertical,
    ToggleLock,
    /// `actionUnlockAllElements` (the canvas menu).
    UnlockAll,
    /// `actionToggleCropEditor`: the selected image's crop mode.
    ToggleCrop,
    FrameFromSelection,
    RemoveFromFrame,
    // properties of the selection, or the defaults for new elements
    StrokeColor(String),
    BackgroundColor(String),
    /// `actionChangeBucketFillBackgroundColor`: the bucket fill's color (the
    /// shared `currentItemBackgroundColor`, nothing selected changes).
    BucketFillColor(String),
    /// `actionChangeViewBackgroundColor` (the main menu's canvas background).
    ViewBackgroundColor(String),
    /// `copyText`: the selection's texts (labels included) as plain text.
    CopyText,
    /// `actionSelectAllElementsInFrame`.
    SelectAllInFrame,
    /// `actionTextAutoResize`.
    TextAutoResize,
    /// `actionUnbindText`, `actionBindText`, `actionWrapTextInContainer`.
    UnbindText,
    BindText,
    WrapTextInContainer,
    /// `actionToggleWrap` (W): bind, wrap in containers or a frame, or unwrap.
    ToggleWrap,
    /// The shape-switch popup (`convertElementTypes`): the selection to a
    /// type of its family, or (None) the next one (`true`: the one before).
    SwitchShape(Option<ConvertibleType>, bool),
    FillStyle(FillStyle),
    StrokeWidth(f64),
    StrokeStyle(StrokeStyle),
    /// `actionChangeSloppiness`: roughness 0 (architect), 1 (artist), 2 (cartoonist).
    Roughness(f64),
    Opacity(f64),
    FontSize(f64),
    FontFamily(u32),
    TextAlign(TextAlign),
    VerticalAlign(VerticalAlign),
    /// Rounded (true) or sharp edges.
    Roundness(bool),
    /// `actionTogglePolygon`: close the selected lines, or open them.
    TogglePolygon,
    /// `actionChangeFreedrawMode`: the pen's pressure, constant or variable.
    FreedrawMode(StrokeVariability),
    Arrowhead(End, Option<Arrowhead>),
    ArrowType(ArrowType),
    // view
    ZoomIn,
    ZoomOut,
    ResetZoom,
    ZoomToFit,
    /// `actionZoomToFitSelectionInViewport` (⇧2): no closer than 100%.
    ZoomToSelection,
    /// `actionZoomToFitSelection` (⇧3): as close as it fits.
    ZoomToFitSelection,
    ToggleGrid,
    ToggleSnap,
    /// `actionToggleArrowBinding`, `actionToggleMidpointSnapping`.
    ToggleArrowBinding,
    ToggleMidpointSnapping,
    ToggleToolLock,
    /// `actionToggleShowHints` (主菜单 › 显示提示).
    ToggleShowHints,
    /// `actionToggleZenMode` (⌥Z), `actionToggleViewMode` (⌥R),
    /// `actionToggleStats` (⌥/: 元素属性).
    ToggleZenMode,
    ToggleViewMode,
    ToggleStats,
    /// A section of the stats panel opened or closed (`STATS_*` bit).
    ToggleStatsPanel(u8),
    /// 偏好设置 › 框选模式 (`appState.boxSelectionMode`), 输入设备 (`inputDevice`).
    BoxSelection(BoxSelectionMode),
    InputDevice(InputDevice),
    /// `actionToggleTheme` (⇧⌥D): the app's appearance, light or dark.
    ToggleAppearance,
    // other
    /// `actionClearCanvas` (the main menu's 重置画布, after its confirm dialog).
    ClearCanvas,
    InsertImage,
    ToggleLinearEditor,
    ShowHelp,
    // links
    /// `actionLink` (⌘K): the link popup's editor for the one selected element.
    Link,
    /// `actionCopyElementLink`: the selection's link on the clipboard.
    CopyElementLink,
    /// `actionLinkToElement`: the dialog picking an element to link the selected one to.
    LinkToElement,
    // the library (`library`)
    /// `actionAddToLibrary`: the selection becomes a library item.
    AddToLibrary,
    /// The sidebar's trigger (the palette's 素材库): the library's panel, or shut.
    ToggleLibrary,
    // files (`chrome::export`)
    /// 导出图片… (⇧⌘E): the image export dialog (`openDialog: imageExport`).
    ExportImage,
    /// 另存为… (⇧⌘S, `actionSaveFileToDisk`): the board as a `.excalidraw` file.
    SaveToDisk,
    /// 打开… (`actionLoadScene`): a `.excalidraw` in place of the board.
    LoadScene,
}

impl BoardAction {
    /// Runs in view mode: what upstream marks `viewMode: true` (the zoom,
    /// the grid, the modes, the stats, the theme, help), the copies its view
    /// mode context menu offers, Esc's deselect, and the preferences (the
    /// main menu stays; `executeAction` doesn't ask).
    pub fn in_view_mode(&self) -> bool {
        use BoardAction::*;
        matches!(self, ZoomIn | ZoomOut | ResetZoom | ZoomToFit | ZoomToSelection | ZoomToFitSelection | ToggleGrid | ToggleSnap | ToggleArrowBinding
            | ToggleMidpointSnapping | ToggleToolLock | ToggleShowHints | ToggleZenMode | ToggleViewMode | ToggleStats | ToggleStatsPanel(_) | BoxSelection(_)
            | InputDevice(_) | ToggleAppearance | ShowHelp | Copy | CopyAsPng | CopyAsSvg | CopyText | Deselect | ExportImage | SaveToDisk)
    }
}
