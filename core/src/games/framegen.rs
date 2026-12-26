//! Frame generation (the Vulkan layer in framegen/, based on afmf-linux).
//! Testers only for now, and off by default: they turn it on in Games, for
//! one game or all of them. One log per run, summed up in the diagnostic
//! so it shows up in their reports.
//!
//! It's an explicit layer: `VK_LOADER_LAYERS_ENABLE` puts it under the implicit
//! ones (MangoHud, vkBasalt, Steam overlay), and an unknown name doesn't stop
//! the game from starting.

use super::profile::GameProfile;
use crate::display::model::Output;
use crate::i18n::{semicolon, t};
use crate::paths;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

/// Vulkan loader var that turns layers on by name.
pub const LOADER_ENABLE: &str = "VK_LOADER_LAYERS_ENABLE";

/// Tester PC: flagged by go-to-linux only (`/var/lib/gtl/testeur`, from the
/// account's tester role on last1.fun). A player can't make themselves one.
pub fn tester(gtl_state: &Path) -> bool {
    gtl_state.join("testeur").exists()
}

/// Layer manifest, from the package or the AppImage.
pub fn installed(data_home: &Path) -> bool {
    Path::new("/usr/share/vulkan/explicit_layer.d").join(paths::FRAMEGEN_LAYER).is_file()
        || data_home.join("vulkan/explicit_layer.d").join(paths::FRAMEGEN_LAYER).is_file()
}

/// lsfg-vk (Lossless Scaling on Linux) installed. Its implicit layer already
/// generates frames, ours on top would fight it (afmf-linux warns about it:
/// present gets stuck).
pub fn lsfg_installed(data_home: &Path) -> bool {
    let has_lsfg = |dir: &Path| {
        fs::read_dir(dir).ok().is_some_and(|entries| {
            entries.flatten().any(|e| {
                // lsfg-vk's manifest is "VkLayer_LS_frame_generation.json"
                let name = e.file_name().to_string_lossy().to_lowercase();
                name.contains("lsfg") || name.contains("ls_frame_generation")
            })
        })
    };
    ["/usr/share/vulkan/implicit_layer.d", "/etc/vulkan/implicit_layer.d"].iter().any(|d| has_lsfg(Path::new(d)))
        || has_lsfg(&data_home.join("vulkan/implicit_layer.d"))
}

/// Test run logs (keeps 30).
pub fn log_dir(data_home: &Path) -> PathBuf {
    data_home.join("last1-panel/framegen")
}

/// Game runs inside gamescope. The layer only generates in the game, not in
/// the compositor, which gets the same var.
pub fn under_gamescope(command: &[String]) -> bool {
    command.iter().any(|arg| Path::new(arg).file_name().is_some_and(|name| name == "gamescope"))
}

/// NVIDIA driver var that turns on Smooth Motion (its frame gen).
pub const SMOOTH_MOTION: &str = "NVPRESENT_ENABLE_SMOOTH_MOTION";

/// Why the layer isn't used for a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Off {
    /// Not a tester: nothing changes.
    NotTester,
    /// Layer missing (package or AppImage without it).
    NotInstalled,
    /// Off for this game (or for all games).
    Disabled,
    /// Smooth Motion already generates frames. Never two generators.
    SmoothMotion,
    /// lsfg-vk (Lossless Scaling) installed. Never two generators.
    Lsfg,
    /// The game's screen has no room for more frames ([`SLOW_SCREEN_HZ`]).
    SlowScreen,
}

/// Up to this refresh rate, frame gen can't bring anything. With vertical sync each added
/// frame takes a refresh from the game's own, which ends up at half the screen's rate, and
/// under 40 fps the layer stops (`min_fps` in framegen/src/config.c).
pub const SLOW_SCREEN_HZ: u32 = 80;

/// Smooth Motion on for this launch, from our vars (`env`) or the player's.
pub fn smooth_motion(env: &[(String, String)], existing: impl Fn(&str) -> Option<String>) -> bool {
    let on = |v: &str| !v.trim().is_empty() && v.trim() != "0";
    env.iter().any(|(name, value)| name == SMOOTH_MOTION && on(value))
        || existing(SMOOTH_MOTION).is_some_and(|v| on(&v))
}

