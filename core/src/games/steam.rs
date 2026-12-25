//! Steam: installed games and launch options.
//!
//! Our settings go through the launch option `$(last1-panel-cli run) %command%`
//! (full path to the tool when it comes from the AppImage, since it's not in PATH
//! then), written in localconfig.vdf for every Steam account on the PC. Steam
//! rewrites that file when it quits, so we only touch it with Steam closed.

use super::vdf;
use crate::error::{CoreError, CoreResult};
use crate::i18n::t;
use crate::paths;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const CLI: &str = "last1-panel-cli";
const COMMAND: &str = "%command%";

/// What our launch option puts in front of the game command. Steam hands it to
/// /bin/sh, so `$(last1-panel-cli run)` turns into what the tool answers
/// ([`answer`]), `last1-panel-cli run`, or nothing at all if it can't answer
/// (uninstalled, or broken by an update cut halfway) and the game just starts
/// as is. Full tool path when the AppImage installed it.
pub fn wrapper() -> String {
    wrapper_for(&paths::cli())
}

const GUARD: (&str, &str) = ("$(", " run)");
/// Before, only checked the tool was there: a broken one kept every game from starting.
const OLD_GUARD: (&str, &str) = ("$(command -v ", " && echo run)");

fn wrapper_for(cli: &Path) -> String {
    if cli == Path::new(paths::SYSTEM_CLI) {
        return format!("{}{CLI}{}", GUARD.0, GUARD.1);
    }
    let text = cli.to_string_lossy();
    if plain(&text) {
        format!("{}{text}{}", GUARD.0, GUARD.1)
    } else {
        // the shell would split a path with a space coming out of $(...), so
        // use the plain form with the path in single quotes
        format!("'{}' run", text.replace('\'', r"'\''"))
    }
}

/// Nothing the shell would split or expand.
fn plain(path: &str) -> bool {
    path.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
}

/// What `last1-panel-cli run` answers to the launch option: itself, the way the
/// option called it.
pub fn answer(called_as: &str) -> Option<String> {
    plain(called_as).then(|| format!("{called_as} run"))
}

