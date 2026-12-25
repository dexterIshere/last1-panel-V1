//! Last1 Panel: GPU and display settings for gaming on Linux (Wayland),
//! instead of the NVIDIA control panel or AMD Adrenalin.
//!
//! Every setting goes through an existing tool someone else maintains
//! (kscreen-doctor, hyprctl, nvibrant, LACT, Proton...). This crate just drives
//! them and doesn't redo what they already do (docs/DESIGN.md).

pub mod clip_keys;
pub mod clip_recorder;
pub mod clips;
pub mod color;
pub mod display;
pub mod error;
pub mod exec;
pub mod games;
pub mod i18n;
pub mod input;
pub mod panel;
pub mod paths;
pub mod player_file;
pub mod release_notes;
pub mod screen_trial;
pub mod settings;
pub mod system;
pub mod tray;
pub mod tuning;
pub mod update;