/// Layer for this game: only for a tester who turned it on (this game or all),
/// layer installed, no other generator (lsfg-vk, Smooth Motion). No setting
/// means off (it froze on a tester's AMD PC back when it was on by default).
/// Then its screen has a say: [`room_for_more`].
pub fn decide(
    profile: &GameProfile,
    tester: bool,
    installed: bool,
    lsfg: bool,
    smooth_motion: bool,
) -> Result<(), Off> {
    if !tester {
        Err(Off::NotTester)
    } else if !installed {
        Err(Off::NotInstalled)
    } else if profile.frame_generation != Some(true) {
        Err(Off::Disabled)
    } else if lsfg {
        Err(Off::Lsfg)
    } else if smooth_motion {
        Err(Off::SmoothMotion)
    } else {
        Ok(())
    }
}

/// Can the game's screen show more than the game's own frames? (`None`: rate unknown, the
/// layer finds out by itself if it slows the game down)
pub fn room_for_more(refresh_hz: Option<u32>) -> Result<(), Off> {
    if refresh_hz.is_some_and(|hz| hz <= SLOW_SCREEN_HZ) { Err(Off::SlowScreen) } else { Ok(()) }
}

/// Launch vars for the decision. Layer vars (`log`: run log) when it
/// applies. Otherwise none, and if it's off by setting, another generator or the
/// screen, its name gets pulled from the player's `VK_LOADER_LAYERS_ENABLE`.
/// Not a tester: nothing changes.
pub fn launch_environment(
    env: &mut Vec<(String, String)>,
    existing: impl Fn(&str) -> Option<String>,
    decision: Result<(), Off>,
    log: Option<&Path>,
    gamescope: bool,
    refresh_hz: Option<u32>,
) {
    if decision == Err(Off::NotTester) {
        return;
    }

    env.retain(|(name, _)| !name.starts_with("LAST1_FG_") && name != LOADER_ENABLE);

    match decision {
        Ok(()) => {
            if let Some(log) = log {
                env.extend(environment(&existing, log, gamescope, refresh_hz));
            }
        }
        Err(Off::Disabled | Off::SmoothMotion | Off::Lsfg | Off::SlowScreen) => {
            if let Some(list) = existing(LOADER_ENABLE)
                && list.split(',').any(|layer| layer.trim() == paths::FRAMEGEN_LAYER_NAME)
            {
                let kept: Vec<&str> =
                    list.split(',').filter(|layer| layer.trim() != paths::FRAMEGEN_LAYER_NAME).collect();
                env.push((LOADER_ENABLE.into(), kept.join(",")));
            }
        }
        Err(_) => {}
    }
}

fn refresh_hz(output: &Output) -> Option<u32> {
    output.current_mode.as_ref().map(|m| m.refresh_hz().round() as u32).filter(|hz| *hz > 0)
}

/// The main screen (Plasma always has one, Hyprland once the player picked it).
fn main_screen<'a>(on: &[&'a Output]) -> Option<&'a Output> {
    let mut main = on.iter().filter(|o| o.is_main());
    main.next().filter(|_| main.next().is_none()).copied()
}

/// Refresh rate of the screen the game opens on, for the layer: the main one, else the one
/// `in_use` (its name, only asked with several), else the slowest (never more frames than
/// the screen can show). `None`: unknown, layer stays at 2x.
pub fn screen_refresh_hz(outputs: &[Output], in_use: impl FnOnce() -> Option<String>) -> Option<u32> {
    let on: Vec<&Output> = outputs.iter().filter(|o| o.enabled).collect();
    let named = |name: String| on.iter().find(|o| o.name == name).copied();
    match main_screen(&on).or_else(|| if on.len() > 1 { in_use().and_then(named) } else { None }) {
        Some(screen) => refresh_hz(screen),
        None => on.iter().map(|o| refresh_hz(o)).collect::<Option<Vec<u32>>>()?.into_iter().min(),
    }
}

/// No screen for frame gen on this PC: the main one is too slow, or they all are. Its refresh
/// rate, to tell the player why.
pub fn slow_screens(outputs: &[Output]) -> Option<u32> {
    let on: Vec<&Output> = outputs.iter().filter(|o| o.enabled).collect();
    let hz = match main_screen(&on) {
        Some(main) => refresh_hz(main),
        None => on.iter().map(|o| refresh_hz(o)).collect::<Option<Vec<u32>>>()?.into_iter().max(),
    };
    hz.filter(|_| room_for_more(hz).is_err())
}

