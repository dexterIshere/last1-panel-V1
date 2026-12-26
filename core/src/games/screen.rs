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

/// Programs that start games without being one (their name has "launcher" in it
/// otherwise).
const LAUNCHERS: [&str; 17] = [
    "battle.net",
    "eadesktop",
    "galaxyclient",
    "heroic",
    "hyp",
    "itch",
    "lutris",
    "origin",
    "riotclientservices",
    "riotclientux",
    "socialclubhelper",
    "steam",
    "steamwebhelper",
    "ubisoftconnect",
    "upc",
    "uplaywebcore",
    "wgc",
];
/// Where the system's programs are, a browser for one.
const SYSTEM: [&str; 4] = ["/usr", "/opt", "/app", "/snap"];

fn windows_game(class: &str) -> bool {
    class.starts_with(PROTON_WINDOW) || class.to_lowercase().ends_with(WINE_WINDOW)
}

/// Which game this window belongs to, `None` when it isn't one's: two windows of the
/// same game get the same answer. By its class, else because Steam launched it: a
/// Linux game's class says nothing (`cs2`, `hl2_linux`). Never a launcher, even
/// when Proton gives its window the class of the game it starts, nor a program of the
/// system's (a web page opened by a game). display/hypr_main_screen.lua goes by the
/// same rules.
pub fn game_of(proc_dir: &Path, pid: u64, class: &str) -> Option<String> {
    let class = class.to_lowercase();
    let launcher = |name: &str| LAUNCHERS.contains(&name) || name.contains("launcher");
    if let Some(app) = class.strip_prefix(PROTON_WINDOW) {
        let program = windows_program(proc_dir, pid);
        // a game added to Steam or started without it: its launcher and other
        // games may have the same number
        let from_steam = app.len() < 8 && app.parse::<u32>().is_ok_and(|id| id > 0);
        return (!launcher(&program)).then(|| if from_steam { class } else { format!("{class} {program}") });
    }
    if launcher(class.strip_suffix(WINE_WINDOW).unwrap_or(&class)) {
        return None;
    }
    let minecraft = class.strip_prefix("minecraft").map(|rest| rest.strip_prefix('*').unwrap_or(rest));
    let version =
        |rest: &str| rest.strip_prefix(' ').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    let named = class.ends_with(WINE_WINDOW)
        || matches!(class.as_str(), "gamescope" | "osu!" | "org.vinegarhq.sober")
        || minecraft.is_some_and(|rest| rest.is_empty() || version(rest));
    if named {
        return Some(class);
    }
    let program = fs::read_link(proc_dir.join(pid.to_string()).join("exe")).unwrap_or_default();
    let system = SYSTEM.iter().any(|folder| program.starts_with(folder));
    if system { None } else { launched_by_steam(proc_dir, pid) }
}

