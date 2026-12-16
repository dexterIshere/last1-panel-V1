//! Discord, the browser, Spotify... running next to the game can eat 3 to 5 cpu
//! threads (Vesktop screen share hit 300-527% on a 6-core i5-10400) while the game
//! already uses seven, so a cpu-bound game drops frames. During the match the
//! session service gives them a lower `cpu.weight` than the game (their systemd
//! groups are delegated to the user). They still run, full speed when there's room.
//! Put back when the match ends, or when the service starts if it died mid-game.
//!
//! Only the game's siblings (same parent, app.slice) get touched: compositor and
//! audio live elsewhere. If per-group cpu sharing was off, it's turned on for the
//! match and the game gets a weight that keeps at least its old share against
//! unknown programs (a game is eight threads or more).

use std::fs;
use std::path::{Path, PathBuf};

/// Weight of the side apps during a match (default is 100).
pub const BACKGROUND_WEIGHT: u64 = 20;
/// Weight of the game's group during a match.
pub const GAME_WEIGHT: u64 = 1000;

/// The game's group: the one of the process Steam launched (`SteamLaunch` in its cmdline).
pub fn game_group(proc_dir: &Path, mount: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(proc_dir).ok()?.flatten() {
        if !entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let launched = fs::read(entry.path().join("cmdline"))
            .is_ok_and(|cmdline| cmdline.split(|&b| b == 0).any(|arg| arg == b"SteamLaunch"));
        if !launched {
            continue;
        }
        let cgroup = fs::read_to_string(entry.path().join("cgroup")).ok()?;
        let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
        return Some(mount.join(path.trim().trim_start_matches('/')));
    }
    None
}

fn weight(group: &Path) -> Option<u64> {
    fs::read_to_string(group.join("cpu.weight")).ok()?.trim().parse().ok()
}

fn has_cpu(list: &str) -> bool {
    list.split_whitespace().any(|c| c == "cpu")
}

/// What got changed, so we can put it back: `weight <group> <before>` or
/// `controller <parent>` lines.
fn load(state: &Path) -> Vec<String> {
    fs::read_to_string(state).unwrap_or_default().lines().map(str::to_string).collect()
}