/// Vars that turn the layer on for this game, logging to `log_file`.
/// Layer vars are always ours, never inherited. With `refresh_hz` known it
/// can go up to 3x, switching from 2x to 3x when the screen has room for it.
pub fn environment(
    existing: impl Fn(&str) -> Option<String>,
    log_file: &Path,
    gamescope: bool,
    refresh_hz: Option<u32>,
) -> Vec<(String, String)> {
    let enable = match existing(LOADER_ENABLE).filter(|v| !v.trim().is_empty()) {
        Some(list) if list.split(',').any(|layer| layer.trim() == paths::FRAMEGEN_LAYER_NAME) => list,
        Some(list) => format!("{list},{}", paths::FRAMEGEN_LAYER_NAME),
        None => paths::FRAMEGEN_LAYER_NAME.to_string(),
    };

    let mut vars = vec![
        (LOADER_ENABLE.into(), enable),
        ("LAST1_FG_LOG".into(), "2".into()),
        ("LAST1_FG_LOG_FILE".into(), log_file.display().to_string()),
        ("LAST1_FG_GAMESCOPE".into(), if gamescope { "1" } else { "0" }.into()),
    ];
    if let Some(hz) = refresh_hz {
        vars.push(("LAST1_FG_MULTIPLIER".into(), "3".into()));
        vars.push(("LAST1_FG_REFRESH_HZ".into(), hz.to_string()));
    }
    vars
}

/// Log for the run starting now: `<game>-<time>.log`. Oldest ones go past 30.
pub fn new_log(dir: &Path, game: &str, now: i64) -> Option<PathBuf> {
    fs::create_dir_all(dir).ok()?;
    let mut logs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .collect();
    logs.sort();
    while logs.len() >= 30 {
        let _ = fs::remove_file(logs.remove(0));
    }
    Some(dir.join(format!("{now:012}-{}.log", log_name(game))))
}

/// Game name as written in its log file names.
fn log_name(game: &str) -> String {
    game.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(40).collect()
}

/// Session logs, oldest first: (time, game, path).
fn logs(dir: &Path) -> Vec<(i64, String, PathBuf)> {
    let mut logs: Vec<(i64, String, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?.to_string();
            let (when, game) = stem.split_once('-')?;
            Some((when.parse().ok()?, game.to_string(), p))
        })
        .collect();
    logs.sort();
    logs
}

/// What the layer did during a run, for the app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastGame {
    /// Game (Steam id, or program name).
    pub game: String,
    /// Session start (unix seconds).
    pub when: i64,
    /// Layer loaded (log not empty).
    pub loaded: bool,
    /// Session over: total presented frames, and how many were generated.
    pub presents: Option<u64>,
    pub generated: Option<u64>,
    /// Why it held back (layer's own text).
    pub held_back: Option<String>,
    /// First warning (layer's own text).
    pub alert: Option<String>,
}

fn read_game(when: i64, game: String, path: &Path) -> Option<LastGame> {
    let text = fs::read_to_string(path).ok()?;
    let body = |line: &str| line.split_once("] ").map(|(_, b)| b.trim().to_string()).unwrap_or_default();
    let number = |text: &str, after: &str| -> Option<u64> {
        text.split_once(after)?.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
    };
    // "swapchain 0x... destroyed after 9000 presents: 4400 generated, ...":
    // the last swapchain destroyed is the one from the end of the run
    let destroyed = text.lines().rfind(|l| l.contains("destroyed after"));
    Some(LastGame {
        game,
        when,
        loaded: !text.trim().is_empty(),
        presents: destroyed.and_then(|l| number(l, "destroyed after ")),
        generated: destroyed.and_then(|l| number(l, "presents: ")),
        held_back: text.lines().find(|l| l.contains("pass-through") || l.contains("unavailable")).map(body),
        alert: text
            .lines()
            .find(|l| l.contains("[last1-framegen warn]") || l.contains("[last1-framegen error]"))
            .map(body),
    })
}

