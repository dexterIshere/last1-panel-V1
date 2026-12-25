//! Game clips, Medal style. While a game runs, gpu-screen-recorder keeps the
//! last minute in memory (GPU encoder, costs almost no fps). F8 saves it,
//! F9 starts or stops a full recording. Videos land in "Videos/Last1 Panel".
//!
//! F8 and F9 are desktop shortcuts (clip_keys.rs) that run `last1-panel-cli
//! clip save` / `clip toggle`. The CLI hands the key to the session service
//! over a socket in the session's runtime dir, only this user can reach it.
//! Nothing reads the keyboards.

use crate::exec::which;
use crate::system::desktop::Desktop;
use serde::Serialize;
use std::fs;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Seconds kept in memory, saved by F8.
pub const REPLAY_SECS: u32 = 60;
/// udev rule older versions dropped so they could read the keyboards (every
/// program of the session could then read and type keys). Removed on update
/// (packaging/arch/last1-panel.install) and by any root script we run.
pub const OLD_INPUT_RULE: &str = "/etc/udev/rules.d/70-last1-panel-input.rules";

/// A clip hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// F8: the last 60 seconds.
    Clip,
    /// F9: start or stop a recording.
    Record,
}

impl Key {
    /// `last1-panel-cli clip <word>`, also what goes over the socket.
    pub fn word(self) -> &'static str {
        match self {
            Key::Clip => "save",
            Key::Record => "toggle",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        match word.trim() {
            "save" => Some(Key::Clip),
            "toggle" => Some(Key::Record),
            _ => None,
        }
    }

    /// Key the desktop binds.
    pub fn key_name(self) -> &'static str {
        match self {
            Key::Clip => "F8",
            Key::Record => "F9",
        }
    }
}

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
    /// The desktop gives us F8 and F9 (Hyprland, KDE Plasma).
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

/// Does Vice read its key from the keyboards itself? Its package allows it, go-to-linux
/// takes that away (every program could then read what's typed) and hands it F9 through us.
pub fn vice_reads_keys(root: &Path) -> bool {
    const RULE: &str = "udev/rules.d/70-vice-input.rules";
    root.join("usr/lib").join(RULE).exists() && !root.join("etc").join(RULE).exists()
}

/// Desktops where F8 and F9 get bound (clip_keys.rs).
pub fn hotkeys_on(desktop: Desktop) -> bool {
    matches!(desktop, Desktop::Hyprland | Desktop::Plasma)
}

pub fn state(home: &Path, desktop: Desktop, enabled: bool) -> ClipsState {
    let folder = dir(home);
    ClipsState {
        installed: installed(),
        hotkeys: hotkeys_on(desktop),
        enabled,
        vice: vice_in_use(),
        clips: list(&folder),
        folder: folder.to_string_lossy().into_owned(),
    }
}

/// `path` resolved (`..` and links), if it really is in `folder` (or is the
/// folder). Anything else is refused before it gets opened.
pub fn inside(folder: &Path, path: &Path) -> Option<PathBuf> {
    let folder = fs::canonicalize(folder).ok()?;
    let path = fs::canonicalize(path).ok()?;
    path.starts_with(&folder).then_some(path)
}

/// Root shell lines that take the old keyboard rule off the PC: the rule
/// goes, then the access it gave to keyboards already plugged in (ACLs set
/// by udev's uaccess), then udev puts back the access other rules still give
/// (gamepads). Nothing happens on a PC that never had it. `etc` is /etc or a
/// test folder, `dev` is /dev or a test folder.
pub fn drop_old_rule_script(etc: &str, dev: &str) -> String {
    let rule = OLD_INPUT_RULE.replacen("/etc", etc, 1);
    format!(
        r#"if [ -e {rule} ]; then
  rm -f {rule}
  if command -v setfacl >/dev/null; then for node in {dev}/input/event*; do if [ -e "$node" ]; then setfacl -b "$node" || true; fi; done; fi
  udevadm control --reload || true
  udevadm trigger --subsystem-match=input --action=change || true
fi"#
    )
}

/// Session socket the CLI sends keys to (the runtime dir is this user's only).
pub fn socket_path(runtime: &Path) -> PathBuf {
    runtime.join("last1-panel-clips.sock")
}

/// $XDG_RUNTIME_DIR, or /run/user/<uid>.
pub fn runtime_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if Path::new(&dir).is_absolute() => PathBuf::from(dir),
        // SAFETY: getuid(2) can't fail
        _ => PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })),
    }
}

