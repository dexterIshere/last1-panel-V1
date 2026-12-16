//! The player's scripts and bars that drive Hyprland through `hyprctl`
//! (Waybar, ~/.config/hypr scripts, hypridle...). 0.57 refuses
//! `hyprctl keyword` and the old dispatchers (`dispatch workspace 1`).
//! Literal calls get rewritten (`hyprctl dispatch 'hl.dsp...'`,
//! `hyprctl eval 'hl.config(...)'`). Calls that depend on the script
//! (`$variable`, math) get listed, never guessed.

use super::hypr_convert::value;
use super::hypr_options::OPTIONS;
use std::fs;
use std::path::{Path, PathBuf};

/// How the text around the command is written.
#[derive(Clone, Copy, PartialEq)]
pub enum Context {
    /// Script or file read by sh (hypridle, hyprlock...).
    Shell,
    /// Inside a JSON string (Waybar config), where `"` becomes `\"`.
    Json,
}

/// End of the hyprctl command: a shell separator, or the quote closing the
/// string around it (`bash -c "hyprctl ..."`, JSON string). `None` when
/// there are quotes inside the args, so the command depends on how it's
/// written (left as is and reported).
fn command_end(rest: &str, context: Context) -> Option<usize> {
    let mut end = rest.len();
    for pat in [";", "&&", "||", "|", "\n", "`", ")"] {
        if let Some(i) = rest.find(pat) {
            end = end.min(i);
        }
    }

    let segment = &rest[..end];
    let quotes: &[char] = if context == Context::Json { &['"', '\\'] } else { &['"', '\''] };
    match segment.find(quotes) {
        None => Some(end),
        // the quote closes the string around it, so it ends the segment
        Some(q) if segment[q + 1..].trim().is_empty() || context == Context::Json && segment[q..].starts_with('"') => {
            Some(q)
        }
        Some(_) => None,
    }
}

/// `hyprctl keyword a:b value` to `hl.config(...)`.
fn keyword(rest: &str) -> Option<String> {
    let (key, val) = rest.trim().split_once(char::is_whitespace)?;
    if key == "monitor" {
        return super::hyprland::Rule::parse(&format!("monitor = {val}")).map(|r| r.lua());
    }

    let kind = OPTIONS.iter().find(|(name, _)| *name == key).map(|(_, k)| *k)?;
    let v = value(kind, val)?;
    let key = key.replace('-', "_");
    let path: Vec<&str> = key.split([':', '.']).collect();
    let mut lua = v;
    for part in path.iter().rev() {
        lua = format!("{{ {part} = {lua} }}");
    }
    Some(format!("hl.config({lua})"))
}

/// Rewrites a text. Returns the new text and what couldn't be rewritten.
pub fn rewrite(text: &str, context: Context) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut left = Vec::new();
    let mut rest = text;

    while let Some(i) = rest.find("hyprctl ") {
        out.push_str(&rest[..i]);
        let after = &rest[i + "hyprctl ".len()..];
        let Some(end) = command_end(after, context) else {
            // quoted args, someone has to check those by hand
            let line_end = after.find('\n').unwrap_or(after.len());
            let shown = after[..line_end].trim_end();
            if shown.starts_with("dispatch") && !shown.contains("hl.")
                || shown.starts_with("keyword")
                || shown.starts_with("--batch")
            {
                left.push(format!("hyprctl {shown}"));
            }
            out.push_str(&format!("hyprctl {}", &after[..line_end]));
            rest = &after[line_end..];
            continue;
        };

        let command = &after[..end];
        let trimmed = command.trim_end();
        let (verb, args) = trimmed.trim_start().split_once(char::is_whitespace).unwrap_or((trimmed.trim_start(), ""));
        let args = args.trim();
        let lua = match verb {
            // already Lua, or nothing to say
            "dispatch" if args.starts_with("hl.") || args.starts_with('\'') || args.starts_with('"') => None,
            "dispatch" | "keyword" if args.contains('$') || args.contains('`') => {
                left.push(format!("hyprctl {trimmed}"));
                None
            }
            "dispatch" => {
                let (name, dargs) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
                let lua = super::hypr_dispatch::dispatcher(name, dargs).map(|l| ("dispatch", l));
                if lua.is_none() {
                    left.push(format!("hyprctl {trimmed}"));
                }
                lua
            }
            "keyword" => {
                let lua = keyword(args).map(|l| ("eval", l));
                if lua.is_none() {
                    left.push(format!("hyprctl {trimmed}"));
                }
                lua
            }
            "--batch" => {
                left.push(format!("hyprctl {trimmed}"));
                None
            }
            _ => None,
        };

        match lua {
            Some((new_verb, code)) => {
                let code = if context == Context::Json { code.replace('"', "\\\"") } else { code };
                out.push_str(&format!("hyprctl {new_verb} '{code}'"));
                out.push_str(&command[trimmed.len()..]);
            }
            None => out.push_str(&format!("hyprctl {command}")),
        }
        rest = &after[end..];
    }

    out.push_str(rest);
    (out, left)
}

