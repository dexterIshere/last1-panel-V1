//! go-to-linux's Signal desktop on Hyprland 0.57: go-to-linux writes its own
//! hyprland.lua (which rereads monitors.conf and gtl-machine.conf on every
//! load), without what the player changed in their hyprland.conf (wallpaper,
//! binds, settings). Only those changes, meaning whatever isn't in any
//! hyprland.conf go-to-linux ever shipped, get converted into
//! `last1-panel-perso.lua`, loaded after the Signal desktop (go-to-linux
//! keeps the "last1-panel" lines in hyprland.lua).
//!
//! Taking a Signal shortcut for the player's removes it for good, so when
//! there's a doubt nothing is worked out: a Signal version we don't know, or
//! go-to-linux halfway through an update (its new model is in place long
//! before the player's file follows).

use super::hypr_conf::{Config, Item, Line};
use crate::player_file;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Every Signal desktop hyprland.conf go-to-linux shipped (go-to-linux repo,
/// linux/desktop/hypr/hyprland.conf ; the 9th was the 7th again). A new one
/// there has to be added here, until then the player's changes stay as they are.
const STOCK: [&str; 16] = [
    include_str!("signal_stock/v1.conf"),
    include_str!("signal_stock/v2.conf"),
    include_str!("signal_stock/v3.conf"),
    include_str!("signal_stock/v4.conf"),
    include_str!("signal_stock/v5.conf"),
    include_str!("signal_stock/v6.conf"),
    include_str!("signal_stock/v7.conf"),
    include_str!("signal_stock/v8.conf"),
    include_str!("signal_stock/v10.conf"),
    include_str!("signal_stock/v11.conf"),
    include_str!("signal_stock/v12.conf"),
    include_str!("signal_stock/v13.conf"),
    include_str!("signal_stock/v14.conf"),
    include_str!("signal_stock/v15.conf"),
    include_str!("signal_stock/v16.conf"),
    include_str!("signal_stock/v17.conf"),
];
/// The one the installed go-to-linux ships.
pub const INSTALLED_STOCK: &str = "/usr/local/share/gtl/desktop/hypr/hyprland.conf";
/// Signal desktop hyprland.lua shipped by go-to-linux.
pub const MODEL: &str = "/usr/local/share/gtl/desktop/hypr/hyprland.lua";
/// Version of go-to-linux, written at the very end of its updates.
pub const VERSION: &str = "/usr/local/lib/gtl/VERSION";
/// The player's changes, in Lua.
pub const FILE: &str = "last1-panel-perso.lua";

/// go-to-linux is being updated: its models are newer than the version it
/// writes last. One that stopped halfway doesn't count forever.
pub fn updating(model: &Path, version: &Path, now: SystemTime) -> bool {
    let changed = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    let (Some(model), Some(version)) = (changed(model), changed(version)) else { return false };
    model > version && now.duration_since(model).is_ok_and(|age| age < Duration::from_secs(3600))
}

/// What identifies an item: key and value, whitespace squashed.
fn identity(item: &Item) -> String {
    let squash = |s: &str| {
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        s.replace(" ,", ",").replace(", ", ",")
    };
    match item {
        Item::Line(line) => format!("{}={}", line.key, squash(&line.value)),
        Item::Block { kind, fields, .. } => {
            let mut fields: Vec<String> = fields.iter().map(|(k, v)| format!("{k}={}", squash(v))).collect();
            fields.sort();
            format!("{kind}{{{}}}", fields.join(";"))
        }
    }
}

/// Items written in `main` itself (not its `source`s, the Signal desktop
/// rereads those on its own).
fn own_items(config: &Config, main: &Path) -> Vec<Item> {
    config
        .items
        .iter()
        .filter(|item| match item {
            Item::Line(line) => line.file == main,
            Item::Block { file, .. } => file == main,
        })
        .cloned()
        .collect()
}

/// First word of a command (`swaybg -i ...` gives `swaybg`).
fn program(command: &str) -> Option<&str> {
    command.split_whitespace().next().map(|p| p.rsplit('/').next().unwrap_or(p))
}

/// `bind = SUPER SHIFT, S, ...`: what's pressed, however it's written.
fn combo(item: &Item) -> Option<(Vec<String>, String)> {
    let Item::Line(line) = item else { return None };
    if !line.key.starts_with("bind") {
        return None;
    }
    let (mods, rest) = line.value.split_once(',')?;
    let mut mods: Vec<String> = mods
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|name| !name.is_empty())
        .map(|name| match name.to_ascii_uppercase().as_str() {
            "WIN" | "LOGO" | "MOD4" | "META" => "SUPER".to_string(),
            "CONTROL" => "CTRL".to_string(),
            "MOD1" => "ALT".to_string(),
            name => name.to_string(),
        })
        .collect();
    mods.sort();
    mods.dedup();
    Some((mods, rest.split(',').next().unwrap_or_default().trim().to_ascii_lowercase()))
}

