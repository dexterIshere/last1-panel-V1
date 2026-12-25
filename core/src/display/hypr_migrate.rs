//! Moves the player's Hyprland desktop to Lua, once and without losing
//! anything: hyprland.conf (and its `source`s) becomes hyprland.lua, scripts
//! and Waybar get rewritten. Everything is checked before it's written, and
//! what was there is kept (`.last1-panel.bak`). If a single line has no safe
//! equivalent nothing is written: the player keeps their desktop as is and
//! the reason goes into the reports.

use super::{hypr_conf, hypr_convert, hypr_lua, hypr_scripts};
use crate::error::CoreResult;
use crate::exec::Exec;
use crate::player_file;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What got done.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    pub lua: PathBuf,
    pub scripts: Vec<PathBuf>,
    pub notes: Vec<String>,
    /// The installed Hyprland already reads the conversion (otherwise only the
    /// upcoming one does, so undo it if the update doesn't happen).
    pub read_by_installed: bool,
    /// Login launches (`hl.exec_cmd(...)`).
    pub start: Vec<String>,
    /// Every file replaced and the copy of what it held (none: it's new).
    replaced: Vec<(PathBuf, Option<PathBuf>)>,
}

impl Done {
    /// Puts `text` in `path`, what was there copied first.
    fn replace(&mut self, path: &Path, text: &str) -> CoreResult<()> {
        let copy = player_file::keep_copy(path)?;
        self.replaced.push((path.to_path_buf(), copy));
        player_file::write(path, text)?;
        Ok(())
    }
}

/// Puts everything back (update cancelled after the conversion, or stopped
/// halfway). The copies stay.
pub fn rollback(done: &Done) {
    for (path, copy) in done.replaced.iter().rev() {
        let _ = match copy {
            Some(copy) => player_file::read(copy).and_then(|text| player_file::write(path, &text)).map(|_| ()),
            None => fs::remove_file(path).map_err(Into::into),
        };
    }
}

/// go-to-linux's pacman hook. It writes the Signal desktop's hyprland.lua
/// itself during the Hyprland update.
pub const GTL_HOOK: &str = "/etc/pacman.d/hooks/gtl-hyprland.hook";

/// go-to-linux's Signal desktop, which go-to-linux moves to Lua itself.
pub fn by_go_to_linux(hypr_dir: &Path, hook: &Path) -> bool {
    hypr_dir.join("gtl-machine.conf").exists() && hook.exists()
}

/// There's a hyprland.conf to convert and no real hyprland.lua yet (the
/// example Hyprland generates doesn't count).
pub fn needed(hypr_dir: &Path) -> bool {
    // Hyprland's example in its place: the player's config comes back no
    // matter what (even on the Signal desktop, if go-to-linux couldn't)
    hypr_lua::config_lost(hypr_dir)
        || !by_go_to_linux(hypr_dir, Path::new(GTL_HOOK))
            && hypr_dir.join("hyprland.conf").exists()
            && !hypr_dir.join("hyprland.lua").exists()
}

/// An installed 0.57 won't find the player's config: hyprland.conf with no
/// hyprland.lua, or Hyprland's example in its place.
pub fn lost(hypr_dir: &Path) -> bool {
    hypr_dir.join("hyprland.conf").exists()
        && (!hypr_dir.join("hyprland.lua").exists() || hypr_lua::config_lost(hypr_dir))
}

/// `Hyprland --verify-config` on a file, with the installed Hyprland (or the
/// one in a test folder, `root`).
pub fn verify(exec: &dyn Exec, root: Option<&Path>, file: &Path) -> Result<(), String> {
    // no display and no Hyprland to reach, so whatever the config launches
    // during the check (hl.exec_cmd outside an event) can't open anything
    let mut args: Vec<String> =
        ["-u", "WAYLAND_DISPLAY", "-u", "DISPLAY", "-u", "HYPRLAND_INSTANCE_SIGNATURE"].map(String::from).to_vec();
    match root {
        Some(root) => {
            args.push(format!("LD_LIBRARY_PATH={}", root.join("usr/lib").display()));
            args.push(root.join("usr/bin/Hyprland").to_string_lossy().into_owned());
        }
        None => args.push("Hyprland".into()),
    }

    args.extend(["--verify-config".into(), "-c".into(), file.to_string_lossy().into_owned()]);
    let output = exec.run("env", &args).map_err(|e| e.to_string())?;
    crate::system::update_check::verify_result(output.status, &output.stdout)
}

