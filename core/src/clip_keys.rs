//! F8 and F9 for clips (clips.rs) as desktop shortcuts. The desktop hands them
//! over even while a game has the keyboard, and runs `last1-panel-cli clip
//! save` / `clip toggle`, which pass the key to the session service. Nothing
//! reads the keyboards.
//! - Hyprland 0.57+ (Lua): `last1-panel-clips.lua`, loaded by hyprland.lua
//!   (hypr_lua.rs), applied right away with `hyprctl eval` when it changes.
//! - Hyprland up to 0.56: `hyprctl keyword bindn`, checked again on every
//!   call since a config reload drops them. Nothing goes into hyprland.conf,
//!   so its conversion to Lua never copies them.
//! - KDE Plasma: global shortcuts on the actions of `last1-panel-clips.desktop`
//!   (`X-KDE-Shortcuts`, like Spectacle), hidden from the menu. kglobalaccel
//!   picks it up when the app list is rebuilt (kbuildsycoca6) and at login.
//!
//! On Hyprland the bind doesn't keep the key (`non_consuming`): the game still
//! gets F8 and F9, as before. A KDE global shortcut keeps it, so no key is
//! taken for nothing: see [`wanted`].

use crate::clips::Key;
use crate::display::{hypr_health, hypr_lua};
use crate::error::CoreResult;
use crate::exec::Exec;
use crate::system::desktop::Desktop;
use crate::system::update_check::needs_lua;
use std::fs;
use std::path::{Path, PathBuf};

/// Lua file loaded by hyprland.lua.
pub const HYPR_FILE: &str = "last1-panel-clips.lua";
/// App file kglobalaccel reads the shortcuts from.
pub const KDE_FILE: &str = "last1-panel-clips.desktop";
/// Same with F9 alone, for Vice. A file of its own: kglobalaccel reads one's shortcuts
/// once, changing them in place would leave F8 taken.
pub const KDE_VICE_FILE: &str = "last1-panel-vice.desktop";

const BOTH: &[Key] = &[Key::Clip, Key::Record];
const VICE: &[Key] = &[Key::Record];

/// Keys to take from the desktop. None while clips are off, games use F8 and F9 too
/// (quick load…). Vice does the clips: F9 only, passed on to it.
pub fn wanted(enabled: bool, vice: bool) -> &'static [Key] {
    match (vice, enabled) {
        (true, _) => VICE,
        (false, true) => BOTH,
        (false, false) => &[],
    }
}

/// `'…/last1-panel-cli' clip save`, for a shell.
pub fn command(cli: &Path, key: Key) -> String {
    let cli = cli.to_string_lossy().replace('\'', r"'\''");
    format!("'{cli}' clip {}", key.word())
}

/// The same for a desktop file's Exec (its own quoting rules).
fn desktop_exec(cli: &Path, key: Key) -> String {
    let cli = cli.to_string_lossy();
    let quoted = if cli.chars().any(|c| " \t\"'\\><~|&;$*?#()`".contains(c)) {
        let escaped: String = cli
            .chars()
            .flat_map(|c| if "\"`$\\".contains(c) { vec!['\\', c] } else { vec![c] })
            .collect::<String>()
            .replace('%', "%%");
        format!("\"{escaped}\"")
    } else {
        cli.replace('%', "%%")
    };
    format!("{quoted} clip {}", key.word())
}

fn hypr_lua_text(cli: &Path, keys: &[Key]) -> String {
    let binds: String = keys.iter().map(|key| format!("{}\n", hypr_lua_bind(cli, *key))).collect();
    format!(
        "-- Clips de jeu Last1 Panel : F8 garde la dernière minute, F9 lance ou arrête une vidéo.\n-- Last1 Panel réécrit ce fichier à chaque ouverture de session.\n{binds}"
    )
}

fn hypr_lua_bind(cli: &Path, key: Key) -> String {
    format!(
        "hl.bind({}, hl.dsp.exec_cmd({}), {{ non_consuming = true }})",
        hypr_lua::string(key.key_name()),
        hypr_lua::string(&command(cli, key))
    )
}

