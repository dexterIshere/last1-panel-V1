//! Settings kept across logins (~/.config/last1-panel/settings.json).
//!
//! Stuff the tools already persist themselves isn't copied here (Plasma displays,
//! LACT config). Only what we reapply at login (vibrance), restore on the way out
//! (original ICC profile), and game settings read on every launch.

use crate::color::curve::ColorAdjust;
use crate::display::ProfileState;
use crate::display::model::Output;
use crate::error::CoreResult;
use crate::games::profile::GameProfile;
use crate::player_file;
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
    /// The player picked the main screen here: games that would guess theirs
    /// are told (games/launch.rs). Which one it is stays with the desktop.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub main_screen_picked: bool,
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
            main_screen_picked: false,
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

    /// The main screen, once the player picked one here and has several on.
    pub fn main_screen<'a>(&self, screens: &'a [Output]) -> Option<&'a Output> {
        let several = screens.iter().filter(|screen| screen.enabled).count() > 1;
        screens.iter().find(|screen| self.main_screen_picked && several && screen.enabled && screen.is_main())
    }

    /// Colors of the screen a game shows up on, curves + vibrance: the main one,
    /// else the first tuned one (gaming PCs usually have one). A screen
    /// that's off or unplugged doesn't count, `screens` empty if unknown.
    pub fn screen_colors(&self, screens: &[Output]) -> (ColorAdjust, f64) {
        let neutral = (ColorAdjust::default(), 50.0);
        let colors = |saved: &OutputSettings| (saved.color, saved.vibrance.unwrap_or(50.0));
        let tuned =
            |(color, vibrance): &(ColorAdjust, f64)| !color.is_neutral() || (vibrance - 50.0).abs() > f64::EPSILON;
        if screens.is_empty() {
            return self.outputs.values().map(colors).find(tuned).unwrap_or(neutral);
        }

        let shown = |screen: &Output| {
            let (color, vibrance) = self.outputs.get(&screen.name).map_or(neutral, colors);
            // curves wait while the screen is in HDR
            (if screen.hdr == Some(true) { ColorAdjust::default() } else { color }, vibrance)
        };
        let on = screens.iter().filter(|screen| screen.enabled);
        match on.clone().find(|screen| screen.is_main()) {
            Some(main) => shown(main),
            None => on.map(shown).find(tuned).unwrap_or(neutral),
        }
    }

    pub fn path() -> PathBuf {
        crate::paths::config_dir().join("settings.json")
    }

    /// Saved settings: what still reads of a damaged file, defaults without one.
    /// Never errors, the game launcher depends on it.
    pub fn load_from(path: &Path) -> Self {
        player_file::read(path).map(|text| Self::parse(&text).0).unwrap_or_default()
    }

    /// Settings in this text, and whether something in it couldn't be read. One
    /// bad value (a newer version's, a slip by hand) only loses itself.
    fn parse(text: &str) -> (Self, bool) {
        if text.trim().is_empty() {
            return (Self::default(), false);
        }
        if let Ok(settings) = serde_json::from_str(text) {
            return (settings, false);
        }
        let read = |value: &Value| serde_json::from_value::<Settings>(value.clone()).ok();
        let kept = serde_json::from_str(text).ok().and_then(|value| salvage(value, &|part| read(part).is_some()));
        (kept.as_ref().and_then(read).unwrap_or_default(), true)
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    /// Whole or not at all: a game launching at the same time reads the old or
    /// the new file, never a half-written one.
    fn save_to(&self, path: &Path) -> CoreResult<()> {
        let text = serde_json::to_string_pretty(self).expect("settings serialize") + "\n";
        player_file::write(path, &text).map(|_| ())
    }

    /// Read, change and write back under a file lock, so two writes at once
    /// (colors + vibrance, window + session service) never wipe each other. A
    /// damaged file is copied first, one that can't be read is left alone.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Settings) -> T) -> CoreResult<T> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }

        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
        lock.lock()?;

        let (mut settings, damaged) = Self::parse(&player_file::read(path)?);
        if damaged {
            player_file::keep_copy(path)?;
        }
        let result = change(&mut settings);
        settings.save_to(path)?;
        Ok(result)
    }
}