/// Binds on keys that don't exist ("xf86AudioPlayPause"). Older Hyprland
/// ignored them, 0.57 refuses them. If those are the only errors we comment
/// the lines out (nothing changes for the player), else `None`.
pub fn drop_unknown_keys(lua: &str, errors: &str) -> Option<(String, Vec<String>)> {
    let mut numbers = Vec::new();
    for line in errors.lines().filter(|l| !l.trim().is_empty()) {
        let (place, message) = line.split_once(": hl.bind: failed to create bind: Unknown key: ")?;
        let number: usize = place.rsplit(':').next()?.trim().parse().ok()?;
        numbers.push((number, message.trim().to_string()));
    }
    if numbers.is_empty() {
        return None;
    }

    let mut notes = Vec::new();
    let text: Vec<String> = lua
        .lines()
        .enumerate()
        .map(|(i, l)| match numbers.iter().find(|(n, _)| *n == i + 1) {
            Some((_, key)) => {
                notes.push(format!("raccourci sur « {key} » retiré : touche inconnue, sans effet avant aussi"));
                format!("-- touche inconnue, sans effet avant aussi : {l}")
            }
            None => l.to_string(),
        })
        .collect();
    Some((text.join("\n") + "\n", notes))
}

/// Writes `lua` to `file` and has Hyprland read it. Drops binds on unknown
/// keys if needed, then checks again. Returns the written text and its notes.
pub fn write_verified(
    exec: &dyn Exec,
    root: Option<&Path>,
    file: &Path,
    lua: &str,
) -> Result<(String, Vec<String>), String> {
    player_file::write(file, lua).map_err(|e| e.to_string())?;
    match verify(exec, root, file) {
        Ok(()) => Ok((lua.to_string(), Vec::new())),
        Err(errors) => {
            let (fixed, notes) = drop_unknown_keys(lua, &errors).ok_or(errors)?;
            player_file::write(file, &fixed).map_err(|e| e.to_string())?;
            verify(exec, root, file).map(|()| (fixed, notes))
        }
    }
}

/// Header of the files we converted.
const CONVERTED: &str = "-- Configuration convertie depuis hyprland.conf par Last1 Panel";

/// Options 0.57 deprecated ("deprecated config option" on every start) in a
/// file an older version of ours converted: removed (they do nothing) or
/// moved. `None` when there's nothing to change.
pub fn clean_deprecated(lua: &str) -> Option<(String, Vec<String>)> {
    let mut path: Vec<String> = Vec::new();
    let mut out = Vec::new();
    let mut moved = Vec::new();
    let mut notes = Vec::new();

    for line in lua.lines() {
        let trimmed = line.trim();
        if let Some(name) =
            trimmed.strip_suffix(" = {").filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        {
            path.push(name.to_string());
        } else if trimmed == "}," || trimmed == "}" {
            path.pop();
        } else if let Some((key, value)) = trimmed.split_once(" = ").filter(|_| !path.is_empty()) {
            let full = format!("{}:{key}", path.join(":"));
            if hypr_convert::REMOVED.contains(&full.as_str()) {
                notes.push(format!("{full} retiré (sans effet depuis Hyprland 0.57)"));
                continue;
            }
            if let Some((_, new)) = hypr_convert::MOVED.iter().find(|(old, _)| *old == full) {
                let (section, field) = new.split_once(':')?;
                moved.push(format!("hl.config({{ {section} = {{ {field} = {} }} }})", value.trim_end_matches(',')));
                notes.push(format!("{full} déplacé en {new}"));
                continue;
            }
        }
        out.push(line.replace("hl.dsp.group.lock_active(", "hl.dsp.group.lock("));
    }

    let lock = lua.contains("hl.dsp.group.lock_active(");
    if lock {
        notes.push("hl.dsp.group.lock_active remplacé par hl.dsp.group.lock".into());
    }
    if notes.is_empty() {
        return None;
    }

    let mut text = out.join("\n") + "\n";
    if !moved.is_empty() {
        text.push_str(&format!("\n-- Réglages déplacés par Hyprland 0.57\n{}\n", moved.join("\n")));
    }
    Some((text, notes))
}

