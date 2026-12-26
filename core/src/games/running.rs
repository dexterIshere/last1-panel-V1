//! Is a game running? Same rule as go-to-linux (`gtl_game_running`): one Steam launched
//! (`reaper SteamLaunch AppId=<n>`), for Linux or Windows, or a Windows one from anywhere
//! else (its wineserver: Heroic, Lutris…).

use std::fs;
use std::path::{Path, PathBuf};

/// What the running game was launched with, in /proc: Steam's launcher first, else the
/// wineserver. None between games.
pub fn find(proc_dir: &Path) -> Option<PathBuf> {
    let mut wine = None;
    for process in processes(proc_dir) {
        if launched_by_steam(&process).is_some() {
            return Some(process);
        }
        if wine.is_none() && fs::read_to_string(process.join("comm")).is_ok_and(|comm| comm.trim() == "wineserver") {
            wine = Some(process);
        }
    }
    wine
}

/// A game Steam launched: closing Steam would close it too.
pub fn in_steam(proc_dir: &Path) -> bool {
    processes(proc_dir).any(|process| launched_by_steam(&process).is_some())
}

/// Steam's own launcher for a game, and which one (its tools get AppId=0).
pub fn launched_by_steam(process: &Path) -> Option<String> {
    let cmdline = fs::read(process.join("cmdline")).ok()?;
    let mut args = cmdline.split(|&byte| byte == 0);
    args.find(|arg| *arg == b"SteamLaunch")?;
    let id = args.next()?.strip_prefix(b"AppId=")?;
    matches!(id.first(), Some(b'1'..=b'9')).then(|| String::from_utf8_lossy(id).into_owned())
}

fn processes(proc_dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(proc_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .map(|entry| entry.path())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A process in a fake /proc.
    pub(crate) fn process(proc_dir: &Path, pid: u32, comm: &str, args: &[&str]) -> PathBuf {
        let dir = proc_dir.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
        fs::write(dir.join("cmdline"), args.iter().map(|arg| format!("{arg}\0")).collect::<String>()).unwrap();
        dir
    }

    #[test]
    fn games_count_from_steam_or_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let pc = dir.path();
        process(pc, 1, "systemd", &["/usr/lib/systemd/systemd"]);
        process(pc, 700, "steam", &["/home/a/.steam/ubuntu12_32/steam", "-silent"]);
        process(pc, 800, "reaper", &["/home/a/.steam/ubuntu12_32/reaper", "SteamLaunch", "AppId=0", "--", "tool"]);
        process(pc, 900, "heroic", &["/opt/Heroic/heroic"]);
        assert_eq!(find(pc), None);

        // Heroic, Lutris: no Steam around it
        let wine = process(pc, 950, "wineserver", &["/home/a/.config/heroic/tools/proton/files/bin/wineserver"]);
        assert_eq!(find(pc), Some(wine));
        assert!(!in_steam(pc));

        // Proton through Steam has a wineserver too, Steam's launcher comes first
        let reaper = process(pc, 990, "reaper", &["reaper", "SteamLaunch", "AppId=570", "--", "dota2"]);
        assert_eq!(find(pc), Some(reaper));
        assert!(in_steam(pc));
    }
}