/// Biggest part of `value` that `reads`, leaving out what doesn't.
fn salvage(value: Value, reads: &dyn Fn(&Value) -> bool) -> Option<Value> {
    if reads(&value) {
        return Some(value);
    }
    let kept = match value {
        Value::Object(fields) => {
            let mut kept = serde_json::Map::new();
            for (key, field) in fields {
                let with = |part: &Value| {
                    let mut whole = kept.clone();
                    whole.insert(key.clone(), part.clone());
                    Value::Object(whole)
                };
                if let Some(field) = salvage(field, &|part| reads(&with(part))) {
                    kept.insert(key, field);
                }
            }
            Value::Object(kept)
        }
        Value::Array(items) => {
            let mut kept: Vec<Value> = Vec::new();
            for item in items {
                let with = |part: &Value| Value::Array(kept.iter().chain([part]).cloned().collect());
                if let Some(item) = salvage(item, &|part| reads(&with(part))) {
                    kept.push(item);
                }
            }
            Value::Array(kept)
        }
        _ => return None,
    };
    reads(&kept).then_some(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_undo_the_colors_of_the_screen_they_show_on() {
        use crate::color::curve::Channel;
        use crate::display::model::tests::output;
        let gamma = |gamma| ColorAdjust::all(Channel { gamma, ..Default::default() });
        let mut settings = Settings::default();
        for (name, color) in [("DP-1", gamma(1.1)), ("DP-2", gamma(1.2))] {
            settings.outputs.insert(name.into(), OutputSettings { color, vibrance: Some(60.0), ..Default::default() });
        }
        let screens = [output("DP-1", 0, 2560, 1440, 1.0), output("DP-2", 2560, 2560, 1440, 1.0)];
        assert_eq!(settings.screen_colors(&screens), (gamma(1.1), 60.0));
        assert_eq!(settings.screen_colors(&[]), (gamma(1.1), 60.0), "screens unknown");
        // unplugged, off, or not the main one: its colors aren't on the game
        assert_eq!(settings.screen_colors(&screens[1..]), (gamma(1.2), 60.0));
        let with = |change: fn(&mut [Output])| {
            let mut screens = screens.clone();
            change(&mut screens);
            settings.screen_colors(&screens)
        };
        assert_eq!(with(|screens| screens[0].enabled = false), (gamma(1.2), 60.0));
        assert_eq!(with(|screens| screens[1].primary = true), (gamma(1.2), 60.0));
        let stand_in = |screens: &mut [Output]| (screens[1].primary, screens[1].primary_by_default) = (true, true);
        assert_eq!(with(stand_in), (gamma(1.1), 60.0), "nobody picked it");
        // HDR: the curves wait, vibrance doesn't
        assert_eq!(with(|screens| screens[0].hdr = Some(true)), (ColorAdjust::default(), 60.0));
        assert_eq!(settings.screen_colors(&[output("HDMI-A-1", 0, 1920, 1080, 1.0)]), (ColorAdjust::default(), 50.0));
    }

    #[test]
    fn the_main_screen_counts_once_picked_here() {
        use crate::display::model::tests::output;
        let mut screens = [output("DP-1", 0, 1920, 1080, 1.0), output("DP-2", 1920, 2560, 1440, 1.0)];
        screens[1].primary = true;
        let mut settings = Settings::default();
        // Plasma's own, never touched: games go on as before
        assert_eq!(settings.main_screen(&screens), None);
        assert!(!serde_json::to_string(&settings).unwrap().contains("mainScreen"));
        settings.main_screen_picked = true;
        assert_eq!(settings.main_screen(&screens).map(|s| s.name.as_str()), Some("DP-2"));
        screens[1].primary_by_default = true;
        assert_eq!(settings.main_screen(&screens), None, "it's away, another one stands in");
        assert_eq!(settings.main_screen(&screens[1..]), None);
    }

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

    #[test]
    fn damaged_settings_only_lose_what_is_damaged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let damaged = r#"{"version": 1, "tray": "maybe", "mouse": {"acceleration": false, "speed": 0.2},
            "outputs": {"DP-1": {"vibrance": "strong"}, "DP-2": {"vibrance": 70, "description": 3}},
            "colorProfiles": [{"id": "p1"}, {"id": "p2", "name": "Night", "color": COLOR, "vibrance": 60}]}"#
            .replace("COLOR", &serde_json::to_string(&ColorAdjust::default()).unwrap());
        fs::write(&path, &damaged).unwrap();
        let settings = Settings::load_from(&path);
        assert_eq!(settings.mouse.speed, Some(0.2));
        assert_eq!(settings.outputs["DP-2"].vibrance, Some(70.0));
        assert_eq!(settings.color_profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p2"]);
        assert!(settings.tray);

        // the next change keeps the rest, and a copy of the damaged file
        Settings::update(&path, |s| s.tray = false).unwrap();
        let saved = Settings::load_from(&path);
        assert!(!saved.tray && saved.outputs["DP-2"].vibrance == Some(70.0) && saved.mouse.speed == Some(0.2));
        let copy = dir.path().join("settings.json.last1-panel.bak");
        assert_eq!(fs::read_to_string(&copy).unwrap(), damaged);

        // cut short: nothing left to read, but never without a copy
        fs::write(&path, "{\"version\": 1, \"outp").unwrap();
        Settings::update(&path, |s| s.tray = false).unwrap();
        assert!(dir.path().join("settings.json.last1-panel.2.bak").exists());

        // unreadable (here a folder): refused, never replaced
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(Settings::update(&path, |s| s.tray = false).is_err());
        assert!(path.is_dir());
    }
}