/// Program an `exec` line starts.
fn launched(item: &Item) -> Option<&str> {
    let Item::Line(line) = item else { return None };
    line.key.starts_with("exec").then(|| program(&line.value)).flatten()
}

fn stock_items(text: &str, home: &Path) -> Vec<Item> {
    let path = Path::new("/signal/hyprland.conf");
    own_items(&Config::parse(text, path, home), path)
}

/// The player's changes in `user` (their hyprland.conf) on top of the
/// `installed` Signal hyprland.conf, empty if there are none. `None` when it
/// can't be told for sure: not a Signal hyprland.conf, or an `installed` one
/// we don't know.
pub fn personal(user: &Path, home: &Path, installed: &str) -> Option<Config> {
    let ids = |items: &[Item]| items.iter().map(identity).collect::<HashSet<String>>();
    let stocks: Vec<Vec<Item>> = STOCK.iter().map(|text| stock_items(text, home)).collect();
    let signal = stock_items(installed, home);
    if !stocks.iter().any(|stock| ids(stock) == ids(&signal)) {
        return None;
    }

    let mine = own_items(&Config::read(user, home), user);
    changes(&mine, &signal, &stocks).map(Config::with_items)
}

fn changes(mine: &[Item], signal: &[Item], stocks: &[Vec<Item>]) -> Option<Vec<Item>> {
    let ids = |items: &[Item]| items.iter().map(identity).collect::<HashSet<String>>();
    let my_ids = ids(mine);
    let missing = |stock: &[Item]| stock.iter().filter(|item| !my_ids.contains(&identity(item))).count();
    // the version this file comes from: most in common, then least missing
    let base = stocks.iter().max_by_key(|stock| {
        let missing = missing(stock);
        (stock.len() - missing, std::cmp::Reverse(missing))
    })?;
    // less than half in common: not the Signal desktop, nothing to do
    if (base.len() - missing(base)) * 2 < base.len() {
        return None;
    }

    // a line of any version is Signal's, whatever go-to-linux updated or not
    let shipped: HashSet<String> = stocks.iter().flatten().map(identity).collect();
    let (theirs, own): (Vec<&Item>, Vec<&Item>) = mine.iter().partition(|item| shipped.contains(&identity(item)));
    let mut submap = false;
    let mut pressed: (HashSet<_>, HashSet<_>) = Default::default();
    for item in mine {
        match item {
            Item::Line(line) if line.key == "submap" => submap = line.value.trim() != "reset",
            // its own keys in there, the usual ones stay
            _ if submap => {}
            _ if shipped.contains(&identity(item)) => pressed.0.extend(combo(item)),
            _ => pressed.1.extend(combo(item)),
        }
    }
    let (kept, rebound) = pressed;
    // a shortcut that's gone was removed by the player only if the rest is that
    // version and nothing else, not a file go-to-linux moved halfway to another
    let base_ids = ids(base);
    let whole = theirs.iter().all(|item| base_ids.contains(&identity(item)));
    let shipped_with_it: HashSet<_> = base.iter().filter_map(combo).collect();

    let mut out = Vec::new();
    let mut unbound = HashSet::new();
    for item in signal {
        let (Some(combo), Item::Line(line)) = (combo(item), item) else { continue };
        let removed = whole && shipped_with_it.contains(&combo);
        if !kept.contains(&combo)
            && (rebound.contains(&combo) || removed)
            && unbound.insert(combo)
            && let Some((mods, rest)) = line.value.split_once(',')
        {
            let key = rest.split(',').next().unwrap_or_default().trim();
            out.push(Item::Line(Line {
                key: "unbind".into(),
                value: format!("{}, {key}", mods.trim()),
                ..line.clone()
            }));
        }
    }

    for item in own {
        // keyboard belongs to go-to-linux (gtl-machine.conf, reread by the
        // Signal desktop), never taken from an old hyprland.conf
        if let Item::Line(line) = item
            && (line.key.starts_with("input:kb_")
                || line.key == "input:numlock_by_default"
                || line.key == "input:resolve_binds_by_sym")
        {
            continue;
        }

        let mut item = item.clone();
        // replaced launch (wallpaper...): kill the Signal desktop's one first
        if let Some(prog) = launched(&item).map(str::to_string)
            && signal.iter().any(|s| launched(s) == Some(&prog))
            && !theirs.iter().any(|t| launched(t) == Some(&prog))
            && let Item::Line(line) = &mut item
        {
            line.value = format!("sleep 1; pkill -x {prog}; {}", line.value);
        }
        out.push(item);
    }
    Some(out)
}

