//! Which screen the running game is on, asked to the desktop: with two screens, the clips
//! have to show the game, not Discord on the other one (clip_recorder.rs).
//! - Hyprland gives each window's process and monitor.
//! - KDE Plasma: KWin's own D-Bus calls (the ones KRunner finds windows with), nothing gets
//!   loaded into KWin. It doesn't say which process a window belongs to, so games are told
//!   by the window class of a Windows program.

use crate::display::model::Output;
use crate::exec::Exec;
use crate::games::running;
use crate::system::desktop::Desktop;
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Class of a Windows game's window: `steam_app_<id>` with Proton, Steam or not (umu:
/// `steam_app_default`), the program's name with plain Wine (`game.exe`).
const PROTON_WINDOW: &str = "steam_app_";
const WINE_WINDOW: &str = ".exe";

/// Windows programs that start games without being one (their name has "launcher"
/// in it otherwise).
const LAUNCHERS: [&str; 10] = [
    "battle.net",
    "eadesktop",
    "galaxyclient",
    "riotclientservices",
    "riotclientux",
    "steam",
    "steamwebhelper",
    "ubisoftconnect",
    "upc",
    "uplaywebcore",
];

fn windows_game(class: &str) -> bool {
    class.starts_with(PROTON_WINDOW) || class.to_lowercase().ends_with(WINE_WINDOW)
}