/// Files to look at: desktop tool configs and the player's scripts.
pub fn candidates(home: &Path) -> Vec<(PathBuf, Context)> {
    let dirs = [
        ".config/hypr",
        ".config/waybar",
        ".config/swaync",
        ".config/wlogout",
        ".config/rofi",
        ".config/wofi",
        ".config/fuzzel",
        ".config/mako",
        ".config/dunst",
        ".local/bin",
    ];

    let mut found = Vec::new();
    for dir in dirs {
        let mut stack = vec![home.join(dir)];
        while let Some(d) = stack.pop() {
            let Ok(entries) = fs::read_dir(&d) else { continue };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.len() < 1 << 20 {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    // hyprland.conf is converted separately, .lua files are already in the new format
                    if name.ends_with(".lua") || name == "hyprland.conf" || name.ends_with(".last1-panel.bak") {
                        continue;
                    }
                    let json = name.ends_with(".json")
                        || name.ends_with(".jsonc")
                        || (dir == ".config/waybar" && !name.contains('.'));
                    found.push((path, if json { Context::Json } else { Context::Shell }));
                }
            }
        }
    }

    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// What the rewrite would change: file, new text, what's left.
pub struct Change {
    pub path: PathBuf,
    pub text: String,
    pub left: Vec<String>,
}

pub fn plan(home: &Path) -> Vec<Change> {
    candidates(home)
        .into_iter()
        .filter_map(|(path, context)| {
            let text = fs::read_to_string(&path).ok()?;
            if !text.contains("hyprctl ") {
                return None;
            }
            let (new, left) = rewrite(&text, context);
            (new != text || !left.is_empty()).then_some(Change { path, text: new, left })
        })
        .collect()
}

/// Writes the changes, keeping the original next to it (`.last1-panel.bak`).
pub fn apply(changes: &[Change]) -> std::io::Result<()> {
    for change in changes {
        let backup = PathBuf::from(format!("{}.last1-panel.bak", change.path.display()));
        if !backup.exists() {
            fs::copy(&change.path, &backup)?;
        }
        let permissions = fs::metadata(&change.path)?.permissions();
        fs::write(&change.path, &change.text)?;
        fs::set_permissions(&change.path, permissions)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_calls_are_rewritten_dynamic_ones_listed() {
        let script = "#!/bin/sh\nhyprctl dispatch workspace 3 && notify-send ok\nhyprctl keyword general:gaps_out 5\nhyprctl dispatch workspace \"$1\"\nhyprctl dispatch 'hl.dsp.exit()'\nhyprctl clients -j\n";
        let (new, left) = rewrite(script, Context::Shell);
        assert_eq!(
            new,
            "#!/bin/sh\nhyprctl dispatch 'hl.dsp.focus({ workspace = \"3\" })' && notify-send ok\nhyprctl eval 'hl.config({ general = { gaps_out = 5 } })'\nhyprctl dispatch workspace \"$1\"\nhyprctl dispatch 'hl.dsp.exit()'\nhyprctl clients -j\n"
        );
        assert_eq!(left, ["hyprctl dispatch workspace \"$1\""]);

        // inside a bash -c string: rewritten
        let (new, left) = rewrite("bash -c \"hyprctl dispatch exit\"\n", Context::Shell);
        assert_eq!((new.as_str(), left.len()), ("bash -c \"hyprctl dispatch 'hl.dsp.exit()'\"\n", 0));

        // Waybar: inside a JSON string
        let waybar = r#"{ "on-scroll-up": "hyprctl dispatch workspace e+1", "on-click": "hyprctl dispatch dpms off" }"#;
        let (new, left) = rewrite(waybar, Context::Json);
        assert!(left.is_empty());
        assert_eq!(
            new,
            r#"{ "on-scroll-up": "hyprctl dispatch 'hl.dsp.focus({ workspace = \"e+1\" })'", "on-click": "hyprctl dispatch 'hl.dsp.dpms({ action = \"off\" })'" }"#
        );

        // hypridle.conf: read by sh
        let (new, _) = rewrite("    on-timeout = hyprctl dispatch dpms off\n", Context::Shell);
        assert_eq!(new, "    on-timeout = hyprctl dispatch 'hl.dsp.dpms({ action = \"off\" })'\n");
    }
}
