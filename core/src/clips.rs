//! Game clips, Medal style. While a game runs, gpu-screen-recorder keeps the
//! last minute in memory (GPU encoder, costs almost no fps). F8 saves it,
//! F9 starts or stops a full recording. Videos land in "Videos/Last1 Panel".
//!
//! Keys are read straight from the keyboards (/dev/input/event*), like Vice
//! (splitshotz/Vice, GPL-3.0), so they work on any desktop and even when the
//! game grabs the keyboard. Needs the "uaccess" udev rule the install drops (clips fix).

use crate::exec::which;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, UNIX_EPOCH};

/// Seconds kept in memory, saved by F8.
pub const REPLAY_SECS: u32 = 60;
/// udev rule that gives the logged-in user access to keyboards.
pub const UDEV_RULE: &str = "/etc/udev/rules.d/70-last1-panel-input.rules";

/// A clip hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// F8: the last 60 seconds.
    Clip,
    /// F9: start or stop a recording.
    Record,
}

/// Key codes (linux/input-event-codes.h).
const KEY_F8: u16 = 66;
const KEY_F9: u16 = 67;
const EV_KEY: u16 = 1;

/// The user's videos folder (xdg-user-dirs), with "Last1 Panel" inside.
pub fn dir(home: &Path) -> PathBuf {
    let configured = fs::read_to_string(home.join(".config/user-dirs.dirs")).ok().and_then(|text| {
        text.lines().find_map(|line| {
            let value = line.strip_prefix("XDG_VIDEOS_DIR=")?.trim().trim_matches('"');
            Some(PathBuf::from(value.replace("$HOME", &home.to_string_lossy())))
        })
    });
    configured.filter(|path| path != home).unwrap_or_else(|| home.join("Videos")).join("Last1 Panel")
}

/// A saved video.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub name: String,
    pub path: String,
    /// Bytes.
    pub size: u64,
    /// Unix time, seconds.
    pub modified: u64,
}

/// Videos in the folder, newest first.
pub fn list(dir: &Path) -> Vec<Clip> {
    let mut clips: Vec<Clip> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.path().extension().is_some_and(|ext| ["mp4", "mkv", "webm"].contains(&ext.to_string_lossy().as_ref()))
        })
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            Some(Clip {
                name: entry.path().file_stem()?.to_string_lossy().into_owned(),
                path: entry.path().to_string_lossy().into_owned(),
                size: meta.len(),
                modified: meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs(),
            })
        })
        .collect();
    clips.sort_by_key(|clip| std::cmp::Reverse(clip.modified));
    clips
}

/// Clips page state.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipsState {
    /// gpu-screen-recorder is installed.
    pub installed: bool,
    /// Keyboards are readable, so F8 and F9 work.
    pub hotkeys: bool,
    pub enabled: bool,
    /// Vice (splitshotz/Vice) is installed and does the clips, so we step aside
    /// (two recorders, both grabbing F9).
    pub vice: bool,
    pub folder: String,
    pub clips: Vec<Clip>,
}

pub fn installed() -> bool {
    which("gpu-screen-recorder").is_some()
}

