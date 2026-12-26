//! Screens: resolution, refresh rate, scale, rotation, G-SYNC/FreeSync,
//! HDR and bit depth, through whatever tool the desktop uses.

pub mod hypr_conf;
pub mod hypr_convert;
pub mod hypr_dispatch;
pub mod hypr_health;
pub mod hypr_lua;
pub mod hypr_migrate;
pub mod hypr_options;
pub mod hypr_overlay;
pub mod hypr_rules;
pub mod hypr_scripts;
pub mod hyprland;
pub mod kde;
pub mod model;
pub mod x11;

use crate::color::icc::Transfer;
use crate::error::CoreResult;
use model::{Output, OutputChange};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// Color profile of an output: ICC file and, on Plasma, the picked source
/// ("sRGB", "ICC", "EDID").
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileState {
    pub icc: Option<String>,
    pub source: Option<String>,
}

/// What the desktop lets us change.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Features {
    /// The player can pick the main screen.
    pub primary: bool,
    /// Bit depths on offer (0 = auto).
    pub bit_depths: Vec<u32>,
    /// Colors applied live while dragging the slider (otherwise on click).
    pub live_color: bool,
    /// Settings we can't write, and why.
    pub read_only: Option<String>,
}

pub trait DisplayBackend: Send + Sync {
    fn features(&self) -> Features;
    /// Transfer function the compositor assumes with an ICC profile.
    fn icc_transfer(&self) -> Transfer;
    /// The scale the desktop will really apply for this mode.
    fn normalize_scale(&self, _mode: Option<&model::Mode>, scale: f64) -> f64 {
        scale
    }
    /// Plugged-in outputs.
    fn outputs(&self) -> CoreResult<Vec<Output>>;
    /// Applies every change in one go, for good.
    fn apply(&self, changes: &[OutputChange]) -> CoreResult<()>;
    /// Shows these changes. A desktop that can doesn't write them anywhere, and
    /// goes back by itself once `until` is past (whatever reloads it).
    fn show(&self, changes: &[OutputChange], _until: SystemTime) -> CoreResult<()> {
        self.apply(changes)
    }
    /// The player keeps what `show` put up, on screens that were `before`.
    fn keep(&self, _before: &[Output], _changes: &[OutputChange]) -> CoreResult<()> {
        Ok(())
    }
    /// Screens back to what they were `before` `show`.
    fn undo(&self, before: &[Output]) -> CoreResult<()> {
        self.apply(&before.iter().map(OutputChange::restore).collect::<Vec<_>>())
    }
    /// Puts right what an older version of ours left wrong (once per login,
    /// never during a game).
    fn repair(&self) -> CoreResult<()> {
        Ok(())
    }
    /// Games open on the main screen from now on: the player picked it. Again at
    /// each login, ours may be newer.
    fn send_games_to_main(&self) -> CoreResult<()> {
        Ok(())
    }
    /// Current color profile of an output.
    fn profile(&self, output: &str) -> CoreResult<ProfileState>;
    fn set_profile(&self, output: &str, state: &ProfileState) -> CoreResult<()>;
}