fn kde_text(cli: &Path, keys: &[Key]) -> String {
    let names = |key: Key| match key {
        Key::Clip => ("Clip : la dernière minute du jeu", "Clip: the game's last minute"),
        Key::Record if keys == VICE => ("Clip du jeu avec Vice", "Game clip with Vice"),
        Key::Record => ("Lancer ou arrêter une vidéo du jeu", "Start or stop a video of the game"),
    };
    let comment = if keys == VICE {
        "Clips de jeu avec Vice : F9 garde un clip"
    } else {
        "Clips de jeu : F8 garde la dernière minute, F9 lance ou arrête une vidéo"
    };
    let actions: String = keys.iter().map(|key| format!("{};", key.word())).collect();
    let mut text = format!(
        "[Desktop Entry]
Type=Application
Name=Last1 Panel
Comment={comment}
Exec={}
Icon=last1-panel
NoDisplay=true
StartupNotify=false
Actions={actions}
",
        desktop_exec(cli, keys[0]),
    );
    for key in keys {
        let (french, english) = names(*key);
        text.push_str(&format!(
            "
[Desktop Action {}]
Name={french}
Name[en]={english}
Exec={}
X-KDE-Shortcuts={}
",
            key.word(),
            desktop_exec(cli, *key),
            key.key_name(),
        ));
    }
    text
}

/// Writes `text` to `path` unless it's already there. True if it changed.
fn write_if_changed(path: &Path, text: &str) -> CoreResult<bool> {
    if fs::read_to_string(path).is_ok_and(|current| current == text) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("last1-panel.new");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)?;
    Ok(true)
}

pub struct ClipKeys<'a> {
    /// Tools with the session's env (kbuildsycoca6 needs its XDG_DATA_DIRS).
    pub exec: &'a dyn Exec,
    /// ~/.config/hypr
    pub hypr_dir: PathBuf,
    /// ~/.local/share/applications
    pub applications: PathBuf,
    /// The CLI the shortcuts run.
    pub cli: PathBuf,
}