/// Where our tool sits in the options (start and end, "run" included),
/// whatever its path: `$(last1-panel-cli run)`, `$(/path/last1-panel-cli run)`,
/// and the older forms `$(command -v last1-panel-cli && echo run)`,
/// `last1-panel-cli run`, `/path/last1-panel-cli run` or
/// `'/path with space/last1-panel-cli' run`.
fn wrapper_span(options: &str) -> Option<(usize, usize)> {
    let ends_word = |tail: &str| tail.is_empty() || tail.starts_with(char::is_whitespace);
    for guard in [GUARD, OLD_GUARD] {
        for (start, _) in options.match_indices(guard.0) {
            let after = &options[start + guard.0.len()..];
            let Some(length) = after.find(guard.1) else { continue };
            let tool = &after[..length];
            let end = start + guard.0.len() + length + guard.1.len();
            if (tool == CLI || tool.ends_with(&format!("/{CLI}")))
                && !tool.contains(char::is_whitespace)
                && ends_word(&options[end..])
            {
                return Some((start, end));
            }
        }
    }

    for (index, _) in options.match_indices(CLI) {
        let after = &options[index + CLI.len()..];
        let quote = after.starts_with('\'');
        let rest = if quote { &after[1..] } else { after };
        let Some(tail) = rest.strip_prefix(" run") else { continue };
        if !(tail.is_empty() || tail.starts_with(char::is_whitespace)) {
            continue;
        }
        let before = &options[..index];
        let start = if quote {
            match before.rfind('\'') {
                Some(start) => start,
                None => continue,
            }
        } else {
            before.rfind(char::is_whitespace).map_or(0, |i| i + 1)
        };
        // the whole word has to be the tool, alone or at the end of a path
        let prefix = options[start..index].trim_start_matches('\'');
        if !(prefix.is_empty() || prefix.ends_with('/')) {
            continue;
        }
        return Some((start, options.len() - tail.len()));
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub app_id: u32,
    pub name: String,
    /// Game install folder.
    pub install_dir: PathBuf,
    /// Current launch option (from the first account that has one).
    pub launch_options: String,
    /// Our option is set on every account.
    pub wrapped: bool,
}

/// Steam folder: CachyOS package one, or the Flatpak one.
pub fn find_root(home: &Path) -> Option<PathBuf> {
    [".local/share/Steam", ".steam/steam", ".var/app/com.valvesoftware.Steam/data/Steam"]
        .iter()
        .map(|relative| home.join(relative))
        .find(|path| path.join("steamapps").is_dir())
}

/// Declared libraries (including Windows drives added by go-to-linux), Steam's
/// own folder too.
pub fn libraries(root: &Path) -> Vec<PathBuf> {
    let mut found = vec![root.to_path_buf()];
    if let Ok(text) = fs::read_to_string(root.join("steamapps/libraryfolders.vdf"))
        && let Ok(file) = vdf::parse(&text)
        && let Some(folders) = file.block("libraryfolders")
    {
        for (_, entry) in &folders.entries {
            if let vdf::Value::Block(folder) = entry
                && let Some(path) = folder.text("path")
            {
                let path = PathBuf::from(path);
                if !found.iter().any(|known| same_dir(known, &path)) {
                    found.push(path);
                }
            }
        }
    }
    found
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

/// Steam tools installed like games. Never shown.
fn is_tool(name: &str) -> bool {
    ["Proton", "Steam Linux Runtime", "Steamworks Common Redistributables", "SteamVR"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Installed games, sorted by name.
pub fn installed_games(root: &Path) -> Vec<Game> {
    let options = launch_options(root);
    let mut games: BTreeMap<u32, Game> = BTreeMap::new();
    for library in libraries(root) {
        let Ok(entries) = fs::read_dir(library.join("steamapps")) else { continue };
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else { continue };
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = fs::read_to_string(entry.path()) else { continue };
            let Ok(file) = vdf::parse(&text) else { continue };
            let Some(state) = file.block("AppState") else { continue };
            let (Some(app_id), Some(title)) = (state.text("appid").and_then(|id| id.parse().ok()), state.text("name"))
            else {
                continue;
            };
            if is_tool(title) {
                continue;
            }

            let per_user = options.get(&app_id).cloned().unwrap_or_default();
            let launch = per_user.iter().find(|value| !value.is_empty()).cloned().unwrap_or_default();
            let wrapped = !per_user.is_empty() && per_user.iter().all(|value| is_wrapped(value));
            games.insert(
                app_id,
                Game {
                    app_id,
                    name: title.to_string(),
                    install_dir: library.join("steamapps/common").join(state.text("installdir").unwrap_or(title)),
                    launch_options: launch,
                    wrapped,
                },
            );
        }
    }

    let mut list: Vec<Game> = games.into_values().collect();
    list.sort_by_key(|game| game.name.to_lowercase());
    list
}

/// localconfig.vdf of every Steam account on the PC.
pub fn local_configs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join("userdata")) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(|name| name.parse::<u64>().is_ok_and(|id| id > 0)))
        .map(|entry| entry.path().join("config/localconfig.vdf"))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    files
}

const APPS_PATH: [&str; 5] = ["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"];

/// Every account's settings. One whose file is damaged (power cut) is left out, the others
/// don't have to wait for it.
fn accounts(root: &Path) -> Vec<(PathBuf, vdf::Block)> {
    let read = |path: PathBuf| {
        let file = vdf::parse(&fs::read_to_string(&path).ok()?).ok()?;
        Some((path, file))
    };
    local_configs(root).into_iter().filter_map(read).collect()
}

/// Launch options of each game, per account (same order as [`accounts`],
/// empty if the account has none).
fn launch_options(root: &Path) -> BTreeMap<u32, Vec<String>> {
    let mut found: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let accounts = accounts(root);
    for (index, (_, file)) in accounts.iter().enumerate() {
        let Some(apps) = file.path(&APPS_PATH) else { continue };
        for (key, value) in &apps.entries {
            let (Ok(app_id), vdf::Value::Block(app)) = (key.parse::<u32>(), value) else { continue };
            let slot = found.entry(app_id).or_insert_with(|| vec![String::new(); accounts.len()]);
            slot[index] = app.text("LaunchOptions").unwrap_or_default().to_string();
        }
    }
    found
}