/// Strips deprecated options from a hyprland.lua we converted, checked by the
/// installed Hyprland before it's written (old one kept as `.last1-panel.bak`).
/// Returns what changed, empty if nothing.
pub fn tidy(exec: &dyn Exec, hypr_dir: &Path) -> Vec<String> {
    let main = hypr_dir.join("hyprland.lua");
    let Ok(text) = player_file::read(&main) else { return Vec::new() };
    if !text.starts_with(CONVERTED) {
        return Vec::new();
    }
    let Some((clean, notes)) = clean_deprecated(&text) else { return Vec::new() };

    let staged = hypr_dir.join("hyprland.lua.last1-panel.new");
    let checked = player_file::write(&staged, &clean).is_ok() && verify(exec, None, &staged).is_ok();
    let _ = fs::remove_file(&staged);
    if checked && player_file::keep_copy(&main).is_ok() && player_file::write(&main, &clean).is_ok() {
        notes
    } else {
        Vec::new()
    }
}

/// The player's changes put on top of the Signal desktop.
#[derive(Debug, Default, PartialEq)]
pub struct Overlay {
    /// First time on this PC: `start` has to run now, and it shows. Later
    /// ones only put the file right.
    pub first: bool,
    /// Things to launch right now.
    pub start: Vec<String>,
    /// Lines that didn't carry over.
    pub skipped: Vec<String>,
}

const PERSONAL: &str = "-- Vos changements du bureau Signal (ancien hyprland.conf), repris par Last1 Panel.\n";

