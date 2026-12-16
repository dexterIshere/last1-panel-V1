//! The session's desktop: Hyprland (go-to-linux's Signal desktop) or KDE Plasma.

use serde::Serialize;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Desktop {
    Hyprland,
    Plasma,
    /// Any other Wayland desktop or an X11 session: no display settings.
    Other,
}

impl Desktop {
    /// From the session's env vars.
    pub fn detect() -> Self {
        Self::from_env(|name| std::env::var(name).ok())
    }

    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Self {
        if var("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|value| !value.is_empty()) {
            return Self::Hyprland;
        }
        let current = var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let wayland = var("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
            || var("XDG_SESSION_TYPE").as_deref() == Some("wayland");
        if wayland && current.split(':').any(|name| name.eq_ignore_ascii_case("KDE")) {
            Self::Plasma
        } else if current.split(':').any(|name| name == "Hyprland") {
            Self::Hyprland
        } else {
            Self::Other
        }
    }
}

/// Env vars the desktop handed to systemd (Hyprland through
/// dbus-update-activation-environment, Plasma on its own). The session service
/// starts before the desktop, so it reads them again every time.
pub fn session_env() -> BTreeMap<String, String> {
    let text = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .stderr(Stdio::null())
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    text.lines().filter_map(|line| line.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// Closes this user's Last1 Panel windows (package or AppImage, the binary is
/// `last1-panel`). `last1-panel-cli` and games aren't touched.
pub fn close_windows() {
    let mut command = Command::new("pkill");
    command.args(["-TERM", "-x", "last1-panel"]).args(this_user());
    let _ = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// `-u <uid>`: this user's windows only.
fn this_user() -> Vec<String> {
    std::fs::metadata("/proc/self")
        .map(|meta| vec!["-u".to_string(), std::os::unix::fs::MetadataExt::uid(&meta).to_string()])
        .unwrap_or_default()
}

/// Does this user have a Last1 Panel window open?
pub fn window_open() -> bool {
    Command::new("pgrep")
        .args(["-x", "last1-panel"])
        .args(this_user())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Reopens the open window with `program` (the version just installed) so an
/// update never leaves it on the old one. Does nothing if none is open.
pub fn reopen_window(program: &std::path::Path) {
    if !window_open() {
        return;
    }

    close_windows();
    for _ in 0..50 {
        if !window_open() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let mut command = Command::new(program);
    command.envs(session_env()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::exec::without_appimage_env(&mut command);
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let _ = command.spawn();
}

/// Desktop notification, sent from the session service.
pub fn notify(message: &str) {
    let _ = Command::new("notify-send")
        .args(["--app-name=Last1 Panel", "--icon=last1-panel", "Last1 Panel", message])
        .envs(session_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Notification with a button that stays until the user answers. True if they
/// clicked it (notify-send waits), closing it does nothing. The button is also the
/// `default` action: mako (Signal desktop) shows no buttons and a click on the
/// bubble only fires that one, Plasma fires it on a bubble click too.
pub fn ask(message: &str, button: &str) -> bool {
    Command::new("notify-send")
        .args([
            "--app-name=Last1 Panel",
            "--icon=last1-panel",
            "--urgency=critical",
            &format!("--action=yes={button}"),
            &format!("--action=default={button}"),
        ])
        .args(["Last1 Panel", message])
        .envs(session_env())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| clicked(&String::from_utf8_lossy(&output.stdout)))
}

/// notify-send's answer: the button, or a click on the bubble.
fn clicked(stdout: &str) -> bool {
    matches!(stdout.trim(), "yes" | "default")
}

/// Opens the Last1 Panel window (`program`), outside the service.
pub fn open_window(program: &std::path::Path) {
    let mut command = Command::new(program);
    command.envs(session_env()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::exec::without_appimage_env(&mut command);
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let _ = command.spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn desktop(vars: &[(&str, &str)]) -> Desktop {
        let vars: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Desktop::from_env(|name| vars.get(name).cloned())
    }

    #[test]
    fn button_or_click_on_the_bubble() {
        assert!(clicked("yes\n") && clicked("default\n"));
        assert!(!clicked("") && !clicked("2\n"));
    }

    #[test]
    fn recognises_sessions() {
        assert_eq!(
            desktop(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc"), ("XDG_CURRENT_DESKTOP", "Hyprland")]),
            Desktop::Hyprland
        );
        assert_eq!(desktop(&[("XDG_CURRENT_DESKTOP", "KDE"), ("WAYLAND_DISPLAY", "wayland-0")]), Desktop::Plasma);
        // Plasma on X11: KWin X11 doesn't read the profiles the same way
        assert_eq!(desktop(&[("XDG_CURRENT_DESKTOP", "KDE"), ("XDG_SESSION_TYPE", "x11")]), Desktop::Other);
        assert_eq!(desktop(&[("XDG_CURRENT_DESKTOP", "GNOME"), ("WAYLAND_DISPLAY", "wayland-0")]), Desktop::Other);
        assert_eq!(desktop(&[]), Desktop::Other);
    }
}