impl ClipKeys<'_> {
    /// Puts these keys in place on this desktop if they aren't, and gives the others back.
    /// Cheap when nothing changes, the session service calls it again and again.
    pub fn ensure(&self, desktop: Desktop, keys: &[Key]) -> CoreResult<()> {
        if desktop == Desktop::Plasma {
            return self.kde(keys);
        }
        // Hyprland, even when the service started before it set the env
        match hypr_health::running_version(self.exec) {
            Some(version) if needs_lua(&version) => self.hypr_lua(keys),
            Some(_) => self.hypr_keyword(keys),
            None => Ok(()),
        }
    }

    fn hyprctl(&self, args: &[&str]) -> CoreResult<crate::exec::Output> {
        let mut all: Vec<String> = vec!["-i".into(), "0".into()];
        all.extend(args.iter().map(|arg| arg.to_string()));
        self.exec.run_ok("hyprctl", &all)
    }

    fn hypr_lua(&self, keys: &[Key]) -> CoreResult<()> {
        // never a hyprland.lua of our own: that one is the player's (or
        // go-to-linux's), the conversion takes care of a missing one
        if !hypr_lua::uses_lua(&self.hypr_dir) {
            return Ok(());
        }
        let file = self.hypr_dir.join(HYPR_FILE);
        let current = fs::read_to_string(&file).unwrap_or_default();
        let text = hypr_lua_text(&self.cli, keys);
        if current == text && hypr_lua::is_required(&self.hypr_dir, HYPR_FILE) || current.is_empty() && keys.is_empty()
        {
            return Ok(());
        }
        // now, then for good (next start or reload). A bind loaded twice in the
        // meantime counts once (clips::listen), one no longer wanted keeps
        // nothing from the game until then
        for key in keys {
            let bind = hypr_lua_bind(&self.cli, *key);
            if !current.contains(&bind) {
                self.hyprctl(&["eval", &bind])?;
            }
        }
        write_if_changed(&file, &text)?;
        hypr_lua::ensure_required(&self.hypr_dir, HYPR_FILE)
    }

    fn hypr_keyword(&self, keys: &[Key]) -> CoreResult<()> {
        let binds = self.hyprctl(&["-j", "binds"])?;
        let binds: serde_json::Value = serde_json::from_str(&binds.stdout).unwrap_or_default();
        for key in keys {
            let command = command(&self.cli, *key);
            let bound = binds.as_array().into_iter().flatten().any(|bind| {
                bind["dispatcher"] == "exec" && bind["arg"].as_str().map(str::trim) == Some(command.as_str())
            });
            if !bound {
                self.hyprctl(&["keyword", "bindn", &format!(", {}, exec, {command}", key.key_name())])?;
            }
        }
        Ok(())
    }

    fn kde(&self, keys: &[Key]) -> CoreResult<()> {
        let mut changed = false;
        for (file, its_keys) in [(KDE_FILE, BOTH), (KDE_VICE_FILE, VICE)] {
            let path = self.applications.join(file);
            if its_keys == keys {
                changed |= write_if_changed(&path, &kde_text(&self.cli, keys))?;
            } else if path.exists() {
                fs::remove_file(&path)?;
                changed = true;
            }
        }
        if changed {
            // kglobalaccel (in KWin) sees it when the app list gets rebuilt: a new
            // file takes its keys, one that's gone lets go of them
            let _ = self.exec.run("kbuildsycoca6", &[]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};

    fn ok(stdout: &str) -> Output {
        Output { status: 0, stdout: stdout.into(), stderr: String::new() }
    }

    const CLI: &str = "/usr/bin/last1-panel-cli";

    fn keys<'a>(exec: &'a FakeExec, dir: &Path) -> ClipKeys<'a> {
        ClipKeys { exec, hypr_dir: dir.join("hypr"), applications: dir.join("applications"), cli: PathBuf::from(CLI) }
    }

    fn version(v: &str) -> Output {
        ok(&format!(r#"{{"tag": "v{v}", "version": "{v}"}}"#))
    }

    #[test]
    fn commands_run_the_cli() {
        assert_eq!(command(Path::new(CLI), Key::Clip), "'/usr/bin/last1-panel-cli' clip save");
        assert_eq!(command(Path::new("/home/l'a/x"), Key::Record), r"'/home/l'\''a/x' clip toggle");
        assert_eq!(desktop_exec(Path::new(CLI), Key::Clip), "/usr/bin/last1-panel-cli clip save");
        assert_eq!(desktop_exec(Path::new("/home/a b/cli"), Key::Record), "\"/home/a b/cli\" clip toggle");
    }

    #[test]
    fn hyprland_lua_binds_f8_and_f9_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("hypr")).unwrap();
        let exec = FakeExec::new().on_args("hyprctl", &["-i", "0", "-j", "version"], version("0.57.1"));
        let keys = keys(&exec, dir.path());
        // no hyprland.lua yet: none made up
        keys.ensure(Desktop::Hyprland, BOTH).unwrap();
        assert!(!dir.path().join("hypr/hyprland.lua").exists() && !dir.path().join("hypr").join(HYPR_FILE).exists());
        fs::write(dir.path().join("hypr/hyprland.lua"), "require(\"./signal.lua\")\n").unwrap();

        keys.ensure(Desktop::Hyprland, BOTH).unwrap();
        let lua = fs::read_to_string(dir.path().join("hypr").join(HYPR_FILE)).unwrap();
        let f8 = r#"hl.bind("F8", hl.dsp.exec_cmd("'/usr/bin/last1-panel-cli' clip save"), { non_consuming = true })"#;
        let f9 =
            r#"hl.bind("F9", hl.dsp.exec_cmd("'/usr/bin/last1-panel-cli' clip toggle"), { non_consuming = true })"#;
        assert!(lua.contains(f8) && lua.contains(f9), "{lua}");
        let main = fs::read_to_string(dir.path().join("hypr/hyprland.lua")).unwrap();
        assert!(main.contains("pcall(require, \"./last1-panel-clips.lua\")"), "{main}");
        let evals: Vec<String> =
            exec.calls().into_iter().filter(|(_, a)| a[2] == "eval").map(|(_, a)| a[3].clone()).collect();
        assert_eq!(evals, [f8, f9]);

        // already in place: no second bind
        keys.ensure(Desktop::Hyprland, BOTH).unwrap();
        assert_eq!(exec.calls().iter().filter(|(_, a)| a[2] == "eval").count(), 2);
    }

    #[test]
    fn older_hyprland_gets_them_back_after_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let bound = r#"[{"key": "F8", "dispatcher": "exec", "arg": "'/usr/bin/last1-panel-cli' clip save"},
            {"key": "Q", "dispatcher": "killactive", "arg": ""}]"#;
        let exec = FakeExec::new().on_args("hyprctl", &["-i", "0", "-j", "version"], version("0.56.2")).on_args(
            "hyprctl",
            &["-i", "0", "-j", "binds"],
            ok(bound),
        );
        keys(&exec, dir.path()).ensure(Desktop::Other, BOTH).unwrap();
        let keywords: Vec<Vec<String>> =
            exec.calls().into_iter().filter(|(_, a)| a[2] == "keyword").map(|(_, a)| a).collect();
        // F8 still there, F9 dropped (reload): only F9 comes back
        assert_eq!(keywords, [["-i", "0", "keyword", "bindn", ", F9, exec, '/usr/bin/last1-panel-cli' clip toggle"]]);
        // nothing written to the player's config
        assert!(!dir.path().join("hypr").exists());
    }

    #[test]
    fn plasma_gets_global_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let exec = FakeExec::new();
        let keys = keys(&exec, dir.path());
        keys.ensure(Desktop::Plasma, BOTH).unwrap();
        let text = fs::read_to_string(dir.path().join("applications").join(KDE_FILE)).unwrap();
        for expected in [
            "NoDisplay=true",
            "Actions=save;toggle;",
            "[Desktop Action save]\nName=Clip : la dernière minute du jeu\nName[en]=Clip: the game's last minute\nExec=/usr/bin/last1-panel-cli clip save\nX-KDE-Shortcuts=F8\n",
            "Exec=/usr/bin/last1-panel-cli clip toggle\nX-KDE-Shortcuts=F9\n",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
        assert_eq!(exec.calls(), [("kbuildsycoca6".to_string(), Vec::new())]);
        // unchanged: no rebuild
        keys.ensure(Desktop::Plasma, BOTH).unwrap();
        assert_eq!(exec.calls().len(), 1);
    }

    /// Plasma keeps a shortcut's key from every program, games included.
    #[test]
    fn keys_go_back_to_the_games_when_clips_are_off() {
        assert_eq!(wanted(true, false), [Key::Clip, Key::Record]);
        assert!(wanted(false, false).is_empty());
        assert_eq!(wanted(true, true), [Key::Record]);

        let dir = tempfile::tempdir().unwrap();
        let exec = FakeExec::new();
        let keys = keys(&exec, dir.path());
        let shortcuts = || -> Vec<String> {
            let mut files: Vec<_> = fs::read_dir(&keys.applications).into_iter().flatten().flatten().collect();
            files.sort_by_key(fs::DirEntry::file_name);
            let text: String = files.iter().map(|file| fs::read_to_string(file.path()).unwrap()).collect();
            text.lines().filter_map(|line| line.strip_prefix("X-KDE-Shortcuts=").map(str::to_string)).collect()
        };
        // never turned on: nothing to rebuild
        keys.ensure(Desktop::Plasma, wanted(false, false)).unwrap();
        assert!(shortcuts().is_empty() && exec.calls().is_empty());
        keys.ensure(Desktop::Plasma, wanted(true, false)).unwrap();
        assert_eq!(shortcuts(), ["F8", "F9"]);
        // Vice installed: its key only
        keys.ensure(Desktop::Plasma, wanted(true, true)).unwrap();
        assert_eq!(shortcuts(), ["F9"]);
        assert!(!keys.applications.join(KDE_FILE).exists());
        // turned off
        keys.ensure(Desktop::Plasma, wanted(false, false)).unwrap();
        assert!(shortcuts().is_empty());
        assert_eq!(exec.calls().len(), 3);
    }

    #[test]
    fn hyprland_lua_file_follows_the_keys() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("hypr")).unwrap();
        fs::write(dir.path().join("hypr/hyprland.lua"), "require(\"./signal.lua\")\n").unwrap();
        let exec = FakeExec::new().on_args("hyprctl", &["-i", "0", "-j", "version"], version("0.57.1"));
        let keys = keys(&exec, dir.path());
        let file = dir.path().join("hypr").join(HYPR_FILE);
        keys.ensure(Desktop::Hyprland, &[]).unwrap();
        assert!(!file.exists());
        keys.ensure(Desktop::Hyprland, BOTH).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap().matches("hl.bind(").count(), 2);
        let evals = || exec.calls().iter().filter(|(_, a)| a[2] == "eval").count();
        assert_eq!(evals(), 2);
        // F9 alone: already bound, not a second time
        keys.ensure(Desktop::Hyprland, VICE).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"F9\"") && !text.contains("\"F8\""), "{text}");
        assert_eq!(evals(), 2);
        keys.ensure(Desktop::Hyprland, &[]).unwrap();
        assert!(!fs::read_to_string(&file).unwrap().contains("hl.bind("));
    }

    #[test]
    fn nothing_outside_hyprland_and_plasma() {
        let dir = tempfile::tempdir().unwrap();
        let exec = FakeExec::new().without("hyprctl");
        keys(&exec, dir.path()).ensure(Desktop::Other, BOTH).unwrap();
        assert!(!dir.path().join("hypr").exists() && !dir.path().join("applications").exists());
    }
}