pub fn is_wrapped(options: &str) -> bool {
    wrapper_span(options).is_some()
}

/// Launch options with our tool in front of the game. Existing vars and args
/// stay (`FOO=1 %command% -dx12` becomes `FOO=1 last1-panel-cli run %command% -dx12`).
/// Our tool already there at another path (AppImage then package) gets replaced.
pub fn wrap(options: &str) -> String {
    wrap_with(options, &wrapper())
}

fn wrap_with(options: &str, wrapper: &str) -> String {
    let current = options.trim();
    if wrapper_span(current).is_some_and(|(start, end)| &current[start..end] == wrapper) {
        return current.to_string();
    }

    let options = unwrap(current);
    if options.contains(COMMAND) {
        options.replacen(COMMAND, &format!("{wrapper} {COMMAND}"), 1)
    } else if options.is_empty() {
        format!("{wrapper} {COMMAND}")
    } else {
        // no %command%: Steam appends the options after the game command
        format!("{wrapper} {COMMAND} {options}")
    }
}

/// Launch options without our tool, the rest untouched. Empty if only
/// %command% is left.
pub fn unwrap(options: &str) -> String {
    let rest = match wrapper_span(options) {
        Some((start, end)) => {
            let after = &options[end..];
            format!("{}{}", &options[..start], after.strip_prefix(' ').unwrap_or(after))
        }
        None => options.to_string(),
    };
    if rest.trim() == COMMAND { String::new() } else { rest.trim().to_string() }
}

/// Flatpak Steam: launch options run inside the sandbox, where the system's
/// /usr/bin (so last1-panel-cli) doesn't exist.
pub fn is_flatpak(root: &Path) -> bool {
    root.components().any(|part| part.as_os_str() == "com.valvesoftware.Steam")
}

/// Is Steam running? (it'd rewrite localconfig.vdf when quitting)
pub fn is_running(proc_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(proc_dir) else { return false };
    entries.flatten().any(|entry| {
        entry.file_name().to_str().is_some_and(|name| name.chars().all(|c| c.is_ascii_digit()))
            && fs::read_to_string(entry.path().join("comm")).is_ok_and(|comm| comm.trim() == "steam")
    })
}

/// Can the launch option be written? Checked before closing Steam, so a
/// refusal doesn't close it for nothing.
pub fn check_writable(root: &Path, wrapped: bool) -> CoreResult<()> {
    if wrapped && is_flatpak(root) {
        return Err(CoreError::message(t(
            "Steam est installé en Flatpak : un jeu ne pourrait pas lancer Last1 Panel depuis son bac à sable. Installez Steam par le paquet de CachyOS (steam).",
            "Steam is installed as a Flatpak: a game could not start Last1 Panel from its sandbox. Install Steam from the CachyOS package (steam).",
        )));
    }
    if local_configs(root).is_empty() {
        return Err(CoreError::message(t(
            "Aucun compte Steam sur ce PC : lancez Steam et connectez-vous une première fois.",
            "No Steam account on this PC: start Steam and sign in once.",
        )));
    }
    Ok(())
}

/// Steam's compat tool for every game without its own (Settings >
/// Compatibility): "proton_experimental", "proton-cachyos...".
pub fn default_compat_tool(root: &Path) -> Option<String> {
    compat_tool(root, "0")
}

/// Compat tool picked for one game (Properties > Compatibility), or for all ("0").
pub fn compat_tool(root: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(root.join("config/config.vdf")).ok()?;
    let file = vdf::parse(&text).ok()?;
    let mapping = file.path(&["InstallConfigStore", "Software", "Valve", "Steam", "CompatToolMapping", key])?;
    mapping.text("name").filter(|name| !name.is_empty()).map(str::to_string)
}

/// Texture quality of an Unreal Engine game under Proton ("sg.TextureQuality"
/// in GameUserSettings.ini inside its prefix, 0 = lowest), found from the
/// program MangoHud logged ("PioneerGame.exe", "X-Win64-Shipping.exe").
pub fn texture_quality(root: &Path, program: &str) -> Option<u32> {
    unreal_settings(root, program)?.get("TextureQuality").copied()
}