/// Is this window a game's? By its class, else because Steam launched it: a Linux
/// game's class says nothing (`cs2`, `hl2_linux`). Never a launcher nor a program of
/// the system's (a web page opened by a game). display/hypr_main_screen.lua goes by
/// the same rules.
pub fn is_game(proc_dir: &Path, pid: u64, class: &str) -> bool {
    let class = class.to_lowercase();
    if let Some(program) = class.strip_suffix(WINE_WINDOW) {
        return !LAUNCHERS.contains(&program) && !program.contains("launcher");
    }
    let minecraft = class.strip_prefix("minecraft").map(|rest| rest.strip_prefix('*').unwrap_or(rest));
    let version =
        |rest: &str| rest.strip_prefix(' ').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    let named = class.starts_with(PROTON_WINDOW)
        || matches!(class.as_str(), "gamescope" | "osu!")
        || minecraft.is_some_and(|rest| rest.is_empty() || version(rest));
    let program = fs::read_link(proc_dir.join(pid.to_string()).join("exe")).unwrap_or_default();
    let system = ["/usr", "/opt", "/app", "/snap"].iter().any(|folder| program.starts_with(folder));
    named || !system && !class.contains("launcher") && launched_by_steam(proc_dir, pid)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spot {
    /// Monitor name, "DP-1".
    pub screen: String,
    /// The game's own window is there. If not, it's only the screen in use right now (game
    /// still loading, or not from Proton on Plasma).
    pub seen: bool,
}

/// More than one screen plugged in? With a single one there's nothing to ask.
pub fn several(sys: &Path) -> bool {
    let plugged = |entry: &fs::DirEntry| {
        fs::read_to_string(entry.path().join("status")).is_ok_and(|status| status.trim() == "connected")
    };
    fs::read_dir(sys.join("class/drm")).into_iter().flatten().flatten().filter(plugged).count() > 1
}

/// The game's screen. `outputs`: screens and their place on the desktop (Plasma only).
pub fn find(exec: &dyn Exec, desktop: Desktop, proc_dir: &Path, outputs: &[Output]) -> Option<Spot> {
    if desktop == Desktop::Plasma { plasma(exec, outputs) } else { hyprland(exec, proc_dir) }
}

fn hyprland(exec: &dyn Exec, proc_dir: &Path) -> Option<Spot> {
    let ask = |what: &str| -> Option<Value> {
        let answer = exec.run_ok("hyprctl", &["-i", "0", "-j", what].map(String::from)).ok()?;
        serde_json::from_str(&answer.stdout).ok()
    };
    let monitors = ask("monitors")?;
    let monitors = monitors.as_array()?;
    let windows = ask("clients")?;
    let game = windows
        .as_array()?
        .iter()
        .filter(|window| {
            window["class"].as_str().is_some_and(windows_game)
                || window["pid"].as_u64().is_some_and(|pid| launched_by_steam(proc_dir, pid))
        })
        // launcher and game open at once: the biggest one is the game
        .max_by_key(|window| window["size"][0].as_i64().unwrap_or(0) * window["size"][1].as_i64().unwrap_or(0))
        .and_then(|window| monitors.iter().find(|monitor| monitor["id"] == window["monitor"]));
    let spot = |monitor: &Value, seen| Some(Spot { screen: monitor["name"].as_str()?.to_string(), seen });
    match game {
        Some(monitor) => spot(monitor, true),
        None => spot(monitors.iter().find(|monitor| monitor["focused"] == true)?, false),
    }
}

/// Does this process come from a game Steam launched (`reaper SteamLaunch …`)?
fn launched_by_steam(proc_dir: &Path, mut pid: u64) -> bool {
    // a game sits a dozen processes below Steam at most, a loop in there can't happen
    for _ in 0..64 {
        let process = proc_dir.join(pid.to_string());
        if running::launched_by_steam(&process) {
            return true;
        }
        let status = fs::read_to_string(process.join("status")).unwrap_or_default();
        match status.lines().find_map(|line| line.strip_prefix("PPid:")?.trim().parse().ok()) {
            Some(parent) if parent > 1 => pid = parent,
            _ => return false,
        }
    }
    false
}

fn plasma(exec: &dyn Exec, outputs: &[Output]) -> Option<Spot> {
    let call = |args: &[&str]| -> Option<Value> {
        let args: Vec<String> =
            ["--user", "--json=short", "call", "org.kde.KWin"].iter().chain(args).map(|arg| arg.to_string()).collect();
        let answer = exec.run_ok("busctl", &args).ok()?;
        serde_json::from_str::<Value>(&answer.stdout).ok()?.get_mut("data")?.get_mut(0).map(Value::take)
    };
    let biggest = |class: &str| {
        let windows = call(&["/WindowsRunner", "org.kde.krunner1", "Match", "s", class]).unwrap_or_default();
        let place = |window: &Value| {
            // "0_{uuid}": KRunner's action, then the window
            let (_, uuid) = window[0].as_str()?.split_once('_')?;
            let info = call(&["/KWin", "org.kde.KWin", "getWindowInfo", "s", uuid])?;
            // KRunner looks in titles too
            info["resourceClass"]["data"].as_str().filter(|class| windows_game(class))?;
            let number = |name: &str| info[name]["data"].as_f64();
            let (width, height) = (number("width")?, number("height")?);
            Some((width * height, number("x")? + width / 2.0, number("y")? + height / 2.0))
        };
        windows.as_array()?.iter().filter_map(place).max_by(|a, b| a.0.total_cmp(&b.0))
    };
    let game = [PROTON_WINDOW, WINE_WINDOW].into_iter().find_map(biggest).and_then(|(_, x, y)| {
        outputs.iter().filter(|output| output.enabled).find(|output| {
            let (left, top) = (f64::from(output.position.x), f64::from(output.position.y));
            let (width, height) = output.logical_size();
            (left..left + f64::from(width)).contains(&x) && (top..top + f64::from(height)).contains(&y)
        })
    });
    match game {
        Some(output) => Some(Spot { screen: output.name.clone(), seen: true }),
        None => {
            let screen = call(&["/KWin", "org.kde.KWin", "activeOutputName"])?.as_str()?.to_string();
            (!screen.is_empty()).then_some(Spot { screen, seen: false })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::display::model::tests::output;
    use crate::exec::{FakeExec, Output as Answer};

    fn ok(stdout: &str) -> Answer {
        Answer { status: 0, stdout: stdout.into(), stderr: String::new() }
    }

    const MONITORS: &str =
        r#"[{"id": 0, "name": "DP-1", "focused": true}, {"id": 1, "name": "HDMI-A-1", "focused": false}]"#;

    fn hypr(windows: &str) -> FakeExec {
        FakeExec::new().on_args("hyprctl", &["-i", "0", "-j", "monitors"], ok(MONITORS)).on_args(
            "hyprctl",
            &["-i", "0", "-j", "clients"],
            ok(windows),
        )
    }

    fn spot(screen: &str, seen: bool) -> Option<Spot> {
        Some(Spot { screen: screen.into(), seen })
    }

    /// Windows of games, and of what isn't one: (class, process, is it a game?).
    /// The Hyprland script is held to the same list (display/hyprland.rs).
    pub(crate) const WINDOWS: [(&str, u64, bool); 25] = [
        ("steam_app_1808500", 900, true),
        ("Overwatch.exe", 900, true),
        ("gamescope", 900, true),
        ("osu!", 900, true),
        ("Minecraft* 1.21.4", 900, true),
        ("minecraft", 900, true),
        // Linux games, started by Steam: Counter-Strike 2, a Source game
        ("cs2", 4002, true),
        ("hl2_linux", 4002, true),
        ("", 4002, true),
        // Steam itself, launchers
        ("steam", 3000, false),
        ("steamwebhelper", 3000, false),
        ("steamwebhelper.exe", 900, false),
        ("minecraft-launcher", 900, false),
        ("Paradox Launcher", 4002, false),
        ("RockstarGamesLauncher.exe", 900, false),
        ("EpicGamesLauncher.exe", 900, false),
        ("Battle.net.exe", 900, false),
        ("upc.exe", 900, false),
        // ordinary windows, one of them opened by the game
        ("firefox", 4003, false),
        ("brave-browser", 4004, false),
        ("vesktop", 900, false),
        ("foot", 900, false),
        ("org.prismlauncher.PrismLauncher", 900, false),
        ("cs2", 900, false),
        ("cs2", 77777, false),
    ];

    /// `/proc` of a session: Steam (3000), its game (4000 to 4002) and the browsers
    /// that one opened, Discord.
    pub(crate) fn processes(proc_dir: &Path) {
        for (pid, parent, program, args) in [
            (3000, 1, "/home/a/.local/share/Steam/ubuntu12_32/steam", "/home/a/steam\0-silent\0"),
            (4000, 3000, "/home/a/.steam/reaper", "/home/a/.steam/reaper\0SteamLaunch\0AppId=730\0--\0game.sh\0"),
            (4001, 4000, "/usr/bin/bash", "/bin/sh\0game.sh\0"),
            (4002, 4001, "/games/My Games/cs2", "/games/My Games/cs2\0-steam\0"),
            (4003, 4002, "/usr/lib/firefox/firefox", "/usr/lib/firefox/firefox\0"),
            (4004, 4002, "/opt/brave-bin/brave", "/opt/brave-bin/brave\0"),
            (900, 1, "/usr/bin/vesktop", "/usr/bin/vesktop\0"),
        ] {
            let dir = proc_dir.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("cmdline"), args).unwrap();
            fs::write(dir.join("status"), format!("Name:\tx\nPPid:\t{parent}\n")).unwrap();
            fs::write(
                dir.join("maps"),
                format!("00400000-0040b000 r-xp 00000000 08:01 42                 {program}\n7f00-7f01 rw-p 0 0:0 0\n"),
            )
            .unwrap();
            std::os::unix::fs::symlink(program, dir.join("exe")).unwrap();
        }
    }

    #[test]
    fn a_game_is_told_by_its_name_or_by_steam() {
        let proc_dir = tempfile::tempdir().unwrap();
        processes(proc_dir.path());
        for (class, pid, game) in WINDOWS {
            assert_eq!(is_game(proc_dir.path(), pid, class), game, "{class} {pid}");
        }
    }

    #[test]
    fn hyprland_tells_the_games_monitor() {
        let proc_dir = tempfile::tempdir().unwrap();
        let find = |windows: &str| find(&hypr(windows), Desktop::Hyprland, proc_dir.path(), &[]);
        // Discord focused on the other screen, the game's launcher still open next to it
        let windows = r#"[
            {"class": "vesktop", "monitor": 0, "pid": 900, "size": [2560, 1440], "fullscreen": 0},
            {"class": "steam_app_1808500", "monitor": 0, "pid": 5000, "size": [800, 600], "fullscreen": 0},
            {"class": "steam_app_1808500", "monitor": 1, "pid": 5001, "size": [1920, 1080], "fullscreen": 2}]"#;
        assert_eq!(find(windows), spot("HDMI-A-1", true));

        // Linux game: its class says nothing, its process does (reaper > sh > game)
        for (pid, parent, args) in [
            (4000, 1, "/home/a/.steam/ubuntu12_32/reaper\0SteamLaunch\0AppId=730\0--\0game.sh\0"),
            (4001, 4000, "/bin/sh\0game.sh\0"),
            (4002, 4001, "/games/cs2\0-steam\0"),
            (900, 1, "/usr/bin/vesktop\0"),
        ] {
            let dir = proc_dir.path().join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("cmdline"), args).unwrap();
            fs::write(dir.join("status"), format!("Name:\tx\nPPid:\t{parent}\n")).unwrap();
        }
        let windows = r#"[
            {"class": "vesktop", "monitor": 0, "pid": 900, "size": [2560, 1440]},
            {"class": "cs2", "monitor": 1, "pid": 4002, "size": [1280, 960]}]"#;
        assert_eq!(find(windows), spot("HDMI-A-1", true));
        // Lutris with plain Wine: the program's name
        let windows = r#"[
            {"class": "vesktop", "monitor": 0, "pid": 900, "size": [2560, 1440]},
            {"class": "Overwatch.exe", "monitor": 1, "pid": 6000, "size": [1280, 960]}]"#;
        assert_eq!(find(windows), spot("HDMI-A-1", true));
        // still loading: the screen in use, and we say it's not the game yet
        assert_eq!(find(r#"[{"class": "steam", "monitor": 1, "pid": 700, "size": [900, 700]}]"#), spot("DP-1", false));
        assert_eq!(find("not json"), None);
    }

    /// What busctl prints for KWin's calls (Plasma 6.5, their signatures).
    #[test]
    fn plasma_tells_the_games_monitor() {
        let outputs = [output("DP-1", 0, 2560, 1440, 1.0), output("DP-2", 2560, 3840, 2160, 1.5)];
        let info = |class: &str, x: f64, width: f64, height: f64| {
            ok(&format!(
                r#"{{"type":"a{{sv}}","data":[{{"resourceClass":{{"type":"s","data":"{class}"}},"x":{{"type":"d","data":{x:e}}},"y":{{"type":"d","data":0.000000000000000000000e+00}},"width":{{"type":"d","data":{width:e}}},"height":{{"type":"d","data":{height:e}}},"fullscreen":{{"type":"b","data":true}}}}]}}"#
            ))
        };
        // what each search finds: Proton's windows, plain Wine's
        let kwin = |proton: &str, wine: &str| {
            let call = |args: &[&'static str]| [&["--user", "--json=short", "call", "org.kde.KWin"], args].concat();
            FakeExec::new()
                .on_args(
                    "busctl",
                    &call(&["/WindowsRunner", "org.kde.krunner1", "Match", "s", "steam_app_"]),
                    ok(&format!(r#"{{"type":"a(sssida{{sv}})","data":[[{proton}]]}}"#)),
                )
                .on_args(
                    "busctl",
                    &call(&["/WindowsRunner", "org.kde.krunner1", "Match", "s", ".exe"]),
                    ok(&format!(r#"{{"type":"a(sssida{{sv}})","data":[[{wine}]]}}"#)),
                )
                .on_args(
                    "busctl",
                    &call(&["/KWin", "org.kde.KWin", "getWindowInfo", "s", "{launcher}"]),
                    info("steam_app_1808500", 100.0, 800.0, 600.0),
                )
                .on_args(
                    "busctl",
                    &call(&["/KWin", "org.kde.KWin", "getWindowInfo", "s", "{browser}"]),
                    info("firefox", 100.0, 2400.0, 1400.0),
                )
                .on_args(
                    "busctl",
                    &call(&["/KWin", "org.kde.KWin", "getWindowInfo", "s", "{wine}"]),
                    info("overwatch.exe", 2560.0, 1280.0, 960.0),
                )
                .on_args(
                    "busctl",
                    &call(&["/KWin", "org.kde.KWin", "getWindowInfo", "s", "{game}"]),
                    info("steam_app_1808500", 2560.0, 2560.0, 1440.0),
                )
                .on_args(
                    "busctl",
                    &call(&["/KWin", "org.kde.KWin", "activeOutputName"]),
                    ok(r#"{"type":"s","data":["DP-1"]}"#),
                )
        };
        let find = |exec: FakeExec| find(&exec, Desktop::Plasma, Path::new("/proc"), &outputs);
        let window = |id: &str| {
            format!(
                r#"["0_{{{id}}}","ARC Raiders","",100,8.000000000000000444089e-01,{{"subtext":{{"type":"s","data":"x"}}}}]"#
            )
        };
        // the scaled 4K screen (2560x1440 on the desktop) starts at x = 2560
        assert_eq!(find(kwin(&format!("{},{}", window("launcher"), window("game")), "")), spot("DP-2", true));
        assert_eq!(find(kwin(&window("launcher"), "")), spot("DP-1", true));
        // plain Wine, next to a web page with ".exe" in its title
        assert_eq!(find(kwin("", &format!("{},{}", window("browser"), window("wine")))), spot("DP-2", true));
        // no game window: the screen in use
        assert_eq!(find(kwin("", &window("browser"))), spot("DP-1", false));
        assert_eq!(find(kwin("", "")), spot("DP-1", false));
        // no KWin answering
        assert_eq!(find(FakeExec::new().without("busctl")), None);
    }

    #[test]
    fn screens_plugged_in_are_counted() {
        let sys = tempfile::tempdir().unwrap();
        assert!(!several(sys.path()));
        for (name, status) in [("card1-DP-1", "connected"), ("card1-DP-2", "disconnected"), ("renderD128", "")] {
            fs::create_dir_all(sys.path().join("class/drm").join(name)).unwrap();
            if !status.is_empty() {
                fs::write(sys.path().join("class/drm").join(name).join("status"), format!("{status}\n")).unwrap();
            }
        }
        assert!(!several(sys.path()));
        fs::write(sys.path().join("class/drm/card1-DP-2/status"), "connected\n").unwrap();
        assert!(several(sys.path()));
    }
}
