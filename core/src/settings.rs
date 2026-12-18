//! Settings kept across logins (~/.config/last1-panel/settings.json).
//!
//! Stuff the tools already persist themselves isn't copied here (Plasma displays,
//! LACT config). Only what we reapply at login (vibrance), restore on the way out
//! (original ICC profile), and game settings read on every launch.

use crate::color::curve::ColorAdjust;
use crate::display::ProfileState;
use crate::error::CoreResult;
use crate::games::profile::GameProfile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub version: u32,
    /// Per output ("DP-1").
    pub outputs: BTreeMap<String, OutputSettings>,
    /// Named color profiles, for the screen or a game.
    pub color_profiles: Vec<ColorProfile>,
    pub games: GamesSettings,
    /// Tray icon (session service, `tray.rs`).
    pub tray: bool,
    /// Old answer to "share performance reports?", a question no longer asked:
    /// nothing is sent any more. Never shown nor written anew; a yes only makes
    /// the session service ask last1.fun once to erase what was sent, then it's
    /// forgotten (system/sharing.rs). A no stays as it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_reports: Option<bool>,
    /// Mouse pointer (input/pointer.rs), reapplied at every login.
    pub mouse: MouseSettings,
    /// Game clips (clips.rs). None means on as soon as gpu-screen-recorder is
    /// installed, false means the player turned them off.
    pub clips: Option<bool>,
}

/// Mouse accel and speed. None means never set, the desktop keeps its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MouseSettings {
    pub acceleration: Option<bool>,
    /// libinput speed, -1 to 1 (0 is default).
    pub speed: Option<f64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            outputs: BTreeMap::new(),
            color_profiles: Vec::new(),
            games: GamesSettings::default(),
            tray: true,
            share_reports: None,
            mouse: MouseSettings::default(),
            clips: None,
        }
    }
}