/// What the file does: no comments, no blank lines, none of our lines.
fn core_text(text: &str) -> String {
    let counts = |l: &&str| !l.contains("last1-panel") && !l.trim().is_empty() && !l.trim_start().starts_with("--");
    text.lines().filter(counts).collect::<Vec<_>>().join("\n")
}

/// hyprland.lua is the Signal desktop one go-to-linux shipped (`model`),
/// maybe plus our lines.
pub fn signal_lua_in_place(hypr_dir: &Path, model: &Path) -> bool {
    let (Ok(lua), Ok(model)) = (player_file::read(&hypr_dir.join("hyprland.lua")), player_file::read(model)) else {
        return false;
    };
    let model = core_text(&model);
    !model.is_empty() && core_text(&lua) == model
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAST: &str = STOCK[STOCK.len() - 1];

    /// Lua of the changes in `text`, a player's hyprland.conf, on top of `installed`.
    fn lua(text: &str, installed: &str) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("hyprland.conf");
        fs::write(&user, text).unwrap();
        personal(&user, dir.path(), installed).map(|config| super::super::hypr_convert::convert(&config).lua)
    }

    /// Same, line by line, without comments and blank lines.
    fn lines(text: &str, installed: &str) -> Vec<String> {
        let lua = lua(text, installed).expect("a Signal desktop we know");
        lua.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("--")).map(str::to_string).collect()
    }

    fn with_line(text: &str, old: &str, new: &str) -> String {
        assert!(text.lines().any(|line| line == old), "{old}");
        text.lines().map(|line| if line == old { new } else { line }).collect::<Vec<_>>().join("\n") + "\n"
    }

    #[test]
    fn only_the_players_changes_are_kept() {
        let text = with_line(LAST, "    gaps_out = 12", "    gaps_out = 5");
        let text = with_line(&text, "exec-once = $gtl/gtl-fond", "exec-once = $gtl/gtl-fond ~/Images/chat.png");
        let text = with_line(&text, "bind = SUPER, B, exec, $gtl/gtl-navigateur", "bind = SUPER, B, exec, kitty");
        let text = with_line(&text, "bind = SUPER, P, exec, nwg-displays", "");
        let text =
            text + "bind = SUPER, W, exec, firefox\nsubmap = taille\nbind = , Print, submap, reset\nsubmap = reset\n";
        let lua = lua(&text, LAST).unwrap();
        assert!(lua.contains("hl.unbind(\"SUPER + B\")") && lua.contains("kitty"), "{lua}");
        assert!(lua.contains("firefox") && !lua.contains("hl.unbind(\"SUPER + W\")"), "{lua}");
        assert!(lua.contains("hl.unbind(\"SUPER + P\")"), "removed by the player: {lua}");
        assert_eq!(lua.matches("hl.unbind(").count(), 2, "{lua}");
        assert!(lua.contains("gaps_out = 5") && !lua.contains("border_size"), "{lua}");
        assert!(lua.contains("pkill -x gtl-fond; /usr/local/lib/gtl/desktop/gtl-fond"), "{lua}");

        // both actions on one key: Signal's stays, theirs comes on top
        let both = LAST.to_string() + "bind = SUPER, B, exec, notify-send hi\n";
        let both = lines(&both, LAST).join("\n");
        assert!(both.contains("notify-send") && !both.contains("unbind"), "{both}");
    }

    #[test]
    fn every_shipped_version_is_signal_and_nothing_else() {
        for (i, stock) in STOCK.iter().enumerate() {
            // up to date, or go-to-linux's new model in place before the
            // player's file follows
            for installed in [stock, STOCK[(i + 1).min(STOCK.len() - 1)], LAST] {
                assert_eq!(lines(stock, installed), Vec::<String>::new(), "version {i}");
            }
            let mine = stock.to_string() + "bind = SUPER, W, exec, kitty\n";
            for installed in [STOCK[(i + 1).min(STOCK.len() - 1)], LAST] {
                assert_eq!(lines(&mine, installed), [r#"hl.bind("SUPER + W", hl.dsp.exec_cmd("kitty"))"#], "{i}");
            }
        }
    }

    #[test]
    fn a_file_moved_halfway_to_a_new_version_loses_no_shortcut() {
        // what go-to-linux makes of the 2nd version: today's lines, the old
        // screenshot ones, and no display shortcut
        let text = with_line(LAST, "bind = SUPER, P, exec, nwg-displays", "");
        let text =
            with_line(&text, "bind = , Print, exec, $gtl/gtl-capture", "bind = , Print, exec, $gtl/gtl-capture ecran");
        assert_eq!(lines(&text, LAST), Vec::<String>::new());
    }

    #[test]
    fn unknown_versions_are_left_alone() {
        let newer = LAST.to_string() + "bind = SUPER, J, exec, $gtl/gtl-nouveau\n";
        assert!(lua(LAST, &newer).is_none(), "installed version we don't know");
        assert!(lua("bind = SUPER, Q, killactive,\n", LAST).is_none(), "another desktop");
        // only comments changed: same version
        assert!(lua(LAST, &format!("# nouveau\n{LAST}")).is_some());
    }

    #[test]
    fn go_to_linux_halfway_through_an_update_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let (model, version) = (dir.path().join("hyprland.conf"), dir.path().join("VERSION"));
        let now = SystemTime::now();
        let touch = |path: &Path, ago: u64| {
            let file = fs::File::create(path).unwrap();
            file.set_modified(now - Duration::from_secs(ago)).unwrap();
        };
        touch(&model, 60);
        assert!(!updating(&model, &version, now), "no version to compare with");
        touch(&version, 86_400);
        assert!(updating(&model, &version, now));
        touch(&version, 30);
        assert!(!updating(&model, &version, now), "finished");
        touch(&version, 86_400);
        touch(&model, 7200);
        assert!(!updating(&model, &version, now), "stopped halfway two hours ago");
    }

    #[test]
    fn signal_desktop_is_recognized_with_our_lines() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("model.lua");
        fs::write(&model, "-- Signal\nlocal ok = pcall(dofile, \"signal.lua\")\n").unwrap();
        fs::write(dir.path().join("hyprland.lua"), "-- older note\nlocal ok = pcall(dofile, \"signal.lua\")\n")
            .unwrap();
        // the comment and the line we add ourselves
        super::super::hypr_lua::ensure_required(dir.path(), "last1-panel-mouse.lua").unwrap();
        assert!(signal_lua_in_place(dir.path(), &model));
        fs::write(dir.path().join("hyprland.lua"), "hl.config({})\n").unwrap();
        assert!(!signal_lua_in_place(dir.path(), &model));
    }
}