/// Puts the game ahead of its sibling side apps (`apps`, from
/// background_memory::groups) under `root` (the user's group). Returns how many apps got pushed back.
pub fn yield_to_game(root: &Path, game: &Path, apps: &[(PathBuf, &'static str)], state: &Path) -> usize {
    let Some(parent) = game.parent().filter(|p| p.starts_with(root)) else { return 0 };
    let siblings: Vec<&PathBuf> =
        apps.iter().map(|(group, _)| group).filter(|g| g.parent() == Some(parent) && *g != game).collect();
    if siblings.is_empty() {
        return 0;
    }

    let mut lines = load(state);
    let recorded = |lines: &[String], group: &Path| {
        let prefix = format!("weight\t{}\t", group.display());
        lines.iter().any(|l| l.starts_with(&prefix))
    };

    if weight(game).is_none() {
        // per-group sharing is off: turn it on in the parent, if the parent gets it itself
        let controllers = fs::read_to_string(parent.join("cgroup.controllers")).unwrap_or_default();
        let enabled = fs::read_to_string(parent.join("cgroup.subtree_control")).unwrap_or_default();
        if !has_cpu(&controllers) || has_cpu(&enabled) {
            return 0;
        }
        if fs::write(parent.join("cgroup.subtree_control"), "+cpu").is_err() {
            return 0;
        }
        lines.push(format!("controller\t{}", parent.display()));
    }

    let set = |lines: &mut Vec<String>, group: &Path, value: u64| -> bool {
        let before = weight(group).unwrap_or(100);
        if !recorded(lines, group) {
            lines.push(format!("weight\t{}\t{before}", group.display()));
        }
        before == value || fs::write(group.join("cpu.weight"), value.to_string()).is_ok()
    };

    set(&mut lines, game, GAME_WEIGHT);
    let mut count = 0;
    for group in siblings {
        if set(&mut lines, group, BACKGROUND_WEIGHT) {
            count += 1;
        }
    }

    if let Some(dir) = state.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(state, lines.join("\n") + "\n");
    count
}

/// Puts back the weights from before the match, then turns per-group sharing
/// off again if we turned it on.
pub fn restore(state: &Path) {
    let lines = load(state);
    for line in &lines {
        let fields: Vec<&str> = line.split('\t').collect();
        if let ["weight", group, before] = fields[..] {
            let _ = fs::write(Path::new(group).join("cpu.weight"), before);
        }
    }
    for line in &lines {
        if let Some(parent) = line.strip_prefix("controller\t") {
            let _ = fs::write(Path::new(parent).join("cgroup.subtree_control"), "-cpu");
        }
    }
    let _ = fs::remove_file(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(path: &Path, weight: Option<u64>) {
        fs::create_dir_all(path).unwrap();
        if let Some(w) = weight {
            fs::write(path.join("cpu.weight"), format!("{w}\n")).unwrap();
        }
    }

    #[test]
    fn the_game_group_is_the_one_steam_launched() {
        let dir = tempfile::tempdir().unwrap();
        let proc_dir = dir.path().join("proc");
        for (pid, cmdline, cgroup) in [
            ("10", "/usr/bin/vesktop\0", "0::/user.slice/user-1000.slice/user@1000.service/app.slice/vesktop.scope\n"),
            (
                "11",
                "~/.steam/steam/ubuntu12_32/reaper\0SteamLaunch\0AppId=1808500\0",
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-steam@autostart.service\n",
            ),
        ] {
            let p = proc_dir.join(pid);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("cmdline"), cmdline).unwrap();
            fs::write(p.join("cgroup"), cgroup).unwrap();
        }
        let mount = Path::new("/sys/fs/cgroup");
        assert_eq!(
            game_group(&proc_dir, mount),
            Some(mount.join("user.slice/user-1000.slice/user@1000.service/app.slice/app-steam@autostart.service"))
        );
    }

    #[test]
    fn apps_next_to_the_game_yield_then_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("user@1000.service");
        let apps_slice = root.join("app.slice");
        let game = apps_slice.join("app-steam@autostart.service");
        let vesktop = apps_slice.join("app-Hyprland-vesktop-3.scope");
        let spotify = apps_slice.join("app-Hyprland-spotify-4.scope");
        // not a sibling of the game: never touched
        let elsewhere = root.join("session.slice/firefox.scope");
        group(&game, Some(100));
        group(&vesktop, Some(100));
        group(&spotify, Some(50));
        group(&elsewhere, Some(100));
        let state = dir.path().join("state/background-cpu.txt");
        let apps = [(vesktop.clone(), "vesktop"), (spotify.clone(), "spotify"), (elsewhere.clone(), "firefox")];
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 2);
        assert_eq!(weight(&game), Some(GAME_WEIGHT));
        assert_eq!(weight(&vesktop), Some(BACKGROUND_WEIGHT));
        assert_eq!(weight(&spotify), Some(BACKGROUND_WEIGHT));
        assert_eq!(weight(&elsewhere), Some(100));
        // runs every minute, the old weight is only saved once
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 2);
        restore(&state);
        assert_eq!(weight(&game), Some(100));
        assert_eq!(weight(&vesktop), Some(100));
        assert_eq!(weight(&spotify), Some(50));
        assert!(!state.exists());
        // outside the user's group, or no siblings: nothing
        assert_eq!(yield_to_game(&root, Path::new("/sys/fs/cgroup/system.slice/x.service"), &apps, &state), 0);
        assert_eq!(yield_to_game(&root, &game, &apps[2..], &state), 0);
        assert!(!state.exists());
    }

    #[test]
    fn group_sharing_is_turned_on_for_the_game_only_when_offered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("user@1000.service");
        let apps_slice = root.join("app.slice");
        let game = apps_slice.join("app-steam@autostart.service");
        let discord = apps_slice.join("app-discord@autostart.service");
        group(&game, None);
        group(&discord, None);
        let state = dir.path().join("background-cpu.txt");
        let apps = [(discord.clone(), "discord")];
        // parent doesn't get the cpu controller: nothing
        fs::write(apps_slice.join("cgroup.controllers"), "memory pids\n").unwrap();
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 0);
        assert!(!state.exists());

        fs::write(apps_slice.join("cgroup.controllers"), "cpu memory pids\n").unwrap();
        fs::write(apps_slice.join("cgroup.subtree_control"), "memory pids\n").unwrap();
        assert_eq!(yield_to_game(&root, &game, &apps, &state), 1);
        assert_eq!(fs::read_to_string(apps_slice.join("cgroup.subtree_control")).unwrap(), "+cpu");
        assert_eq!(weight(&game), Some(GAME_WEIGHT));
        assert_eq!(weight(&discord), Some(BACKGROUND_WEIGHT));
        restore(&state);
        assert_eq!(weight(&discord), Some(100));
        assert_eq!(fs::read_to_string(apps_slice.join("cgroup.subtree_control")).unwrap(), "-cpu");
    }
}