/// Files `personal_overlay` depends on, and when they last changed: nothing to
/// work out again until one does.
pub fn overlay_stamp(home: &Path) -> Vec<Option<SystemTime>> {
    use super::hypr_overlay::{FILE, INSTALLED_STOCK, MODEL};
    let hypr_dir = home.join(".config/hypr");
    ["hyprland.conf", "hyprland.lua", "gtl-machine.conf", FILE]
        .map(|name| hypr_dir.join(name))
        .into_iter()
        .chain([INSTALLED_STOCK, MODEL].map(PathBuf::from))
        .map(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
        .collect()
}

/// Signal desktop written by go-to-linux on 0.57: the player's changes from
/// their old hyprland.conf (wallpaper, binds, settings) go on top
/// (hypr_overlay.rs), once the installed Hyprland reads them. One worked out
/// wrong by an older version of ours (Signal shortcuts gone) is put right.
/// `None` when there's nothing to do. `installed` and `model`: what
/// go-to-linux ships (`hypr_overlay::INSTALLED_STOCK`, `MODEL`).
pub fn personal_overlay(
    exec: &dyn Exec,
    home: &Path,
    installed: &Path,
    model: &Path,
) -> Option<Result<Overlay, String>> {
    use super::hypr_overlay;
    let hypr_dir = home.join(".config/hypr");
    if !hypr_dir.join("gtl-machine.conf").exists() {
        return None;
    }

    let target = hypr_dir.join(hypr_overlay::FILE);
    let old = player_file::read(&target).ok()?;
    // hyprland.lua is the player's: with lines of their own under the Signal
    // desktop, only what we already put there is looked after
    let ours = old.starts_with(PERSONAL) && hypr_lua::is_required(&hypr_dir, hypr_overlay::FILE);
    if !ours && !hypr_overlay::signal_lua_in_place(&hypr_dir, model) {
        return None;
    }

    let installed = player_file::read(installed).ok()?;
    let overlay = hypr_overlay::personal(&hypr_dir.join("hyprland.conf"), home, &installed)?;
    if old.is_empty() && overlay.items.is_empty() {
        return None;
    }
    let conversion = hypr_convert::convert(&overlay);
    let text = format!("{PERSONAL}{}", conversion.lua);
    if old == text && hypr_lua::is_required(&hypr_dir, hypr_overlay::FILE) {
        return None;
    }

    let main = player_file::read(&hypr_dir.join("hyprland.lua")).ok()?;
    let check = hypr_dir.join("hyprland.lua.last1-panel.check");
    let checked = player_file::write(&check, &format!("{main}\n{text}"))
        .map_err(|e| e.to_string())
        .and_then(|_| verify(exec, None, &check));
    let _ = fs::remove_file(&check);
    if let Err(errors) = checked {
        return Some(Err(errors));
    }

    let placed = player_file::keep_copy(&target)
        .and_then(|_| player_file::write(&target, &text))
        .and_then(|_| hypr_lua::ensure_required(&hypr_dir, hypr_overlay::FILE));
    Some(placed.map_err(|e| e.to_string()).map(|()| Overlay {
        first: old.is_empty(),
        start: conversion.start,
        skipped: conversion.skipped,
    }))
}

/// Prepares the conversion without writing anything: the Lua text and the
/// scripts to rewrite. `Err` with whatever has no safe equivalent.
pub fn prepare(home: &Path) -> Result<(String, Vec<hypr_scripts::Change>, Vec<String>), Vec<String>> {
    let (conversion, changes, missing) = convert_all(home);
    if missing.is_empty() { Ok((conversion.lua, changes, conversion.notes)) } else { Err(missing) }
}

/// Converts hyprland.conf and the scripts, plus what has no safe equivalent.
fn convert_all(home: &Path) -> (hypr_convert::Conversion, Vec<hypr_scripts::Change>, Vec<String>) {
    let hypr_dir = home.join(".config/hypr");
    let config = hypr_conf::Config::read(&hypr_dir.join("hyprland.conf"), home);
    let conversion = hypr_convert::convert(&config);
    let changes = hypr_scripts::plan(home);

    let mut missing: Vec<String> = config.problems.clone();
    missing.extend(conversion.skipped.iter().cloned());
    for change in &changes {
        for left in &change.left {
            missing.push(format!("{} : {left}", change.path.display()));
        }
    }
    (conversion, changes, missing)
}

/// Converts, checks (with the installed Hyprland if it reads Lua, else `root`,
/// the upcoming one in a test folder), then writes. `Err` means nothing changed.
pub fn migrate(exec: &dyn Exec, home: &Path, root: Option<&Path>) -> Result<Done, Vec<String>> {
    let (conversion, changes, missing) = convert_all(home);
    if !missing.is_empty() {
        return Err(missing);
    }
    place(exec, home, root, conversion, changes, Vec::new())
}

/// 0.57 is already here (however it got updated): bring the player's config
/// back even if a few lines have no safe equivalent (listed in the notes and
/// commented in the file), way better than Hyprland's example. The installed
/// Hyprland has to read the file.
pub fn restore(exec: &dyn Exec, home: &Path) -> Result<Done, Vec<String>> {
    // nothing in it (emptied, unreadable): the example at least has shortcuts
    let conf = home.join(".config/hypr/hyprland.conf");
    if player_file::read(&conf).map_err(|e| vec![e.to_string()])?.trim().is_empty() {
        return Err(vec![format!("{} : vide", conf.display())]);
    }
    let (conversion, changes, missing) = convert_all(home);
    let left = missing.into_iter().map(|m| format!("non repris : {m}")).collect();
    place(exec, home, None, conversion, changes, left)
}

fn place(
    exec: &dyn Exec,
    home: &Path,
    root: Option<&Path>,
    conversion: hypr_convert::Conversion,
    changes: Vec<hypr_scripts::Change>,
    left: Vec<String>,
) -> Result<Done, Vec<String>> {
    let hypr_dir = home.join(".config/hypr");
    let start = conversion.start.clone();
    let (lua, notes) = (conversion.lua, [conversion.notes, left].concat());
    let staged = hypr_dir.join("hyprland.lua.last1-panel.new");
    let mut notes = notes;

    // the Hyprland that'll read the file, or the test one if that fails
    let installed = write_verified(exec, None, &staged, &lua);
    let read_by_installed = installed.is_ok();
    let checked = installed.or_else(|local| match root {
        Some(root) => write_verified(exec, Some(root), &staged, &lua),
        None => Err(local),
    });
    let _ = fs::remove_file(&staged);
    let text = match checked {
        Ok((text, more)) => {
            notes.extend(more);
            text
        }
        Err(error) => return Err(vec![format!("Hyprland refuse la conversion : {error}")]),
    };

    // all of it or nothing: scripts in Lua with a desktop still on its old
    // config (or the other way round) would stop working
    let main = hypr_dir.join("hyprland.lua");
    let mut done = Done { lua: main.clone(), notes, read_by_installed, start, ..Done::default() };
    let placed = done
        .replace(&main, &text)
        .and_then(|()| changes.iter().try_for_each(|change| done.replace(&change.path, &change.text)));
    if let Err(error) = placed {
        rollback(&done);
        return Err(vec![error.to_string()]);
    }
    done.scripts = changes.into_iter().map(|c| c.path).collect();
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};

    #[test]
    fn verified_then_placed_with_backups() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let hypr = home.join(".config/hypr");
        let waybar = home.join(".config/waybar");
        fs::create_dir_all(&hypr).unwrap();
        fs::create_dir_all(&waybar).unwrap();
        fs::write(hypr.join("hyprland.conf"), "bind = SUPER, Q, killactive,\nexec-once = waybar\n").unwrap();
        fs::write(hypr.join("hyprland.lua"), "-- AUTOGENERATED HYPRLAND CONFIG.\n").unwrap();
        let bar = r#"{ "on-scroll-up": "hyprctl dispatch workspace e+1" }"#;
        fs::write(waybar.join("config.jsonc"), bar).unwrap();
        assert!(needed(&hypr));
        let ok = |status| Output {
            status,
            stdout: "\n======== Config parsing result:\n\nconfig ok\n".into(),
            stderr: String::new(),
        };
        let exec = FakeExec::new().on_output("env", ok(0));
        let done = migrate(&exec, home, None).unwrap();
        let lua = fs::read_to_string(hypr.join("hyprland.lua")).unwrap();
        assert!(lua.contains(r#"hl.bind("SUPER + Q", hl.dsp.window.close())"#), "{lua}");
        assert!(fs::read_to_string(hypr.join("hyprland.lua.last1-panel.bak")).unwrap().contains("AUTOGENERATED"));
        assert!(fs::read_to_string(waybar.join("config.jsonc")).unwrap().contains("hl.dsp.focus"));
        assert_eq!(fs::read_to_string(waybar.join("config.jsonc.last1-panel.bak")).unwrap(), bar);
        assert_eq!(done.scripts, [waybar.join("config.jsonc")]);
        assert!(!needed(&hypr));
        assert!(hypr.join("hyprland.conf").exists(), "old one kept");

        // undo: everything comes back
        rollback(&done);
        assert!(fs::read_to_string(hypr.join("hyprland.lua")).unwrap().contains("AUTOGENERATED"));
        assert_eq!(fs::read_to_string(waybar.join("config.jsonc")).unwrap(), bar);
    }

    fn accepted() -> FakeExec {
        let ok = Output { status: 0, stdout: "Config parsing result:\n\nconfig ok\n".into(), stderr: String::new() };
        FakeExec::new().on_output("env", ok)
    }

    #[test]
    fn stopped_halfway_puts_everything_back() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let hypr = home.join(".config/hypr");
        fs::create_dir_all(&hypr).unwrap();
        fs::write(hypr.join("hyprland.conf"), "bind = SUPER, Q, killactive,\n").unwrap();
        fs::write(hypr.join("hyprland.lua"), "-- mine\n").unwrap();
        fs::write(hypr.join("a.sh"), "hyprctl dispatch exit # newer\n").unwrap();
        // copy of an earlier conversion: not the one to bring back
        fs::write(hypr.join("a.sh.last1-panel.bak"), "older\n").unwrap();
        let (conversion, mut changes, _) = convert_all(home);
        assert_eq!(changes.len(), 1);
        let nowhere = hypr.join("a.sh/nowhere.sh");
        changes.push(hypr_scripts::Change { path: nowhere, text: "x".into(), left: Vec::new() });
        assert!(place(&accepted(), home, None, conversion, changes, Vec::new()).is_err());
        assert_eq!(fs::read_to_string(hypr.join("hyprland.lua")).unwrap(), "-- mine\n");
        assert_eq!(fs::read_to_string(hypr.join("a.sh")).unwrap(), "hyprctl dispatch exit # newer\n");
        assert!(!hypr.join("hyprland.lua.last1-panel.new").exists());

        // undone after the fact: today's script, not the older copy
        let done = migrate(&accepted(), home, None).unwrap();
        assert!(fs::read_to_string(hypr.join("a.sh")).unwrap().contains("hl.dsp.exit()"));
        rollback(&done);
        assert_eq!(fs::read_to_string(hypr.join("a.sh")).unwrap(), "hyprctl dispatch exit # newer\n");
        assert_eq!(fs::read_to_string(hypr.join("a.sh.last1-panel.bak")).unwrap(), "older\n");
    }

    #[test]
    fn accents_survive_and_an_empty_config_replaces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let hypr = home.join(".config/hypr");
        fs::create_dir_all(&hypr).unwrap();
        let example = "-- AUTOGENERATED HYPRLAND CONFIG.\n";
        fs::write(hypr.join("hyprland.lua"), example).unwrap();
        fs::write(hypr.join("hyprland.conf"), "").unwrap();
        assert!(restore(&accepted(), home).is_err());
        assert_eq!(fs::read_to_string(hypr.join("hyprland.lua")).unwrap(), example);

        let conf = b"# r\xe9glages\nexec-once = swaybg -i ~/\xe9t\xe9.png\nbind = SUPER, Q, killactive,\n";
        fs::write(hypr.join("hyprland.conf"), conf).unwrap();
        restore(&accepted(), home).unwrap();
        let lua = fs::read(hypr.join("hyprland.lua")).unwrap();
        assert!(lua.windows(7).any(|bytes| bytes == b"\xe9t\xe9.png"), "same bytes");
        assert!(String::from_utf8_lossy(&lua).contains("hl.dsp.window.close()"));
    }

    #[test]
    fn signal_desktop_is_left_to_go_to_linux() {
        let dir = tempfile::tempdir().unwrap();
        let hook = dir.path().join("gtl-hyprland.hook");
        fs::write(dir.path().join("gtl-machine.conf"), "").unwrap();
        assert!(!by_go_to_linux(dir.path(), &hook));
        fs::write(&hook, "").unwrap();
        assert!(by_go_to_linux(dir.path(), &hook));
    }

    #[test]
    fn wrong_personal_layers_are_put_right_quietly() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let hypr = home.join(".config/hypr");
        fs::create_dir_all(&hypr).unwrap();
        let (installed, model) = (dir.path().join("stock.conf"), dir.path().join("model.lua"));
        let stock = include_str!("signal_stock/v17.conf");
        fs::write(&installed, stock).unwrap();
        fs::write(&model, "dofile(\"signal.lua\")\n").unwrap();
        fs::write(hypr.join("gtl-machine.conf"), "").unwrap();
        fs::write(hypr.join("hyprland.lua"), "dofile(\"signal.lua\")\n").unwrap();
        fs::write(hypr.join("hyprland.conf"), stock).unwrap();
        let overlay = || personal_overlay(&accepted(), home, &installed, &model);
        let perso = hypr.join("last1-panel-perso.lua");
        assert_eq!(overlay(), None, "nothing changed, nothing written");
        assert!(!perso.exists());

        // carried over the first time: launched and said
        fs::write(hypr.join("hyprland.conf"), format!("{stock}bind = SUPER, W, exec, kitty\n")).unwrap();
        assert!(overlay().unwrap().unwrap().first);
        let right = fs::read_to_string(&perso).unwrap();
        assert!(right.contains("kitty") && !right.contains("unbind"));
        assert_eq!(overlay(), None);

        // an older version of ours removed Signal shortcuts: they come back,
        // even with the player's own lines in hyprland.lua, and a copy stays
        let wrong = format!("{PERSONAL}hl.unbind(\"SUPER + D\")\n");
        fs::write(&perso, &wrong).unwrap();
        let lua = fs::read_to_string(hypr.join("hyprland.lua")).unwrap() + "hl.config({})\n";
        fs::write(hypr.join("hyprland.lua"), lua).unwrap();
        assert!(!overlay().unwrap().unwrap().first);
        assert_eq!(fs::read_to_string(&perso).unwrap(), right);
        assert_eq!(fs::read_to_string(hypr.join("last1-panel-perso.lua.last1-panel.bak")).unwrap(), wrong);

        // nothing personal left: emptied the same way
        fs::write(hypr.join("hyprland.conf"), stock).unwrap();
        assert!(overlay().unwrap().is_ok());
        assert!(!fs::read_to_string(&perso).unwrap().contains("hl."));
        assert_eq!(overlay(), None);
    }

    #[test]
    fn unknown_keys_only_are_dropped() {
        let lua = "a\nhl.bind(\"xf86AudioPlayPause\", hl.dsp.exec_cmd(\"x\"))\nb\n";
        let errors = "/h/hyprland.lua:2: hl.bind: failed to create bind: Unknown key: xf86AudioPlayPause\n";
        let (fixed, notes) = drop_unknown_keys(lua, errors).unwrap();
        assert_eq!(
            fixed,
            "a\n-- touche inconnue, sans effet avant aussi : hl.bind(\"xf86AudioPlayPause\", hl.dsp.exec_cmd(\"x\"))\nb\n"
        );
        assert_eq!(notes.len(), 1);
        let other = format!("{errors}/h/hyprland.lua:28: error setting 'x': bad\n");
        assert!(drop_unknown_keys(lua, &other).is_none(), "another error: nothing dropped");
    }

    #[test]
    fn nothing_placed_when_something_is_unsure_or_refused() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let hypr = home.join(".config/hypr");
        fs::create_dir_all(&hypr).unwrap();
        fs::write(hypr.join("hyprland.conf"), "bind = SUPER, R, resizeactive, 10% 0\n").unwrap();
        let exec = FakeExec::new();
        assert!(migrate(&exec, home, None).unwrap_err()[0].contains("resizeactive"));
        assert!(!hypr.join("hyprland.lua").exists());

        // refused by Hyprland: nothing written either
        fs::write(hypr.join("hyprland.conf"), "bind = SUPER, Q, killactive,\n").unwrap();
        let refused = Output { status: 1, stdout: "Config parsing result:\n\nboom\n".into(), stderr: String::new() };
        let exec = FakeExec::new().on_output("env", refused);
        assert!(migrate(&exec, home, None).unwrap_err()[0].contains("boom"));
        assert!(!hypr.join("hyprland.lua").exists() && !hypr.join("hyprland.lua.last1-panel.new").exists());
    }

    #[test]
    fn deprecated_options_of_an_older_conversion_are_cleaned() {
        let old = "-- Configuration convertie depuis hyprland.conf par Last1 Panel (Hyprland 0.57 ne lit plus les .conf).\n\nhl.config({\n    dwindle = {\n        preserve_split = true,\n        special_scale_factor = 0.8,\n    },\n    misc = {\n        layers_hog_keyboard_focus = false,\n        vrr = 2,\n    },\n})\nhl.bind(\"SUPER + G\", hl.dsp.group.lock_active({ action = \"toggle\" }))\n";
        let (new, notes) = clean_deprecated(old).unwrap();
        assert_eq!(notes.len(), 3);
        assert!(!new.contains("special_scale_factor") && !new.contains("lock_active"));
        assert!(new.contains(
            "    dwindle = {\n        preserve_split = true,\n    },\n    misc = {\n        vrr = 2,\n    },"
        ));
        assert!(new.ends_with("hl.config({ layers = { layers_hog_keyboard_focus = false } })\n"));
        assert!(clean_deprecated(&new).is_none());
    }

    #[test]
    fn example_in_place_is_always_restored_even_partly() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let hypr = home.join(".config/hypr");
        fs::create_dir_all(&hypr).unwrap();
        fs::write(
            hypr.join("hyprland.conf"),
            "exec-once = waybar\nbind = SUPER, R, resizeactive, 10% 0\nbind = SUPER, Q, killactive,\n",
        )
        .unwrap();
        // 0.57 wrote its example: restore it, Signal desktop included
        fs::write(hypr.join("hyprland.lua"), "-- AUTOGENERATED HYPRLAND CONFIG.\n").unwrap();
        fs::write(hypr.join("gtl-machine.conf"), "").unwrap();
        assert!(needed(&hypr) && lost(&hypr));
        let ok = Output { status: 0, stdout: "Config parsing result:\n\nconfig ok\n".into(), stderr: String::new() };
        let done = restore(&FakeExec::new().on_output("env", ok), home).unwrap();
        let text = fs::read_to_string(hypr.join("hyprland.lua")).unwrap();
        assert!(text.contains("hl.dsp.window.close()") || text.contains("SUPER + Q"), "{text}");
        assert!(done.notes.iter().any(|n| n.contains("resizeactive")), "{:?}", done.notes);
        assert_eq!(done.start, ["hl.exec_cmd(\"waybar\")"]);
        assert!(!lost(&hypr) && !needed(&hypr));

        // example kept next to it
        assert!(fs::read_to_string(hypr.join("hyprland.lua.last1-panel.bak")).unwrap().contains("AUTOGENERATED"));
    }
}