/// Last test run of each game.
pub fn last_games(dir: &Path) -> Vec<LastGame> {
    let mut out: Vec<LastGame> = Vec::new();
    for (when, game, path) in logs(dir).into_iter().rev() {
        if !out.iter().any(|g| g.game == game)
            && let Some(last) = read_game(when, game, &path)
        {
            out.push(last);
        }
    }
    out
}

/// Last test run of this game.
pub fn last_game(dir: &Path, game: &str) -> Option<LastGame> {
    let name = log_name(game);
    let (when, game, path) = logs(dir).into_iter().rev().find(|(_, g, _)| *g == name)?;
    read_game(when, game, &path)
}

/// Last test run summed up for the diagnostic: what the layer did
/// (generated / presented) or why it held back, plus its first warning.
/// `None`: no test run yet.
pub fn summary(dir: &Path) -> Option<String> {
    let mut logs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .collect();
    logs.sort();

    let last = logs.pop()?;
    let text = fs::read_to_string(&last).ok()?;
    let game = last
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.split_once('-'))
        .map(|(_, g)| g.to_string())
        .unwrap_or_default();
    let body = |line: &str| line.split_once("] ").map(|(_, b)| b.trim().to_string()).unwrap_or_default();
    // "swapchain 0x... destroyed after 9000 presents: 4400 generated, 100 skipped (...)"
    let destroyed: Vec<String> = text
        .lines()
        .filter(|l| l.contains("destroyed after"))
        .map(|l| body(l).split_once(" destroyed ").map(|(_, r)| r.to_string()).unwrap_or_default())
        .collect();
    let off = text.lines().find(|l| l.contains("pass-through") || l.contains("unavailable")).map(body);
    let alert =
        text.lines().find(|l| l.contains("[last1-framegen warn]") || l.contains("[last1-framegen error]")).map(body);

    let mut parts = vec![game];
    match destroyed.last() {
        Some(last) => parts.push(last.clone()),
        None if text.trim().is_empty() => {
            parts.push(t("couche pas chargée (journal vide)", "layer not loaded (empty log)"))
        }
        None => parts.push(t("partie en cours ou arrêtée net", "game still running or cut short")),
    }
    if let Some(off) = off {
        parts.push(off);
    }
    if let Some(alert) = alert.filter(|a| Some(a) != parts.last()) {
        parts.push(alert);
    }

    let mut out = parts.join(" — ");
    if out.chars().count() > 400 {
        out = out.chars().take(399).collect::<String>() + "…";
    }
    Some(out)
}