/// The "sg.*" settings of an Unreal Engine game (view distance, shadows,
/// foliage..., 0 = lowest), minus resolution (it's a %).
pub fn unreal_settings(root: &Path, program: &str) -> Option<BTreeMap<String, u32>> {
    let text = fs::read_to_string(unreal_config(root, program)?).ok()?;
    let settings: BTreeMap<String, u32> = text
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().strip_prefix("sg.")?.split_once('=')?;
            if key == "ResolutionQuality" {
                return None;
            }
            Some((key.to_string(), value.trim().parse().ok()?))
        })
        .collect();
    (!settings.is_empty()).then_some(settings)
}

/// Drops texture quality one step ("sg.TextureQuality") in the game's
/// settings and returns the new value. Never while the game runs, it rewrites
/// its settings on exit.
pub fn lower_textures(root: &Path, program: &str) -> CoreResult<u32> {
    let path = unreal_config(root, program)
        .ok_or_else(|| CoreError::message(t("Réglages du jeu introuvables.", "Game settings not found.")))?;

    let text = fs::read_to_string(&path)?;
    let mut lowered = None;
    let lines: Vec<String> = text
        .lines()
        .map(|line| match line.trim().strip_prefix("sg.TextureQuality=").and_then(|v| v.trim().parse::<u32>().ok()) {
            Some(quality) if quality > 0 && lowered.is_none() => {
                lowered = Some(quality - 1);
                format!("sg.TextureQuality={}", quality - 1)
            }
            _ => line.to_string(),
        })
        .collect();
    let quality = lowered.ok_or_else(|| {
        CoreError::message(t("Textures déjà au plus bas dans ce jeu.", "Textures already at the lowest in this game."))
    })?;

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let ending = if text.ends_with('\n') { newline } else { "" };
    fs::write(&path, lines.join(newline) + ending)?;
    Ok(quality)
}

/// GameUserSettings.ini of an Unreal Engine game, inside its Proton prefix.
fn unreal_config(root: &Path, program: &str) -> Option<PathBuf> {
    let stem = program.strip_suffix(".exe").unwrap_or(program);
    let project = stem.split("-Win64-").next().unwrap_or(stem).split("-WinGDK-").next().unwrap_or(stem);
    if project.is_empty() || project.contains(['/', '.']) {
        return None;
    }

    libraries(root).iter().find_map(|library| {
        fs::read_dir(library.join("steamapps/compatdata")).ok()?.flatten().find_map(|prefix| {
            let config =
                prefix.path().join("pfx/drive_c/users/steamuser/AppData/Local").join(project).join("Saved/Config");
            ["WindowsClient", "Windows", "WinGDK"]
                .iter()
                .map(|platform| config.join(platform).join("GameUserSettings.ini"))
                .find(|path| path.is_file())
        })
    })
}

/// Installed games, most recently played first ("LastPlayed" from every Steam
/// account on the PC). Never played: left out.
pub fn recently_played(root: &Path) -> Vec<Game> {
    let mut last: BTreeMap<u32, u64> = BTreeMap::new();
    for (_, file) in accounts(root) {
        let Some(apps) = file.path(&APPS_PATH) else { continue };
        for (key, value) in &apps.entries {
            let (Ok(app_id), vdf::Value::Block(app)) = (key.parse::<u32>(), value) else { continue };
            if let Some(time) = app.text("LastPlayed").and_then(|t| t.parse::<u64>().ok()).filter(|t| *t > 0) {
                let entry = last.entry(app_id).or_default();
                *entry = (*entry).max(time);
            }
        }
    }

    let mut games: Vec<(u64, Game)> =
        installed_games(root).into_iter().filter_map(|game| last.get(&game.app_id).map(|time| (*time, game))).collect();
    games.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    games.into_iter().map(|(_, game)| game).collect()
}