/// Vice starts at login (or is running)?
pub fn vice_in_use() -> bool {
    ["is-enabled", "is-active"].iter().any(|query| {
        std::process::Command::new("systemctl")
            .args(["--user", query, "--quiet", "vice.service"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    })
}

/// Can this user read the keyboards through our own udev rule? Vice's rule goes
/// away when go-to-linux removes Vice, so without ours F8/F9 die on next reboot.
pub fn hotkeys_ready(rule: &Path, dev: &Path) -> bool {
    rule.exists() && keyboards(dev).next().is_some()
}

/// Input devices this user can read.
fn keyboards(dev: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dev.join("input"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("event")))
        .filter(|path| fs::File::open(path).is_ok())
}

pub fn state(home: &Path, dev: &Path, enabled: bool) -> ClipsState {
    let folder = dir(home);
    ClipsState {
        installed: installed(),
        hotkeys: hotkeys_ready(Path::new(UDEV_RULE), dev),
        enabled,
        vice: vice_in_use(),
        clips: list(&folder),
        folder: folder.to_string_lossy().into_owned(),
    }
}

/// gpu-screen-recorder command: whole screen (direct capture, no prompt), 60 fps,
/// last minute in memory, desktop audio, no cursor. `script` gets called with each saved video.
pub fn command(dir: &Path, script: &Path) -> Vec<String> {
    [
        "gpu-screen-recorder",
        "-w",
        "screen",
        "-f",
        "60",
        "-r",
        &REPLAY_SECS.to_string(),
        "-c",
        "mp4",
        "-a",
        "default_output",
        "-cursor",
        "no",
        "-sc",
        &script.to_string_lossy(),
        "-o",
        &dir.to_string_lossy(),
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

/// Video name: game + time ("ARC Raiders 2026-10-21 21-30-05"), minus any
/// char a filesystem could choke on.
pub fn saved_name(game: &str, stamp: &str) -> String {
    let game: String =
        game.chars().map(|c| if c.is_alphanumeric() || " -_'.()".contains(c) { c } else { ' ' }).collect();
    let game = game.split_whitespace().collect::<Vec<_>>().join(" ");

    if game.is_empty() { stamp.to_string() } else { format!("{game} {stamp}") }
}

/// Renames the video gpu-screen-recorder just wrote (same folder, same
/// extension) and returns the new path.
pub fn rename_saved(path: &Path, game: &str, stamp: &str) -> PathBuf {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "mp4".into());
    let dir = path.parent().unwrap_or(Path::new("."));
    let base = saved_name(game, stamp);

    let mut target = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while target.exists() {
        target = dir.join(format!("{base} ({n}).{ext}"));
        n += 1;
    }

    if fs::rename(path, &target).is_ok() { target } else { path.to_path_buf() }
}

/// F8 or F9 pressed in an input event (struct input_event: 16 byte timestamp,
/// type, code, value).
fn key_of(event: &[u8; 24]) -> Option<Key> {
    let kind = u16::from_ne_bytes([event[16], event[17]]);
    let code = u16::from_ne_bytes([event[18], event[19]]);
    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
    match (kind, code, value) {
        (EV_KEY, KEY_F8, 1) => Some(Key::Clip),
        (EV_KEY, KEY_F9, 1) => Some(Key::Record),
        _ => None,
    }
}

/// Watches F8 and F9 on every keyboard, hotplugged ones too (rescan every 3s).
/// Never returns.
pub fn watch_keys(dev: &Path, keys: Sender<Key>) {
    let mut watched: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let (gone, ended) = std::sync::mpsc::channel::<PathBuf>();

    loop {
        while let Ok(path) = ended.try_recv() {
            watched.remove(&path);
        }

        for path in keyboards(dev) {
            if !watched.insert(path.clone()) {
                continue;
            }
            let (keys, gone) = (keys.clone(), gone.clone());
            std::thread::spawn(move || {
                if let Ok(mut file) = fs::File::open(&path) {
                    let mut event = [0u8; 24];
                    while file.read_exact(&mut event).is_ok() {
                        if let Some(key) = key_of(&event) {
                            let _ = keys.send(key);
                        }
                    }
                }
                // unplugged, picked up again on next scan
                let _ = gone.send(path);
            });
        }

        std::thread::sleep(Duration::from_secs(3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_go_to_the_videos_folder() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(dir(home.path()), home.path().join("Videos/Last1 Panel"));
        fs::create_dir_all(home.path().join(".config")).unwrap();
        fs::write(home.path().join(".config/user-dirs.dirs"), "XDG_VIDEOS_DIR=\"$HOME/Vidéos\"\n").unwrap();
        assert_eq!(dir(home.path()), home.path().join("Vidéos/Last1 Panel"));
    }

    #[test]
    fn clips_are_named_after_the_game_and_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("Replay_2026-10-21_21-30-05.mp4");
        fs::write(&saved, b"video").unwrap();
        let renamed = rename_saved(&saved, "ARC Raiders: Ultimate/Edition", "2026-10-21 21-30-05");
        assert_eq!(renamed, dir.path().join("ARC Raiders Ultimate Edition 2026-10-21 21-30-05.mp4"));
        fs::write(&saved, b"video 2").unwrap();
        let second = rename_saved(&saved, "ARC Raiders: Ultimate/Edition", "2026-10-21 21-30-05");
        assert_eq!(second, dir.path().join("ARC Raiders Ultimate Edition 2026-10-21 21-30-05 (2).mp4"));
        fs::write(dir.path().join("notes.txt"), b"x").unwrap();
        let clips = list(dir.path());
        assert_eq!(clips.len(), 2);
        assert!(clips.iter().all(|clip| clip.name.starts_with("ARC Raiders")));
    }

    #[test]
    fn f8_and_f9_are_read_from_keyboard_events() {
        let event = |kind: u16, code: u16, value: i32| {
            let mut e = [0u8; 24];
            e[16..18].copy_from_slice(&kind.to_ne_bytes());
            e[18..20].copy_from_slice(&code.to_ne_bytes());
            e[20..24].copy_from_slice(&value.to_ne_bytes());
            e
        };
        assert_eq!(key_of(&event(EV_KEY, KEY_F8, 1)), Some(Key::Clip));
        assert_eq!(key_of(&event(EV_KEY, KEY_F9, 1)), Some(Key::Record));
        // release, repeat, other key: nothing
        assert_eq!(key_of(&event(EV_KEY, KEY_F8, 0)), None);
        assert_eq!(key_of(&event(EV_KEY, KEY_F8, 2)), None);
        assert_eq!(key_of(&event(EV_KEY, 30, 1)), None);
    }

    #[test]
    fn recorder_keeps_the_last_minute_of_the_screen() {
        let args = command(Path::new("/home/j/Vidéos/Last1 Panel"), Path::new("/tmp/clip-saved.sh"));
        let joined = args.join(" ");
        assert!(joined.starts_with("gpu-screen-recorder -w screen -f 60 -r 60"), "{joined}");
        assert!(joined.ends_with("-sc /tmp/clip-saved.sh -o /home/j/Vidéos/Last1 Panel"), "{joined}");
    }
}