/// Tool settings the player set up on their own (often through GOverlay):
/// lsfg-vk (Lossless Scaling), MangoHud, vkBasalt. For testers, to compare
/// ours with theirs. Values only, no comments or personal paths, 400 chars per tool.
pub fn player_tools(config_home: &Path) -> Vec<(String, String)> {
    let files = [
        ("lsfg-vk", "lsfg-vk/conf.toml"),
        ("MangoHud", "MangoHud/MangoHud.conf"),
        ("vkBasalt", "vkBasalt/vkBasalt.conf"),
        ("GOverlay", "goverlay/goverlay.conf"),
    ];
    let home = paths::home_dir().display().to_string();
    files
        .iter()
        .filter_map(|(name, rel)| {
            let text = fs::read_to_string(config_home.join(rel)).ok()?;
            let mut lines: Vec<String> = text
                .lines()
                .map(|l| l.split('#').next().unwrap_or_default().trim())
                .filter(|l| !l.is_empty())
                .map(|l| l.replace(&home, "~").split_whitespace().collect::<Vec<_>>().join(" "))
                .collect();
            // fps related stuff first, the rest might get cut
            lines.sort_by_key(|l| !["fps_limit", "vsync", "gl_vsync"].iter().any(|key| l.starts_with(key)));
            if lines.is_empty() {
                return None;
            }
            let mut value = lines.join(semicolon());
            if value.chars().count() > 400 {
                value = value.chars().take(399).collect::<String>() + "…";
            }
            Some((t(&format!("Réglages du joueur : {name}"), &format!("Player's settings: {name}")), value))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_enabled_once_after_the_users_layers() {
        let log = Path::new("/home/a/.local/share/last1-panel/framegen/1-g.log");
        let none = environment(|_| None, log, false, None);
        assert_eq!(none[0], (LOADER_ENABLE.to_string(), "VK_LAYER_LAST1_framegen".to_string()));
        assert_eq!(none[3].1, "0");
        let mine = environment(|n| (n == LOADER_ENABLE).then(|| "VK_LAYER_foo".to_string()), log, true, None);
        assert_eq!(mine[0].1, "VK_LAYER_foo,VK_LAYER_LAST1_framegen");
        assert_eq!(mine[3].1, "1");
        let again =
            environment(|n| (n == LOADER_ENABLE).then(|| "VK_LAYER_LAST1_framegen".to_string()), log, false, None);
        assert_eq!(again[0].1, "VK_LAYER_LAST1_framegen");
        assert!(under_gamescope(&["/usr/bin/gamescope".into(), "-W".into(), "--".into(), "game".into()]));
        assert!(!under_gamescope(&["/games/proton".into(), "waitforexitandrun".into()]));
    }

    #[test]
    fn last_test_game_summed_up() {
        let dir = tempfile::tempdir().unwrap();
        assert!(summary(dir.path()).is_none());
        let first = new_log(dir.path(), "ARC Raiders", 100).unwrap();
        fs::write(&first, "").unwrap();
        assert!(summary(dir.path()).unwrap().contains("couche pas chargée"));
        let second = new_log(dir.path(), "ARC Raiders", 200).unwrap();
        fs::write(
            &second,
            "[last1-framegen info] device 0x1: layer queue on family 2 (normal priority)\n\
             [last1-framegen warn] swapchain 0x2: replaced by a new swapchain; pass-through from now on\n\
             [last1-framegen info] swapchain 0x3 destroyed after 9000 presents: 4400 generated, 100 skipped (100 no free image, 0 no history, 0 held back by the governor)\n",
        )
        .unwrap();
        let text = summary(dir.path()).unwrap();
        assert!(text.starts_with("ARC_Raiders — after 9000 presents: 4400 generated"), "{text}");
        assert!(text.contains("replaced by a new swapchain"), "{text}");
        for i in 0..40 {
            fs::write(new_log(dir.path(), "g", 300 + i).unwrap(), "").unwrap();
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 30);
    }

    fn var(vars: &[(String, String)], name: &str) -> Option<String> {
        vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }

    #[test]
    fn layer_follows_the_game_setting() {
        let on = GameProfile { frame_generation: Some(true), ..Default::default() };
        let off = GameProfile { frame_generation: Some(false), ..Default::default() };
        // off by default, even for testers, only the setting turns it on
        assert_eq!(decide(&GameProfile::default(), true, true, false, false), Err(Off::Disabled));
        assert_eq!(decide(&on, true, true, false, false), Ok(()));
        assert_eq!(decide(&off, true, true, false, false), Err(Off::Disabled));
        // on for all games, off for this one: the game wins
        let global = GameProfile { frame_generation: Some(true), ..Default::default() };
        assert_eq!(decide(&GameProfile::default().merged_over(&global), true, true, false, false), Ok(()));
        assert_eq!(decide(&off.merged_over(&global), true, true, false, false), Err(Off::Disabled));
        // not a tester, or layer missing (package, AppImage): never
        assert_eq!(decide(&on, false, true, false, false), Err(Off::NotTester));
        assert_eq!(decide(&on, true, false, false, false), Err(Off::NotInstalled));
        // lsfg-vk or Smooth Motion: never two generators
        assert_eq!(decide(&on, true, true, true, false), Err(Off::Lsfg));
        assert_eq!(decide(&on, true, true, false, true), Err(Off::SmoothMotion));

        let log = Path::new("/home/a/.local/share/last1-panel/framegen/1-g.log");
        let mut env = vec![("DXVK_HDR".to_string(), "1".to_string())];
        launch_environment(&mut env, |_| None, Ok(()), Some(log), false, None);
        assert_eq!(var(&env, LOADER_ENABLE).as_deref(), Some("VK_LAYER_LAST1_framegen"));
        assert_eq!(var(&env, "LAST1_FG_LOG_FILE").as_deref(), Some(log.to_str().unwrap()));
        assert_eq!(var(&env, "DXVK_HDR").as_deref(), Some("1"));

        // no room on the screen: 42 fps instead of 60 (measured), so never there
        for hz in [59, 60, 75, 80] {
            assert_eq!(room_for_more(Some(hz)), Err(Off::SlowScreen));
        }
        for hz in [Some(90), Some(120), Some(144), None] {
            assert_eq!(room_for_more(hz), Ok(()));
        }

        // off: no layer vars at all
        for decision in
            [Err(Off::Disabled), Err(Off::SmoothMotion), Err(Off::Lsfg), Err(Off::SlowScreen), Err(Off::NotInstalled)]
        {
            let mut env = vec![("DXVK_HDR".to_string(), "1".to_string())];
            launch_environment(&mut env, |_| None, decision, Some(log), false, None);
            assert_eq!(env, [("DXVK_HDR".to_string(), "1".to_string())], "{decision:?}");
        }
        // player's own VK_LOADER_LAYERS_ENABLE: keep their layers, drop ours when off
        let user = |n: &str| (n == LOADER_ENABLE).then(|| "VK_LAYER_foo,VK_LAYER_LAST1_framegen".to_string());
        for off in [Off::Disabled, Off::SlowScreen] {
            let mut env = Vec::new();
            launch_environment(&mut env, user, Err(off), None, false, None);
            assert_eq!(env, [(LOADER_ENABLE.to_string(), "VK_LAYER_foo".to_string())]);
        }
        let mut env = Vec::new();
        launch_environment(
            &mut env,
            |n| (n == LOADER_ENABLE).then(|| "VK_LAYER_foo".to_string()),
            Err(Off::Disabled),
            None,
            false,
            None,
        );
        assert!(env.is_empty(), "player list without ours: left alone");
        // not a tester: nothing changes, not even their list
        let mut env = Vec::new();
        launch_environment(&mut env, user, Err(Off::NotTester), None, false, None);
        assert!(env.is_empty());
        // gamescope: the layer gets told
        let mut env = Vec::new();
        launch_environment(&mut env, |_| None, Ok(()), Some(log), true, None);
        assert_eq!(var(&env, "LAST1_FG_GAMESCOPE").as_deref(), Some("1"));
        assert_eq!(var(&env, "LAST1_FG_MULTIPLIER"), None, "unknown screen: 2x like before");
        // known screen: layer can go 3x, at its refresh rate
        let mut env = Vec::new();
        launch_environment(&mut env, |_| None, Ok(()), Some(log), false, Some(180));
        assert_eq!(var(&env, "LAST1_FG_MULTIPLIER").as_deref(), Some("3"));
        assert_eq!(var(&env, "LAST1_FG_REFRESH_HZ").as_deref(), Some("180"));
    }

    #[test]
    fn the_games_screen_is_the_main_one_then_the_one_in_use() {
        use crate::display::model::{Mode, tests::output};
        let screen = |name: &str, hz: f64, primary: bool, enabled: bool| {
            let mut o = output(name, 0, 2560, 1440, 1.0);
            o.current_mode = Some(Mode::new(2560, 1440, hz));
            o.primary = primary;
            o.enabled = enabled;
            o
        };
        let asked = || -> Option<String> { panic!("nothing to ask") };
        assert_eq!(screen_refresh_hz(&[], asked), None);
        assert_eq!(screen_refresh_hz(&[screen("DP-1", 179.96, false, true)], asked), Some(180));
        // primary screen, even if it's the fastest
        let two = [screen("eDP-1", 60.0, false, true), screen("DP-1", 240.0, true, true)];
        assert_eq!(screen_refresh_hz(&two, asked), Some(240));
        assert_eq!(slow_screens(&two), None);
        // no primary (Hyprland): the one in use, not the slow one next to it
        let none = [
            screen("eDP-1", 30.0, false, false),
            screen("DP-1", 165.0, false, true),
            screen("DP-2", 60.0, false, true),
        ];
        assert_eq!(screen_refresh_hz(&none, || Some("DP-1".into())), Some(165));
        assert_eq!(screen_refresh_hz(&none, || Some("DP-2".into())), Some(60));
        assert_eq!(slow_screens(&none), None, "it can still open on the fast one");
        // one stands in for the main screen nobody picked: the same
        let mut stand_in = none.clone();
        (stand_in[2].primary, stand_in[2].primary_by_default) = (true, true);
        assert_eq!(screen_refresh_hz(&stand_in, || Some("DP-1".into())), Some(165));
        assert_eq!(slow_screens(&stand_in), None);
        // no answer: the slowest, ignoring the disabled one
        assert_eq!(screen_refresh_hz(&none, || None), Some(60));
        // the window says why only when no game could have it
        assert_eq!(slow_screens(&[screen("DP-1", 59.94, false, true), screen("DP-2", 75.0, false, true)]), Some(75));
        assert_eq!(slow_screens(&[screen("DP-1", 60.0, true, true), screen("DP-2", 144.0, false, true)]), Some(60));
        assert_eq!(slow_screens(&[]), None);
    }

    #[test]
    fn smooth_motion_seen_from_ours_or_the_players() {
        let ours = vec![(SMOOTH_MOTION.to_string(), "1".to_string())];
        assert!(smooth_motion(&ours, |_| None));
        assert!(smooth_motion(&[], |n| (n == SMOOTH_MOTION).then(|| "1".to_string())));
        assert!(!smooth_motion(&[], |n| (n == SMOOTH_MOTION).then(|| "0".to_string())));
        assert!(!smooth_motion(&[], |_| None));
    }

    #[test]
    fn last_game_of_each_game() {
        let dir = tempfile::tempdir().unwrap();
        assert!(last_game(dir.path(), "1808500").is_none());
        fs::write(new_log(dir.path(), "1808500", 100).unwrap(), "").unwrap();
        fs::write(
            new_log(dir.path(), "1808500", 200).unwrap(),
            "[last1-framegen info] swapchain 0x3 destroyed after 9000 presents: 4400 generated, 100 skipped (100 no free image, 0 no history, 0 held back by the governor)\n",
        )
        .unwrap();
        fs::write(
            new_log(dir.path(), "730", 300).unwrap(),
            "[last1-framegen info] swapchain 0x1: pass-through (surface capabilities unavailable)\n",
        )
        .unwrap();
        let arc = last_game(dir.path(), "1808500").unwrap();
        assert_eq!((arc.when, arc.loaded, arc.presents, arc.generated), (200, true, Some(9000), Some(4400)));
        assert_eq!(arc.held_back, None);
        let cs = last_game(dir.path(), "730").unwrap();
        assert_eq!(cs.held_back.as_deref(), Some("swapchain 0x1: pass-through (surface capabilities unavailable)"));
        assert_eq!(cs.presents, None);
        let all = last_games(dir.path());
        assert_eq!(all.iter().map(|g| g.game.as_str()).collect::<Vec<_>>(), ["730", "1808500"]);
        // layer not loaded: empty log
        fs::write(new_log(dir.path(), "730", 400).unwrap(), "").unwrap();
        assert!(!last_game(dir.path(), "730").unwrap().loaded);
    }

    #[test]
    fn lsfg_vk_is_found_by_its_layer_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let layers = dir.path().join("vulkan/implicit_layer.d");
        fs::create_dir_all(&layers).unwrap();
        fs::write(layers.join("MangoHud.x86_64.json"), "{}").unwrap();
        assert!(!lsfg_installed(dir.path()));
        fs::write(layers.join("VkLayer_LS_frame_generation.json"), "{}").unwrap();
        assert!(lsfg_installed(dir.path()));
    }

    #[test]
    fn players_own_tool_settings_are_summed_up() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lsfg-vk")).unwrap();
        fs::write(
            dir.path().join("lsfg-vk/conf.toml"),
            "version = 2\n# commentaire\n[[profile]]\nactive_in = \"PioneerGame.exe\"\nmultiplier = 2\nflow_scale = 0.8\n",
        )
        .unwrap();
        let tools = player_tools(dir.path());
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].0, "Réglages du joueur : lsfg-vk");
        assert_eq!(
            tools[0].1,
            "version = 2 ; [[profile]] ; active_in = \"PioneerGame.exe\" ; multiplier = 2 ; flow_scale = 0.8"
        );
        // MangoHud: fps cap goes first so the cut keeps it
        fs::create_dir_all(dir.path().join("MangoHud")).unwrap();
        fs::write(dir.path().join("MangoHud/MangoHud.conf"), "legacy_layout=0\nfont_size=24\nfps_limit=185\n").unwrap();
        let tools = player_tools(dir.path());
        assert_eq!(tools[1].1, "fps_limit=185 ; legacy_layout=0 ; font_size=24");
    }
}