/// Waits for Steam to close (`steam -shutdown`, it saves its settings on the
/// way out), up to `wait`. True if it did.
pub fn wait_closed(proc_dir: &Path, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    while is_running(proc_dir) {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    true
}

/// Adds (or removes) our launch option for these games, on every Steam
/// account. Refused while Steam runs.
pub fn set_wrapped(root: &Path, proc_dir: &Path, app_ids: &[u32], wrapped: bool) -> CoreResult<usize> {
    check_writable(root, wrapped)?;
    if is_running(proc_dir) {
        return Err(CoreError::message(t(
            "Fermez Steam d'abord (menu Steam > Quitter) : il remplacerait ce réglage en se fermant.",
            "Quit Steam first (Steam menu > Exit): it would overwrite this setting when closing.",
        )));
    }

    let accounts = accounts(root);
    if accounts.is_empty() {
        return Err(CoreError::message(t(
            "Les réglages de Steam sont illisibles : ouvrez Steam, connectez-vous, quittez-le (menu Steam > Quitter), puis réessayez.",
            "Steam's settings can't be read: open Steam, sign in, quit it (Steam menu > Exit), then try again.",
        )));
    }

    let mut total = 0;
    let mut failed = None;
    for (path, mut file) in accounts {
        let apps = file.path_mut(&APPS_PATH);
        let mut changed = 0;
        for app_id in app_ids {
            let app = apps.block_mut(&app_id.to_string());
            let current = app.text("LaunchOptions").unwrap_or_default().to_string();
            let next = if wrapped { wrap(&current) } else { unwrap(&current) };
            if next != current {
                app.set_text("LaunchOptions", &next);
                changed += 1;
            }
        }
        // nothing changed for this account: leave the file alone
        if changed == 0 {
            continue;
        }
        match write_atomic(&path, &vdf::serialize(&file)) {
            Ok(()) => total += changed,
            Err(error) => failed = Some(error),
        }
    }
    match failed {
        Some(error) if total == 0 => Err(error),
        _ => Ok(total),
    }
}

/// Writes next to it then renames, so never a half written file, even on a
/// power cut (a copy of the original stays as .last1-panel.bak).
fn write_atomic(path: &Path, text: &str) -> CoreResult<()> {
    let backup = path.with_extension("vdf.last1-panel.bak");
    if !backup.exists() {
        fs::copy(path, &backup)?;
    }
    let temporary = path.with_extension("vdf.last1-panel.new");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreal_texture_quality_is_read_in_the_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = root.join(
            "steamapps/compatdata/1808500/pfx/drive_c/users/steamuser/AppData/Local/PioneerGame/Saved/Config/WindowsClient",
        );
        fs::create_dir_all(&config).unwrap();
        fs::write(
            config.join("GameUserSettings.ini"),
            "[ScalabilityGroups]\nsg.ResolutionQuality=100\nsg.TextureQuality=0\n",
        )
        .unwrap();
        assert_eq!(texture_quality(root, "PioneerGame.exe"), Some(0));
        assert_eq!(unreal_settings(root, "PioneerGame.exe").unwrap().len(), 1, "resolution left out");
        assert_eq!(texture_quality(root, "Other-Win64-Shipping.exe"), None);
    }

    #[test]
    fn textures_are_lowered_one_step_keeping_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = root.join(
            "steamapps/compatdata/1808500/pfx/drive_c/users/steamuser/AppData/Local/PioneerGame/Saved/Config/WindowsClient",
        );
        fs::create_dir_all(&config).unwrap();
        let ini = config.join("GameUserSettings.ini");
        fs::write(&ini, "[ScalabilityGroups]\r\nsg.TextureQuality=2\r\nsg.ShadowQuality=3\r\n").unwrap();
        assert_eq!(lower_textures(root, "PioneerGame.exe").unwrap(), 1);
        assert_eq!(
            fs::read_to_string(&ini).unwrap(),
            "[ScalabilityGroups]\r\nsg.TextureQuality=1\r\nsg.ShadowQuality=3\r\n"
        );
        assert_eq!(lower_textures(root, "PioneerGame.exe").unwrap(), 0);
        assert!(lower_textures(root, "PioneerGame.exe").is_err(), "already at the lowest");
        assert!(lower_textures(root, "Other.exe").is_err());
    }

    fn steam() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".local/share/Steam");
        let other = home.path().join("windows-d/SteamLibrary");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        fs::create_dir_all(other.join("steamapps")).unwrap();
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
                root.display(),
                other.display()
            ),
        )
        .unwrap();
        let manifest = |dir: &Path, id: u32, name: &str| {
            fs::write(
                dir.join(format!("steamapps/appmanifest_{id}.acf")),
                format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{name}\"\n}}\n"),
            )
            .unwrap();
        };
        manifest(&root, 1091500, "Cyberpunk 2077");
        manifest(&root, 2805730, "Proton 9.0");
        manifest(&root, 1628350, "Steam Linux Runtime 3.0 (sniper)");
        manifest(&other, 570, "Dota 2");
        manifest(&other, 1245620, "ELDEN RING");
        for user in ["12345678", "87654321"] {
            let dir = root.join("userdata").join(user).join("config");
            fs::create_dir_all(&dir).unwrap();
            let options = if user == "12345678" { "PROTON_LOG=1 %command% -dx12" } else { "" };
            fs::write(
                dir.join("localconfig.vdf"),
                format!(
                    "\"UserLocalConfigStore\"\n{{\n\t\"Software\"\n\t{{\n\t\t\"Valve\"\n\t\t{{\n\t\t\t\"Steam\"\n\t\t\t{{\n\t\t\t\t\"apps\"\n\t\t\t\t{{\n\t\t\t\t\t\"1091500\"\n\t\t\t\t\t{{\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1760000000\"\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"{options}\"\n\t\t\t\t\t}}\n\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n\t\"friends\"\n\t{{\n\t\t\"PersonaName\"\t\t\"joueur\"\n\t}}\n}}\n"
                ),
            )
            .unwrap();
        }
        // "0" folder is for anonymous logins, never an account
        fs::create_dir_all(root.join("userdata/0/config")).unwrap();
        home
    }

    fn proc_without_steam() -> tempfile::TempDir {
        let proc_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(proc_dir.path().join("1")).unwrap();
        fs::write(proc_dir.path().join("1/comm"), "systemd\n").unwrap();
        proc_dir
    }

    #[test]
    fn lists_games_from_every_library_without_tools() {
        let home = steam();
        let root = find_root(home.path()).unwrap();
        let games = installed_games(&root);
        let names: Vec<&str> = games.iter().map(|game| game.name.as_str()).collect();
        assert_eq!(names, ["Cyberpunk 2077", "Dota 2", "ELDEN RING"]);
        let cyberpunk = &games[0];
        assert_eq!(cyberpunk.app_id, 1091500);
        assert_eq!(cyberpunk.launch_options, "PROTON_LOG=1 %command% -dx12");
        assert!(!cyberpunk.wrapped);
        assert!(games[1].install_dir.ends_with("windows-d/SteamLibrary/steamapps/common/Dota 2"));
    }

    #[test]
    fn wrap_keeps_existing_options() {
        let package = wrapper_for(Path::new(paths::SYSTEM_CLI));
        assert_eq!(package, "$(last1-panel-cli run)");
        let wrap = |options: &str| wrap_with(options, &package);
        let tool = "$(last1-panel-cli run) %command%";
        assert_eq!(wrap(""), tool);
        assert_eq!(wrap("PROTON_LOG=1 %command% -dx12"), format!("PROTON_LOG=1 {tool} -dx12"));
        assert_eq!(wrap("-novid -high"), format!("{tool} -novid -high"));
        let once = wrap("gamemoderun %command%");
        assert_eq!(wrap(&once), once);
        assert_eq!(unwrap(&wrap("PROTON_LOG=1 %command% -dx12")), "PROTON_LOG=1 %command% -dx12");
        assert_eq!(unwrap(&wrap("")), "");
        assert_eq!(unwrap(&wrap("-novid")), "%command% -novid");
        // user's spaces don't move
        assert_eq!(unwrap(&wrap(r#"%command% -name "a  b""#)), r#"%command% -name "a  b""#);
        // another tool with the same ending isn't ours
        assert!(!is_wrapped("my-last1-panel-cli run %command%"));
        assert!(!is_wrapped("$(my-last1-panel-cli run) %command%"));
        assert!(!is_wrapped("$(command -v my-last1-panel-cli && echo run) %command%"));
        // older forms (no fallback, or none for a broken tool): recognized and replaced
        for old in ["last1-panel-cli run", "$(command -v last1-panel-cli && echo run)"] {
            let options = format!("PROTON_LOG=1 {old} %command% -dx12");
            assert!(is_wrapped(&options), "{old}");
            assert_eq!(wrap(&options), format!("PROTON_LOG=1 {tool} -dx12"));
        }
    }

    #[test]
    fn appimage_tool_is_called_by_its_full_path() {
        let appimage = wrapper_for(Path::new("/home/player/.local/lib/last1-panel/last1-panel-cli"));
        assert_eq!(appimage, "$(/home/player/.local/lib/last1-panel/last1-panel-cli run)");
        let options = wrap_with("PROTON_LOG=1 %command% -dx12", &appimage);
        assert_eq!(options, format!("PROTON_LOG=1 {appimage} %command% -dx12"));
        assert!(is_wrapped(&options));
        assert_eq!(unwrap(&options), "PROTON_LOG=1 %command% -dx12");
        // switching to the package: AppImage path gets replaced
        let package = wrapper_for(Path::new(paths::SYSTEM_CLI));
        assert_eq!(wrap_with(&options, &package), format!("PROTON_LOG=1 {package} %command% -dx12"));
        // old AppImage form too
        let old = "PROTON_LOG=1 /home/player/.local/lib/last1-panel/last1-panel-cli run %command% -dx12";
        assert_eq!(wrap_with(old, &package), format!("PROTON_LOG=1 {package} %command% -dx12"));

        let spaced = wrapper_for(Path::new("/home/N l/.local/lib/last1-panel/last1-panel-cli"));
        assert_eq!(spaced, "'/home/N l/.local/lib/last1-panel/last1-panel-cli' run");
        let options = wrap_with("%command% -novid", &spaced);
        assert!(is_wrapped(&options));
        assert_eq!(unwrap(&options), "%command% -novid");
    }

    #[test]
    fn game_starts_even_without_the_tool() {
        // what /bin/sh does with Steam's option, whatever state the tool is in
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let options = format!("FOO=1 {} echo jeu -dx12", wrapper_for(&bin.join(CLI)));
        let shell = || {
            let output = std::process::Command::new("/bin/sh").args(["-c", &options]).output().unwrap();
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        let tool = |content: &[u8]| {
            fs::write(bin.join(CLI), content).unwrap();
            fs::set_permissions(bin.join(CLI), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        };
        assert_eq!(shell(), "jeu -dx12");
        // update cut halfway (empty file, half a program), library missing
        for broken in [&b""[..], b"\x7fELF\x02\x01\x01", b"#!/bin/sh\necho 'cannot open shared object' >&2; exit 127\n"]
        {
            tool(broken);
            assert_eq!(shell(), "jeu -dx12");
        }
        let answer = answer(&bin.join(CLI).to_string_lossy()).unwrap();
        tool(format!("#!/bin/sh\n[ $# = 1 ] && echo '{answer}' || echo \"outil $* FOO=$FOO\"\n").as_bytes());
        assert_eq!(shell(), "outil run echo jeu -dx12 FOO=1");
        // a path the shell would split: no answer, the game starts as is
        assert_eq!(super::answer("/home/N l/last1-panel-cli"), None);
    }

    #[test]
    fn flatpak_steam_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".var/app/com.valvesoftware.Steam/data/Steam");
        fs::create_dir_all(root.join("steamapps")).unwrap();
        assert_eq!(find_root(home.path()).as_deref(), Some(root.as_path()));
        assert!(is_flatpak(&root));
        let error = set_wrapped(&root, home.path(), &[570], true).unwrap_err().to_string();
        assert!(error.contains("Flatpak"), "{error}");
        assert!(!is_flatpak(&home.path().join(".local/share/Steam")));
    }

    #[test]
    fn writes_launch_options_for_every_account() {
        let home = steam();
        let root = find_root(home.path()).unwrap();
        let proc_dir = proc_without_steam();
        let changed = set_wrapped(&root, proc_dir.path(), &[1091500, 570], true).unwrap();
        assert_eq!(changed, 4);
        let games = installed_games(&root);
        assert!(games.iter().find(|game| game.app_id == 1091500).unwrap().wrapped);
        assert!(games.iter().find(|game| game.app_id == 570).unwrap().wrapped);
        assert!(!games.iter().find(|game| game.app_id == 1245620).unwrap().wrapped);

        // rest of the file doesn't move, and the original is kept
        let path = root.join("userdata/12345678/config/localconfig.vdf");
        let file = vdf::parse(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file.path(&["UserLocalConfigStore", "friends"]).unwrap().text("PersonaName"), Some("joueur"));
        let app = file.path(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps", "1091500"]).unwrap();
        assert_eq!(app.text("LastPlayed"), Some("1760000000"));
        let expected = format!("PROTON_LOG=1 {} %command% -dx12", wrapper());
        assert_eq!(app.text("LaunchOptions"), Some(expected.as_str()));
        assert!(path.with_extension("vdf.last1-panel.bak").is_file());
        // already set: nothing rewritten
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(set_wrapped(&root, proc_dir.path(), &[1091500, 570], true).unwrap(), 0);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);

        set_wrapped(&root, proc_dir.path(), &[1091500, 570], false).unwrap();
        let games = installed_games(&root);
        let cyberpunk = games.iter().find(|game| game.app_id == 1091500).unwrap();
        assert_eq!(cyberpunk.launch_options, "PROTON_LOG=1 %command% -dx12");
        assert!(!cyberpunk.wrapped);
    }

    #[test]
    fn damaged_account_does_not_hold_back_the_others() {
        let home = steam();
        let root = find_root(home.path()).unwrap();
        let proc_dir = proc_without_steam();
        let [first, second] =
            ["12345678", "87654321"].map(|id| root.join(format!("userdata/{id}/config/localconfig.vdf")));
        // left by a power cut: half a file, the next account is fine
        fs::write(&first, "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Val").unwrap();
        assert_eq!(set_wrapped(&root, proc_dir.path(), &[1091500, 570], true).unwrap(), 2);
        assert!(installed_games(&root).iter().find(|game| game.app_id == 570).unwrap().wrapped);
        assert!(fs::read_to_string(&first).unwrap().ends_with("Val"), "Steam's own file, left alone");

        fs::write(&second, [0; 64]).unwrap();
        let error = set_wrapped(&root, proc_dir.path(), &[570], true).unwrap_err().to_string();
        assert!(error.contains("ouvrez Steam"), "{error}");
    }

    #[test]
    fn reads_the_default_proton() {
        let home = steam();
        let root = find_root(home.path()).unwrap();
        assert_eq!(default_compat_tool(&root), None);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/config.vdf"),
            "\"InstallConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"CompatToolMapping\"\n\t\t\t\t{\n\t\t\t\t\t\"0\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"name\"\t\t\"proton-cachyos-slr\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n",
        )
        .unwrap();
        assert_eq!(default_compat_tool(&root).as_deref(), Some("proton-cachyos-slr"));
        assert_eq!(compat_tool(&root, "1091500"), None);
        // only Cyberpunk 2077 was played (account's LastPlayed)
        let recent: Vec<String> = recently_played(&root).into_iter().map(|g| g.name).collect();
        assert_eq!(recent, ["Cyberpunk 2077"]);
    }

    #[test]
    fn refuses_while_steam_runs() {
        let home = steam();
        let root = find_root(home.path()).unwrap();
        let proc_dir = proc_without_steam();
        fs::create_dir_all(proc_dir.path().join("4242")).unwrap();
        fs::write(proc_dir.path().join("4242/comm"), "steam\n").unwrap();
        assert!(is_running(proc_dir.path()));
        assert!(set_wrapped(&root, proc_dir.path(), &[570], true).is_err());
        assert!(!wait_closed(proc_dir.path(), Duration::ZERO));
        fs::remove_dir_all(proc_dir.path().join("4242")).unwrap();
        assert!(wait_closed(proc_dir.path(), Duration::ZERO));
        assert!(!installed_games(&root).iter().any(|game| game.wrapped));
    }

    #[test]
    fn no_steam_no_games() {
        let home = tempfile::tempdir().unwrap();
        assert!(find_root(home.path()).is_none());
        assert!(installed_games(home.path()).is_empty());
    }
}
