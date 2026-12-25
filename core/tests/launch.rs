//! `last1-panel-cli run`, the real binary with fake tools in front: whatever breaks there,
//! the game starts, once, with its own arguments.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// Real powerprofilesctl on a CPU without the "performance" profile: quits before the game.
const NO_PERFORMANCE: &str = "echo \"Cannot hold profile 'performance' as it is not available\" >&2; exit 1";

struct Pc {
    home: tempfile::TempDir,
}

impl Pc {
    /// Every launch aid installed and working. Each one leaves its mark in the game's env.
    fn new() -> Self {
        let pc = Self { home: tempfile::tempdir().unwrap() };
        let options = "while [ \"${1#--}\" != \"$1\" ]; do shift; done;";
        pc.tool("true", "exit 0")
            .tool("systemd-inhibit", &format!("{options} export AWAKE=1; exec \"$@\""))
            .tool("powerprofilesctl", "while [ \"$1\" != -- ]; do shift; done; shift; export FULL_SPEED=1; exec \"$@\"")
            .tool("mangohud", "[ \"$1\" = --version ] && echo 0.8.5 && exit; export HUD=1; exec \"$@\"")
            // the game: one line per start
            .tool("game", "echo \"$*|$AWAKE$FULL_SPEED$HUD|$PROTON_USE_XALIA\" >>\"$HOME/started\"")
    }

    fn tool(self, name: &str, script: &str) -> Self {
        let path = self.home.path().join("bin").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    /// Launches the game through Last1 Panel, gives back what it left behind.
    fn launch(&self, args: &[&OsStr]) -> Vec<u8> {
        let home = self.home.path();
        let status = Command::new(env!("CARGO_BIN_EXE_last1-panel-cli"))
            .arg("run")
            .arg(home.join("bin/game"))
            .args(args)
            .env_clear()
            .env("HOME", home)
            .env("PATH", home.join("bin"))
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        fs::read(home.join("started")).unwrap_or_default()
    }

    fn launch_plain(&self) -> String {
        String::from_utf8(self.launch(&[OsStr::new("-dx12"), OsStr::new("two words")])).unwrap()
    }
}

#[test]
fn game_gets_every_working_aid() {
    assert_eq!(Pc::new().launch_plain(), "-dx12 two words|111|0\n");
}

#[test]
fn steam_launch_option_goes_through_us() {
    let pc = Pc::new();
    let home = pc.home.path();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_last1-panel-cli"), home.join("bin/last1-panel-cli")).unwrap();
    // Steam puts the game's command in place of %command%, then /bin/sh runs the lot
    let option = last1_panel_core::games::steam::wrap("%command% -novid");
    let line = option.replace(&last1_panel_core::paths::cli().display().to_string(), "last1-panel-cli");
    let status = Command::new("/bin/sh")
        .args(["-c", &line.replace("%command%", "game -dx12")])
        .env_clear()
        .env("HOME", home)
        .env("PATH", home.join("bin"))
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(fs::read_to_string(home.join("started")).unwrap(), "-dx12 -novid|111|0\n");
}

#[test]
fn game_starts_without_the_performance_profile() {
    let pc = Pc::new().tool("powerprofilesctl", NO_PERFORMANCE);
    // still kept awake and measured
    assert_eq!(pc.launch_plain(), "-dx12 two words|11|0\n");
}

#[test]
fn game_starts_when_every_aid_is_broken() {
    let pc = Pc::new()
        .tool("powerprofilesctl", "echo \"ModuleNotFoundError: No module named 'gi'\" >&2; exit 1")
        .tool("systemd-inhibit", "echo 'Failed to inhibit: Access denied' >&2; exit 1")
        .tool("mangohud", "exit 127");
    assert_eq!(pc.launch_plain(), "-dx12 two words||0\n");
}

#[test]
fn game_starts_when_we_crash() {
    // a folder name that isn't UTF-8 (old Windows or Latin-1 disk): reading our arguments panics
    let folder = OsString::from(OsStr::from_bytes(b"/jeux/caf\xe9"));
    assert_eq!(Pc::new().launch(&[&folder]), b"/jeux/caf\xe9||\n");
}

#[test]
fn game_starts_when_something_never_answers() {
    // settings nobody ever finishes writing: reading them hangs
    let pc = Pc::new();
    let settings = pc.home.path().join(".config/last1-panel");
    fs::create_dir_all(&settings).unwrap();
    assert!(mkfifo(&settings.join("settings.json")));
    assert_eq!(pc.launch_plain(), "-dx12 two words||\n");
}

fn mkfifo(path: &Path) -> bool {
    Command::new("mkfifo").arg(path).status().is_ok_and(|status| status.success())
}