/// `last1-panel-cli clip save|toggle`: hands the key to the session service.
pub fn send(socket: &Path, key: Key) -> std::io::Result<()> {
    UnixDatagram::unbound()?.send_to(key.word().as_bytes(), socket).map(|_| ())
}

/// One press can come in twice for a moment (a bind added live while the
/// desktop loaded the same one from its config): same key within this delay
/// counts once.
const SAME_PRESS: Duration = Duration::from_millis(400);

/// Session service: keys sent by the CLI, until the socket breaks.
pub fn listen(socket: &Path, keys: Sender<Key>) -> std::io::Result<()> {
    let _ = fs::remove_file(socket);
    let listener = UnixDatagram::bind(socket)?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
    }
    let mut last: Option<(Key, Instant)> = None;
    let mut buffer = [0u8; 32];
    loop {
        let size = listener.recv(&mut buffer)?;
        let Some(key) = std::str::from_utf8(&buffer[..size]).ok().and_then(Key::from_word) else { continue };
        if last.is_some_and(|(previous, at)| previous == key && at.elapsed() < SAME_PRESS) {
            continue;
        }
        last = Some((key, Instant::now()));
        if keys.send(key).is_err() {
            return Ok(());
        }
    }
}

/// gpu-screen-recorder command: whole screen (direct capture, no prompt), 60 fps, last
/// minute in memory, desktop audio, no cursor. `screen`: the monitor to film, else the first
/// one it finds. `script` gets called with each saved video. F9 does nothing at all without
/// `-ro`, the folder of the videos recorded next to the last minute.
pub fn command(dir: &Path, script: &Path, screen: Option<&str>) -> Vec<String> {
    let dir = dir.to_string_lossy();
    [
        "gpu-screen-recorder",
        "-w",
        screen.unwrap_or("screen"),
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
        &dir,
        "-ro",
        &dir,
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
    fn cli_keys_reach_the_session_service_once() {
        let dir = tempfile::tempdir().unwrap();
        let socket = socket_path(dir.path());
        let (keys, pressed) = std::sync::mpsc::channel();
        let path = socket.clone();
        std::thread::spawn(move || listen(&path, keys));
        for _ in 0..100 {
            if socket.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600);
        }
        send(&socket, Key::Clip).unwrap();
        // same press twice (bind loaded twice): counted once
        send(&socket, Key::Clip).unwrap();
        send(&socket, Key::Record).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(pressed.recv_timeout(wait), Ok(Key::Clip));
        assert_eq!(pressed.recv_timeout(wait), Ok(Key::Record));
        assert!(pressed.recv_timeout(Duration::from_millis(200)).is_err());
        // no service: the CLI gets an error, not a hang
        assert!(send(&dir.path().join("none.sock"), Key::Clip).is_err());
        assert_eq!(Key::from_word("save"), Some(Key::Clip));
        assert_eq!(Key::from_word("toggle\n"), Some(Key::Record));
        assert_eq!(Key::from_word("F8"), None);
    }

    #[test]
    fn vice_gets_its_key_from_us_only_when_it_cannot_read_it() {
        let root = tempfile::tempdir().unwrap();
        assert!(!vice_reads_keys(root.path()));
        for dir in ["usr/lib/udev/rules.d", "etc/udev/rules.d"] {
            fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        fs::write(root.path().join("usr/lib/udev/rules.d/70-vice-input.rules"), "TAG+=\"uaccess\"\n").unwrap();
        assert!(vice_reads_keys(root.path()));
        // go-to-linux's empty rule of the same name
        fs::write(root.path().join("etc/udev/rules.d/70-vice-input.rules"), "#\n").unwrap();
        assert!(!vice_reads_keys(root.path()));
    }

    #[test]
    fn only_files_really_in_the_clips_folder_open() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Vidéos/Last1 Panel");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("clip.mp4"), b"v").unwrap();
        fs::write(root.path().join("secret.txt"), b"s").unwrap();
        std::os::unix::fs::symlink(root.path().join("secret.txt"), folder.join("lien.mp4")).unwrap();

        assert_eq!(inside(&folder, &folder.join("clip.mp4")), Some(fs::canonicalize(folder.join("clip.mp4")).unwrap()));
        assert!(inside(&folder, &folder).is_some());
        // `..` and links out of the folder, missing files: refused
        assert_eq!(inside(&folder, &folder.join("../../secret.txt")), None);
        assert_eq!(inside(&folder, &folder.join("lien.mp4")), None);
        assert_eq!(inside(&folder, &folder.join("absent.mp4")), None);
    }

    /// The old keyboard rule goes, with the access it gave; other rules are
    /// left alone, and a PC without it isn't touched.
    #[test]
    fn old_keyboard_rule_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let etc = dir.path().join("etc");
        let dev = dir.path().join("dev");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(etc.join("udev/rules.d")).unwrap();
        fs::create_dir_all(dev.join("input")).unwrap();
        fs::write(dev.join("input/event3"), "").unwrap();
        for tool in ["udevadm", "setfacl"] {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\necho \"{tool} $*\" >> {}/calls\n", dir.path().display())).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let rule = etc.join("udev/rules.d/70-last1-panel-input.rules");
        let razer = etc.join("udev/rules.d/70-last1-panel-razer.rules");
        fs::write(&rule, "KERNEL==\"event*\", SUBSYSTEM==\"input\", TAG+=\"uaccess\"\n").unwrap();
        fs::write(&razer, "SUBSYSTEM==\"hidraw\"\n").unwrap();

        let script = format!("set -e\n{}\n", drop_old_rule_script(&etc.to_string_lossy(), &dev.to_string_lossy()));
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let run = || {
            assert!(
                std::process::Command::new("/bin/sh")
                    .args(["-c", &script])
                    .env("PATH", &path)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        run();
        assert!(!rule.exists());
        assert!(razer.exists());
        let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(
            calls,
            format!(
                "setfacl -b {}/input/event3\nudevadm control --reload\nudevadm trigger --subsystem-match=input --action=change\n",
                dev.display()
            )
        );
        // already gone: nothing more
        run();
        assert_eq!(fs::read_to_string(dir.path().join("calls")).unwrap(), calls);
    }

    /// Package update (pacman runs it as root): same removal as the root scripts.
    #[test]
    fn package_update_removes_the_old_keyboard_rule() {
        let install = include_str!("../../packaging/arch/last1-panel.install");
        for line in drop_old_rule_script("/etc", "/dev").lines() {
            assert!(install.contains(line.trim()), "{line}");
        }

        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(dir.path().join("etc/udev/rules.d")).unwrap();
        fs::create_dir_all(dir.path().join("dev/input")).unwrap();
        fs::write(dir.path().join("dev/input/event0"), "").unwrap();
        for tool in ["udevadm", "setfacl"] {
            let path = bin.join(tool);
            fs::write(&path, format!("#!/bin/sh\necho \"{tool} $*\" >> {}/calls\n", dir.path().display())).unwrap();
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let rule = dir.path().join("etc/udev/rules.d/70-last1-panel-input.rules");
        fs::write(&rule, "KERNEL==\"event*\", SUBSYSTEM==\"input\", TAG+=\"uaccess\"\n").unwrap();
        let root = dir.path().display().to_string();
        let script = install
            .replace("/etc/udev", &format!("{root}/etc/udev"))
            .replace("/dev/input", &format!("{root}/dev/input"));
        let path = format!("{}:/usr/bin:/bin", bin.display());
        for function in ["post_upgrade", "post_install"] {
            let status = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("set -e\n{script}\n{function}")])
                .env("PATH", &path)
                .status()
                .unwrap();
            assert!(status.success(), "{function}");
            assert!(!rule.exists());
        }
        // removed once, the second run found nothing to do
        assert_eq!(
            fs::read_to_string(dir.path().join("calls")).unwrap(),
            format!(
                "setfacl -b {root}/dev/input/event0\nudevadm control --reload\nudevadm trigger --subsystem-match=input --action=change\n"
            )
        );
    }

    #[test]
    fn recorder_keeps_the_last_minute_of_the_games_screen() {
        let (dir, script) = (Path::new("/home/j/Vidéos/Last1 Panel"), Path::new("/tmp/clip-saved.sh"));
        let joined = command(dir, script, None).join(" ");
        assert!(joined.starts_with("gpu-screen-recorder -w screen -f 60 -r 60"), "{joined}");
        let folders = "-o /home/j/Vidéos/Last1 Panel -ro /home/j/Vidéos/Last1 Panel";
        assert!(joined.ends_with(&format!("-sc /tmp/clip-saved.sh {folders}")), "{joined}");
        assert_eq!(command(dir, script, Some("DP-2"))[..3], ["gpu-screen-recorder", "-w", "DP-2"]);
    }
}