/// Color profile: curves + vibrance saved under a name, to put back on the
/// screen or use for a game (only inside its window).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorProfile {
    pub id: String,
    pub name: String,
    pub color: ColorAdjust,
    /// Digital vibrance, 0 to 100% (50 = unchanged).
    pub vibrance: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutputSettings {
    /// Monitor name when it was set ("Dell AW2723DF"), so we notice if another
    /// monitor takes this connector.
    pub description: String,
    pub color: ColorAdjust,
    /// Digital vibrance, 0 to 100% (50 = unchanged). None = never set.
    pub vibrance: Option<f64>,
    /// Color profile from before Last1 Panel, put back on reset to defaults.
    pub previous_profile: Option<ProfileState>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GamesSettings {
    /// Settings for every game we launch.
    pub global: GameProfile,
    /// Per-game overrides for Steam games (by app id).
    pub per_game: BTreeMap<u32, GameProfile>,
}

impl Settings {
    pub fn color_profile(&self, id: &str) -> Option<&ColorProfile> {
        self.color_profiles.iter().find(|profile| profile.id == id)
    }

    /// Replaces the profile with the same id, or creates one if there's no id.
    pub fn put_color_profile(
        &mut self,
        id: Option<&str>,
        name: &str,
        color: ColorAdjust,
        vibrance: f64,
    ) -> ColorProfile {
        let name = name.trim();
        let name =
            if name.is_empty() { crate::i18n::t("Sans nom", "Untitled") } else { name.chars().take(60).collect() };

        let profile = ColorProfile {
            id: id.map(str::to_string).unwrap_or_else(|| {
                let next = self
                    .color_profiles
                    .iter()
                    .filter_map(|p| p.id.strip_prefix('p').and_then(|n| n.parse::<u32>().ok()))
                    .max()
                    .unwrap_or(0)
                    + 1;
                format!("p{next}")
            }),
            name,
            color,
            vibrance: if vibrance.is_finite() { vibrance.clamp(0.0, 100.0) } else { 50.0 },
        };

        match self.color_profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(existing) => *existing = profile.clone(),
            None => self.color_profiles.push(profile.clone()),
        }
        profile
    }

    /// Deletes the profile and unlinks it from games using it.
    pub fn remove_color_profile(&mut self, id: &str) {
        self.color_profiles.retain(|p| p.id != id);
        for game in std::iter::once(&mut self.games.global).chain(self.games.per_game.values_mut()) {
            if game.color_profile.as_deref() == Some(id) {
                game.color_profile = None;
            }
        }
    }

    /// Profile this screen currently matches. `Some(None)` for defaults, `None`
    /// when the current colors aren't in any profile.
    pub fn active_profile(&self, output: &str) -> Option<Option<&ColorProfile>> {
        let saved = self.outputs.get(output).cloned().unwrap_or_default();
        let vibrance = saved.vibrance.unwrap_or(50.0);

        if saved.color.is_neutral() && (vibrance - 50.0).abs() < 0.5 {
            return Some(None);
        }

        self.color_profiles
            .iter()
            .find(|p| p.color.approx_eq(&saved.color) && (p.vibrance - vibrance).abs() < 0.5)
            .map(Some)
    }

    /// Screen colors for games: the first tuned screen (gaming PCs usually have
    /// one), neutral otherwise. Curves + vibrance.
    pub fn screen_colors(&self) -> (ColorAdjust, f64) {
        self.outputs
            .values()
            .find(|o| !o.color.is_neutral() || o.vibrance.is_some_and(|v| (v - 50.0).abs() > f64::EPSILON))
            .map_or((ColorAdjust::default(), 50.0), |o| (o.color, o.vibrance.unwrap_or(50.0)))
    }

    pub fn path() -> PathBuf {
        crate::paths::config_dir().join("settings.json")
    }

    /// Saved settings, or defaults if the file is missing or broken. Never errors,
    /// the game launcher depends on it.
    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    /// Write next to it then rename, so a game launching at the same time reads the
    /// old or new file, never a half-written one. Temp file is per process
    /// (window and service both write).
    fn save_to(&self, path: &Path) -> CoreResult<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }

        let temporary = path.with_extension(format!("json.{}.new", std::process::id()));
        fs::write(&temporary, serde_json::to_string_pretty(self).expect("settings serialize") + "\n")?;
        fs::rename(&temporary, path)?;
        Ok(())
    }

    /// Read, change and write back under a file lock, so two writes at once
    /// (colors + vibrance, window + session service) never wipe each other.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Settings) -> T) -> CoreResult<T> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }

        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
        lock.lock()?;

        let mut settings = Self::load_from(path);
        let result = change(&mut settings);
        settings.save_to(path)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_profiles_are_created_replaced_and_unlinked() {
        let mut settings = Settings::default();
        let warm = settings.put_color_profile(None, "  Arc Raiders ", ColorAdjust::default(), 70.0);
        let cold = settings.put_color_profile(None, "", ColorAdjust::default(), 300.0);
        assert_eq!((warm.id.as_str(), warm.name.as_str()), ("p1", "Arc Raiders"));
        assert_eq!(cold.id, "p2");
        assert_eq!(cold.vibrance, 100.0);
        assert!(!cold.name.is_empty());

        settings.put_color_profile(Some("p1"), "Arc Raiders night", ColorAdjust::default(), 60.0);
        assert_eq!(settings.color_profiles.len(), 2);
        assert_eq!(settings.color_profile("p1").unwrap().name, "Arc Raiders night");

        settings.games.per_game.entry(1808500).or_default().color_profile = Some("p1".into());
        settings.games.global.color_profile = Some("p1".into());
        settings.remove_color_profile("p1");
        assert!(settings.color_profile("p1").is_none());
        assert_eq!(settings.games.per_game[&1808500].color_profile, None);
        assert_eq!(settings.games.global.color_profile, None);
        assert_eq!(settings.put_color_profile(None, "New", ColorAdjust::default(), 50.0).id, "p3");
    }

    #[test]
    fn screen_shows_which_profile_it_has() {
        let mut settings = Settings::default();
        let guide = ColorAdjust::all(Channel { brightness: 52.0, contrast: 47.0, gamma: 1.47 });
        let profile = settings.put_color_profile(None, "Guide", guide, 62.0);
        assert_eq!(settings.active_profile("DP-1"), Some(None));

        let screen = settings.outputs.entry("DP-1".into()).or_default();
        screen.color = ColorAdjust::all(Channel { gamma: 1.470_000_000_1, ..guide.red });
        screen.vibrance = Some(62.0);
        assert_eq!(settings.active_profile("DP-1"), Some(Some(&profile)));

        settings.outputs.get_mut("DP-1").unwrap().vibrance = Some(70.0);
        assert_eq!(settings.active_profile("DP-1"), None);
        // file from before the tray icon existed: icon is shown
        let old: Settings = serde_json::from_str(r#"{"version": 1}"#).unwrap();
        assert!(old.tray);
        // old answer about report sharing: read without error, never written anew
        let shared: Settings = serde_json::from_str(r#"{"version": 1, "shareReports": true}"#).unwrap();
        assert_eq!(shared.share_reports, Some(true));
        assert!(!serde_json::to_string(&Settings::default()).unwrap().contains("shareReports"));
    }
    use crate::color::curve::Channel;

    #[test]
    fn round_trip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last1-panel/settings.json");
        assert_eq!(Settings::load_from(&path), Settings::default());

        let mut settings = Settings::default();
        settings.outputs.insert(
            "DP-1".into(),
            OutputSettings {
                description: "Dell AW2723DF".into(),
                color: ColorAdjust::all(Channel { brightness: 52.0, contrast: 55.0, gamma: 1.1 }),
                vibrance: Some(70.0),
                previous_profile: None,
            },
        );
        Settings::update(&path, |saved| *saved = settings.clone()).unwrap();
        assert_eq!(Settings::load_from(&path), settings);
    }

    #[test]
    fn concurrent_updates_keep_every_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    Settings::update(&path, |s| {
                        s.outputs.entry(format!("DP-{i}")).or_default().vibrance = Some(f64::from(i));
                    })
                    .unwrap();
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(Settings::load_from(&path).outputs.len(), 8);
    }

    #[test]
    fn broken_or_partial_files_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        // file from a newer version with unknown keys: the rest still loads
        fs::write(&path, r#"{"version": 2, "outputs": {"HDMI-A-1": {"vibrance": 60}}, "later": true}"#).unwrap();
        let settings = Settings::load_from(&path);
        assert_eq!(settings.outputs["HDMI-A-1"].vibrance, Some(60.0));
        assert_eq!(settings.outputs["HDMI-A-1"].color, ColorAdjust::default());
    }
}
