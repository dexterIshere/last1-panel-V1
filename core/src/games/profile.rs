//! A game's 3D settings, like the "3D Settings" page in the NVIDIA control panel.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameProfile {
    /// Max fps (none: no cap).
    pub fps_limit: Option<u32>,
    pub vsync: Toggle,
    pub low_latency: LowLatency,
    /// Anisotropic filtering 2, 4, 8 or 16x (none: game's own setting).
    pub anisotropic: Option<u32>,
    /// Swap DLSS for the latest version (NVIDIA RTX).
    pub dlss_latest: Option<bool>,
    /// DLSS indicator on screen, to check the new version actually loads.
    pub dlss_indicator: Option<bool>,
    /// Driver frame generation (NVIDIA RTX 40 and newer).
    pub smooth_motion: Option<bool>,
    /// Our own frame generation (testers, layer installed).
    /// None: off. Never stacked with another frame generator.
    pub frame_generation: Option<bool>,
    /// HDR in game: on, else automatic (when the screen is in HDR). `false`: automatic for
    /// one game, over "On" for all of them.
    pub hdr: Option<bool>,
    /// Performance overlay (MangoHud).
    pub overlay: Option<bool>,
    /// Color profile id, applied to the game window only.
    pub color_profile: Option<String>,
}

/// Left to the game, or forced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Toggle {
    #[default]
    App,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LowLatency {
    /// Game's own setting.
    #[default]
    App,
    /// Only one frame queued ahead.
    On,
    /// Same as On, plus NVIDIA Reflex in games that have it.
    Ultra,
}

impl GameProfile {
    /// This game's settings, falling back to the global ones.
    pub fn merged_over(&self, global: &GameProfile) -> GameProfile {
        GameProfile {
            fps_limit: self.fps_limit.or(global.fps_limit),
            vsync: if self.vsync == Toggle::App { global.vsync } else { self.vsync },
            low_latency: if self.low_latency == LowLatency::App { global.low_latency } else { self.low_latency },
            anisotropic: self.anisotropic.or(global.anisotropic),
            dlss_latest: self.dlss_latest.or(global.dlss_latest),
            dlss_indicator: self.dlss_indicator.or(global.dlss_indicator),
            smooth_motion: self.smooth_motion.or(global.smooth_motion),
            frame_generation: self.frame_generation.or(global.frame_generation),
            hdr: self.hdr.or(global.hdr),
            overlay: self.overlay.or(global.overlay),
            color_profile: self.color_profile.clone().or_else(|| global.color_profile.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_settings_win_over_global_ones() {
        let global =
            GameProfile { fps_limit: Some(141), vsync: Toggle::Off, overlay: Some(true), ..Default::default() };
        let game = GameProfile {
            fps_limit: Some(60),
            overlay: Some(false),
            low_latency: LowLatency::Ultra,
            ..Default::default()
        };
        let merged = game.merged_over(&global);
        assert_eq!(merged.fps_limit, Some(60));
        assert_eq!(merged.vsync, Toggle::Off);
        assert_eq!(merged.overlay, Some(false));
        assert_eq!(merged.low_latency, LowLatency::Ultra);
        assert_eq!(GameProfile::default().merged_over(&global), global);
    }

    #[test]
    fn frame_generation_saved_and_read_back() {
        let game = GameProfile { frame_generation: Some(false), ..Default::default() };
        let text = serde_json::to_string(&game).unwrap();
        assert!(text.contains("\"frameGeneration\":false"), "{text}");
        assert_eq!(serde_json::from_str::<GameProfile>(&text).unwrap(), game);
        // profile saved before this setting existed: missing, so off
        let old: GameProfile = serde_json::from_str(r#"{"smoothMotion":true}"#).unwrap();
        assert_eq!(old.frame_generation, None);
        // the game wins over "All games"
        let global = GameProfile { frame_generation: Some(false), ..Default::default() };
        let on = GameProfile { frame_generation: Some(true), ..Default::default() };
        assert_eq!(on.merged_over(&global).frame_generation, Some(true));
        assert_eq!(GameProfile::default().merged_over(&global).frame_generation, Some(false));
    }
}
