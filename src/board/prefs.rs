//! The board's preferences: what Excalidraw keeps in the browser's storage
//! (`APP_STATE_STORAGE_CONF` rows with `browser: true`, `appState.ts` @
//! 3a317b5) that are settings rather than where the user was: 显示提示,
//! 框选模式, 输入设备, 禅模式, 元素属性 (the stats panel and its open
//! sections), 吸附至对象, 箭头绑定, 吸附到中点. They live in the app's
//! preferences (`settings::Preferences::board`), every board opens with them
//! and a change is written back. The grid and the canvas color are the
//! file's (`for_export`); view mode isn't kept (upstream: `browser: false`);
//! the tool and its lock aren't either (where the user was, not a setting).

use super::app_state::{AppState, BoxSelectionMode, InputDevice, STATS_ELEMENT_PROPERTIES, STATS_GENERAL};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardPrefs {
    /// Off by default (the user's call, board-parity.md §六).
    pub show_hints: bool,
    /// `boxSelectionMode`: "contain" or "overlap".
    pub box_selection: String,
    /// `inputDevice`: "auto", "trackpad" or "mouse".
    pub input_device: String,
    pub zen_mode: bool,
    pub stats: bool,
    /// `stats.panels` (`STATS_PANELS` bits).
    pub stats_panels: u8,
    pub snap_to_objects: bool,
    /// `bindingPreference == "enabled"`.
    pub arrow_binding: bool,
    pub midpoint_snapping: bool,
}

impl Default for BoardPrefs {
    fn default() -> Self { BoardPrefs::of(&AppState::default()) }
}

impl BoardPrefs {
    /// What `a` has of them.
    pub fn of(a: &AppState) -> BoardPrefs {
        BoardPrefs {
            show_hints: a.show_hints, box_selection: a.box_selection_mode.as_str().into(), input_device: a.input_device.as_str().into(),
            zen_mode: a.zen_mode_enabled, stats: a.stats.open, stats_panels: a.stats.panels, snap_to_objects: a.objects_snap_mode_enabled,
            arrow_binding: a.binding_preference, midpoint_snapping: a.is_midpoint_snapping_enabled,
        }
    }

    /// Gives them to a board's app state (after its file's grid: snapping to
    /// objects and the grid exclude each other, the file's grid wins).
    pub fn apply(&self, a: &mut AppState) {
        a.show_hints = self.show_hints;
        a.box_selection_mode = BoxSelectionMode::parse(&self.box_selection).unwrap_or(BoxSelectionMode::Contain);
        a.input_device = InputDevice::parse(&self.input_device).unwrap_or(InputDevice::Auto);
        a.zen_mode_enabled = self.zen_mode;
        a.stats.open = self.stats;
        a.stats.panels = self.stats_panels & (STATS_GENERAL | STATS_ELEMENT_PROPERTIES);
        a.objects_snap_mode_enabled = self.snap_to_objects && !a.grid_mode_enabled;
        a.binding_preference = self.arrow_binding;
        a.is_binding_enabled = self.arrow_binding;
        a.is_midpoint_snapping_enabled = self.midpoint_snapping;
    }
}

/// A board opening: the app state it starts with.
pub fn load(a: &mut AppState) { crate::settings::prefs().board.apply(a); }

/// After a change to `a`: its preferences written back when they differ
/// from the saved ones (an error comes back for a toast).
pub fn store(a: &AppState) -> anyhow::Result<()> {
    let mut p = crate::settings::prefs();
    let next = BoardPrefs::of(a);
    if p.board == next { return Ok(()); }
    p.board = next;
    crate::settings::save(&p)
}