/// Name of the Windows program a Wine process runs, "overwatch": its command line
/// starts with `C:\\…\\Overwatch.exe`, after Wine itself for an instant.
fn windows_program(proc_dir: &Path, pid: u64) -> String {
    let cmdline = fs::read(proc_dir.join(pid.to_string()).join("cmdline")).unwrap_or_default();
    let cmdline = String::from_utf8_lossy(&cmdline).to_lowercase();
    let mut names = cmdline.split('\0').take(3).filter_map(|arg| arg.rsplit(['\\', '/']).next());
    names.find_map(|name| name.strip_suffix(WINE_WINDOW)).unwrap_or_default().to_string()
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
                || window["pid"].as_u64().is_some_and(|pid| launched_by_steam(proc_dir, pid).is_some())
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

/// The game Steam launched this process for (`reaper SteamLaunch AppId=730 …`): "appid=730".
fn launched_by_steam(proc_dir: &Path, mut pid: u64) -> Option<String> {
    // a game sits a dozen processes below Steam at most, a loop in there can't happen
    for _ in 0..64 {
        let process = proc_dir.join(pid.to_string());
        if let Some(app) = running::launched_by_steam(&process) {
            return Some(format!("appid={app}"));
        }
        let status = fs::read_to_string(process.join("status")).unwrap_or_default();
        match status.lines().find_map(|line| line.strip_prefix("PPid:")?.trim().parse().ok()) {
            Some(parent) if parent > 1 => pid = parent,
            _ => return None,
        }
    }
    None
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

    /// Windows of games, and of what isn't one: (class, process, which game). The
    /// Hyprland script is held to the same list (display/hyprland.rs).
    pub(crate) const WINDOWS: [(&str, u64, &str); 34] = [
        ("steam_app_1808500", 900, "steam_app_1808500"),
        ("Overwatch.exe", 900, "overwatch.exe"),
        ("gamescope", 900, "gamescope"),
        ("osu!", 900, "osu!"),
        ("Minecraft* 1.21.4", 900, "minecraft* 1.21.4"),
        ("minecraft", 900, "minecraft"),
        ("org.vinegarhq.Sober", 900, "org.vinegarhq.sober"),
        // Linux games, started by Steam: Counter-Strike 2, a Source game
        ("cs2", 4002, "appid=730"),
        ("hl2_linux", 4002, "appid=730"),
        ("", 4002, "appid=730"),
        // Proton without Steam, or a game added to it: launcher and games go by
        // the same class
        ("steam_app_default", 5001, "steam_app_default overwatch"),
        ("steam_app_default", 5002, "steam_app_default hearthstone"),
        ("steam_app_3012345678", 5001, "steam_app_3012345678 overwatch"),
        ("steam_app_default", 5000, ""),
        ("steam_app_3012345678", 5000, ""),
        // one Steam sells: its own launcher first
        ("steam_app_1091500", 5003, ""),
        ("steam_app_1091500", 5001, "steam_app_1091500"),
        // Steam itself, launchers
        ("steam", 3000, ""),
        ("steamwebhelper", 3000, ""),
        ("steamwebhelper.exe", 900, ""),
        ("minecraft-launcher", 900, ""),
        ("Paradox Launcher", 4002, ""),
        ("RockstarGamesLauncher.exe", 900, ""),
        ("EpicGamesLauncher.exe", 900, ""),
        ("Battle.net.exe", 900, ""),
        ("heroic", 4002, ""),
        // ordinary windows, some of them opened by the game
        ("firefox", 4003, ""),
        ("brave-browser", 4004, ""),
        ("com.discordapp.Discord", 4005, ""),
        ("vesktop", 900, ""),
        ("foot", 900, ""),
        ("org.prismlauncher.PrismLauncher", 900, ""),
        ("cs2", 900, ""),
        ("cs2", 77777, ""),
    ];

    /// `/proc` of a session: Steam (3000), its game (4000 to 4002) and the programs
    /// that one opened, Battle.net and its games on Proton, Discord.
    pub(crate) fn processes(proc_dir: &Path) {
        // what a browser sets aside before anything else
        let aside = "00010000-100100000 ---p 00000000 00:00 0 \n336fe300000-336fe400000 rw-p 00000000 00:00 0 \n";
        for (pid, parent, program, args, first) in [
            (3000, 1, "/home/a/.local/share/Steam/ubuntu12_32/steam", "/home/a/steam\0-silent\0", ""),
            (4000, 3000, "/home/a/.steam/reaper", "/home/a/.steam/reaper\0SteamLaunch\0AppId=730\0--\0game.sh\0", ""),
            (4001, 4000, "/usr/bin/bash", "/bin/sh\0game.sh\0", ""),
            (4002, 4001, "/games/My Games/cs2", "/games/My Games/cs2\0-steam\0", ""),
            (4003, 4002, "/usr/lib/firefox/firefox", "/usr/lib/firefox/firefox\0", aside),
            (4004, 4002, "/opt/brave-bin/brave", "/opt/brave-bin/brave\0", aside),
            (4005, 4002, "/app/discord/Discord", "/app/discord/Discord\0", aside),
            (5000, 1, "/home/a/wine64", "C:\\Program Files (x86)\\Battle.net\\Battle.net.exe\0--exec=x\0", ""),
            (5001, 1, "/home/a/wine64", "Z:\\home\\a\\_retail_\\Overwatch.exe\0-launcher\0C:\\Battle.net.exe\0", ""),
            (5002, 1, "/home/a/wine64", "/home/a/wine64-preloader\0/home/a/wine64\0C:\\Hearthstone.exe\0", ""),
            (5003, 1, "/home/a/wine64", "Z:\\games\\Cyberpunk 2077\\REDprelauncher.exe\0", ""),
            (900, 1, "/usr/bin/vesktop", "/usr/bin/vesktop\0", aside),
        ] {
            let dir = proc_dir.join(pid.to_string());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("cmdline"), args).unwrap();
            fs::write(dir.join("status"), format!("Name:\tx\nPPid:\t{parent}\n")).unwrap();
            fs::write(
                dir.join("maps"),
                format!(
                    "{first}00400000-0040b000 r-xp 00000000 08:01 42                 {program}\n\
                     7f00-7f01 r-xp 0 08:01 43 /usr/lib/libc.so.6\n"
                ),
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
            assert_eq!(game_of(proc_dir.path(), pid, class).unwrap_or_default(), game, "{class} {pid}");
        }
        // Hyprland's script has the same launchers
        let script = include_str!("../display/hypr_main_screen.lua");
        for name in LAUNCHERS {
            assert!(
                script.contains(&format!("{name} = true")) || script.contains(&format!("[\"{name}\"] = true")),
                "{name}"
            );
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
