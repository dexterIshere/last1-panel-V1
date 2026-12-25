//! The session's desktop: Hyprland (go-to-linux's Signal desktop) or KDE Plasma.

use crate::error::{CoreError, CoreResult};
use crate::exec::{which, without_appimage_env};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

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
pub fn reopen_window(program: &Path) {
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

    open_window(program);
}

/// Opens the Last1 Panel window (`program`) from the session service.
pub fn open_window(program: &Path) {
    let _ = launch(&program.to_string_lossy(), &[], &session_env());
}

/// Starts a program that lives on its own, however whoever started it ends. systemd closes
/// everything a unit started along with it: the window opened from the tray icon took Steam
/// or a video down when closed, and the one reopened after an update went away with the
/// service restarting. So it gets its own scope, with our environment (plus `env`).
pub fn launch(program: &str, args: &[&str], env: &BTreeMap<String, String>) -> CoreResult<()> {
    if which(program).is_none() {
        return Err(CoreError::MissingTool(program.to_string()));
    }
    launch_by("systemd-run", program, args, env)
}

/// `launch`, with the program that makes the scope.
fn launch_by(systemd_run: &str, program: &str, args: &[&str], env: &BTreeMap<String, String>) -> CoreResult<()> {
    let start = |command: &mut Command| {
        without_appimage_env(command);
        command.args(args).envs(env).stdin(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()
    };

    // the shell writes a line once it's in the scope, then turns into the program: until
    // then we can't end without taking it along
    let mut scoped = Command::new(systemd_run);
    scoped
        .args(["--user", "--scope", "--collect", "--quiet", "--"])
        .args(["/bin/sh", "-c", "echo; exec \"$0\" \"$@\" >/dev/null"])
        .arg(program)
        .stdout(Stdio::piped());
    let scoped = start(&mut scoped).ok().and_then(|mut child| {
        let ready = child.stdout.take().is_some_and(|mut out| out.read_exact(&mut [0]).is_ok());
        if !ready {
            let _ = child.wait();
        }
        ready.then_some(child)
    });
    // no systemd: started as is
    let mut child = match scoped {
        Some(child) => child,
        None => start(Command::new(program).stdout(Stdio::null()))?,
    };
    // a child nobody waits for stays around as a zombie
    std::thread::spawn(move || child.wait());
    Ok(())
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

/// A question on screen (`ask`).
#[derive(Default)]
pub struct Question(Arc<Mutex<Option<Child>>>);

impl Question {
    /// Takes the bubble away if it's still there (`answer` then gets false).
    pub fn close(&self) {
        if let Ok(mut bubble) = self.0.lock()
            && let Some(bubble) = bubble.as_mut()
            && matches!(bubble.try_wait(), Ok(None))
        {
            // notify-send closes its bubble on ctrl-c
            // SAFETY: kill(2) on a process we spawned and haven't waited for yet
            unsafe { libc::kill(bubble.id() as i32, libc::SIGINT) };
        }
    }
}

/// Notification with a button that stays until the user answers, days later maybe:
/// `answer` gets true if they clicked it, false if they closed it. The button is also
/// the `default` action: mako (Signal desktop) shows no buttons and a click on the
/// bubble only fires that one, Plasma fires it on a bubble click too.
pub fn ask(message: &str, button: &str, answer: impl FnOnce(bool) + Send + 'static) -> Question {
    ask_by("notify-send", message, button, answer)
}

/// `ask`, with the program that shows the bubble.
fn ask_by(notify_send: &str, message: &str, button: &str, answer: impl FnOnce(bool) + Send + 'static) -> Question {
    let mut bubble = Command::new(notify_send)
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
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok();
    let output = bubble.as_mut().and_then(|bubble| bubble.stdout.take());
    let bubble = Arc::new(Mutex::new(bubble));
    let asked = Arc::clone(&bubble);
    std::thread::spawn(move || {
        // ends once it's answered, `close` can still reach the bubble until then
        let said = output.and_then(|output| std::io::read_to_string(output).ok()).unwrap_or_default();
        if let Ok(mut bubble) = asked.lock()
            && let Some(bubble) = bubble.as_mut()
        {
            let _ = bubble.wait();
        }
        answer(clicked(&said));
    });
    Question(bubble)
}

/// notify-send's answer: the button, or a click on the bubble.
fn clicked(stdout: &str) -> bool {
    matches!(stdout.trim(), "yes" | "default")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn desktop(vars: &[(&str, &str)]) -> Desktop {
        let vars: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Desktop::from_env(|name| vars.get(name).cloned())
    }

    fn script(path: PathBuf, body: &str) -> PathBuf {
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        path
    }

    /// What we start gets its own scope before we go on, and starts even without systemd.
    #[test]
    fn what_we_start_lives_on_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let (calls, scope) = (dir.path().join("calls"), dir.path().join("scope"));
        let steam = script(
            dir.path().join("steam"),
            &format!("echo \"$*, $LANGUE, $(cat {0})\" >> {1}", scope.display(), calls.display()),
        );
        let env = BTreeMap::from([("LANGUE".to_string(), "fr".to_string())]);
        let start = |systemd_run: &str| {
            let _ = fs::remove_file(&calls);
            fs::write(&scope, "none").unwrap();
            launch_by(systemd_run, &steam.to_string_lossy(), &["-silent", "a b"], &env).unwrap();
            let there = fs::read_to_string(&scope).unwrap();
            let started = Instant::now();
            while !calls.exists() && started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            (there, fs::read_to_string(&calls).unwrap_or_default())
        };

        // the scope takes a moment: we come back once the program is in it
        let systemd_run = script(
            dir.path().join("systemd-run"),
            &format!(
                "while [ \"$1\" != -- ]; do shift; done; shift\nsleep 0.3\necho -n mine > {}\nexec \"$@\"",
                scope.display()
            ),
        );
        assert_eq!(start(&systemd_run.to_string_lossy()), ("mine".into(), "-silent a b, fr, mine\n".into()));
        // systemd refuses, or isn't there
        let refuses = script(dir.path().join("refuses"), "echo 'Failed to connect to bus' >&2; exit 1");
        for systemd_run in [refuses.to_string_lossy().as_ref(), "/nothing/systemd-run"] {
            assert_eq!(start(systemd_run), ("none".into(), "-silent a b, fr, none\n".into()));
        }
        assert!(launch("last1-no-such-program", &[], &env).is_err());
    }

    #[test]
    fn button_or_click_on_the_bubble() {
        assert!(clicked("yes\n") && clicked("default\n"));
        assert!(!clicked("") && !clicked("2\n"));
    }

    /// The bubble doesn't hold up whoever asked, and goes away if it has nothing left to ask.
    #[test]
    fn a_question_waits_on_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let closed = dir.path().join("closed");
        let bubble = |name: &str, body: &str| script(dir.path().join(name), body);
        let ask = |program: &Path| {
            let (send, answers) = std::sync::mpsc::channel();
            (ask_by(&program.to_string_lossy(), "?", "Oui", move |yes| send.send(yes).unwrap()), answers)
        };
        let soon = Duration::from_secs(5);

        let (_question, answers) = ask(&bubble("clicks", "sleep 0.2; echo yes"));
        assert_eq!(answers.recv_timeout(soon), Ok(true));
        let (_question, answers) = ask(&bubble("dismisses", "sleep 0.2"));
        assert_eq!(answers.recv_timeout(soon), Ok(false));
        let (question, answers) = ask(Path::new("/nothing/notify-send"));
        assert_eq!(answers.recv_timeout(soon), Ok(false));
        question.close();

        // nobody there: like notify-send, ends on ctrl-c, saying nothing
        let waits =
            format!("trap 'echo bye > {0}; exit 0' INT; touch {0}\nwhile :; do sleep 0.05; done", closed.display());
        let (question, answers) = ask(&bubble("waits", &waits));
        let started = Instant::now();
        while !closed.exists() && started.elapsed() < soon {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(answers.try_recv().is_err(), "still on screen");
        question.close();
        assert_eq!(answers.recv_timeout(soon), Ok(false));
        assert_eq!(fs::read_to_string(&closed).unwrap(), "bye\n");
        // already gone: nobody else gets our signal
        question.close();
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
