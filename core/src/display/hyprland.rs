//! Hyprland: screens read with `hyprctl -j monitors all`, set with
//! `monitor = ...` rules in ~/.config/hypr/monitors.conf (which go-to-linux's
//! Signal desktop and nwg-displays already use).
//!
//! - up to 0.56, Hyprland reads monitors.conf itself, rules go live with
//!   `hyprctl keyword monitor`
//! - 0.57 and up (Lua config, hypr_lua.rs), our `last1-panel-monitors.lua`
//!   (hypr_screens.lua) rereads monitors.conf on every load, whoever wrote it.
//!   Everything goes live with `hyprctl reload`: `hl.monitor` only adds to a
//!   rule already loaded, it can't take a color profile off.
//!
//! Hyprland has no main screen. The one the player picks is written in
//! `last1-panel-ecran-principal.txt`: X11 games (Proton) see it as RandR's
//! primary output (x11.rs, kept by the session service), and on 0.57 and up
//! `last1-panel-ecran-principal.lua` (hypr_main_screen.lua) opens games there
//! and starts the session on it. Nobody picked one: none of this exists.
//!
//! A change is shown first and only written once the player keeps it: whatever
//! happens in between, a reload brings back the screens as they were.
//!
//! As long as monitors.conf starts with "# gtl:auto", go-to-linux puts native
//! resolution and max refresh back on every login. Setting a screen here
//! replaces that header so the player's setting wins; colors alone don't.

use super::model::{self, Mode, Output, OutputChange, Position, Rotation, Vrr};
use super::{DisplayBackend, Features, ProfileState, x11};
use crate::color::icc::Transfer;
use crate::error::{CoreError, CoreResult};
use crate::exec::Exec;
use crate::i18n::t;
use crate::player_file;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const PROGRAM: &str = "hyprctl";
const GTL_AUTO: &str = "# gtl:auto";
/// What 0.57 and up loads (hypr_screens.lua).
const SCRIPT: &str = "last1-panel-monitors.lua";
/// Color profile of each screen, "DP-1 = /path.icc": on 0.57 and up, all of them
/// (go-to-linux rewrites monitors.conf on every login), before, those waiting
/// for HDR to be turned off.
const COLOURS: &str = "last1-panel-couleurs.txt";
/// Rules being tried, the first line says until when (0.57 and up).
const TRY: &str = "last1-panel-essai.txt";
/// The main screen the player picked, "DP-1 = make model serial".
const MAIN: &str = "last1-panel-ecran-principal.txt";
/// What 0.57 and up does with it (hypr_main_screen.lua).
const MAIN_SCRIPT: &str = "last1-panel-ecran-principal.lua";
/// The one being tried, in `TRY`.
const TRY_MAIN: &str = "# écran principal : ";
/// Rule of a screen that's off, kept as a comment so it comes back as it was.
const SAVED: &str = "# last1-panel, écran éteint : ";
const HEADER: [&str; 3] = [
    "# Écrans réglés avec Last1 Panel (définition, fréquence, échelle, couleurs).",
    "# Vous pouvez modifier ce fichier : Last1 Panel ne change que les lignes des écrans",
    "# que vous réglez dans sa fenêtre.",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    #[serde(default)]
    id: i64,
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    description: String,
    width: u32,
    height: u32,
    refresh_rate: f64,
    x: i32,
    y: i32,
    scale: f64,
    #[serde(default)]
    transform: u32,
    #[serde(default)]
    disabled: bool,
    /// Shows the same thing as the one with this id: takes no place on the desktop.
    #[serde(default)]
    mirror_of: String,
    #[serde(default)]
    current_format: String,
    #[serde(default)]
    available_modes: Vec<String>,
}

impl Monitor {
    /// On, with a place of its own.
    fn active(&self) -> bool {
        !self.disabled && matches!(self.mirror_of.as_str(), "" | "none")
    }
}

/// The main screen, as the player picked it.
#[derive(Debug, Clone, PartialEq)]
struct Main {
    connector: String,
    /// Make, model and serial, to know it on another connector. Empty: Hyprland
    /// doesn't know them.
    description: String,
}

impl Main {
    fn parse(line: &str) -> Option<Self> {
        let (connector, description) = line.split_once('=')?;
        let connector = connector.trim().to_string();
        (!connector.is_empty()).then(|| Self { connector, description: description.trim().to_string() })
    }

    fn line(&self) -> String {
        format!("{} = {}", self.connector, self.description)
    }

    /// Where it is now: the same screen on any connector, else whichever took
    /// its place (hypr_main_screen.lua looks for it the same way).
    fn among<'a>(&self, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
        let mut same: Vec<&Monitor> =
            monitors.iter().filter(|m| !m.description.is_empty() && m.description == self.description).collect();
        same.sort_by_key(|m| m.name != self.connector);
        same.into_iter()
            .find(|m| m.active())
            .or_else(|| monitors.iter().find(|m| m.active() && m.name == self.connector))
    }
}

/// "2560x1440@165.00Hz" to a mode.
fn parse_mode(text: &str) -> Option<Mode> {
    let (size, rate) = text.trim().trim_end_matches("Hz").split_once('@')?;
    let (width, height) = size.split_once('x')?;
    Some(Mode::new(width.parse().ok()?, height.parse().ok()?, rate.parse().ok()?))
}

/// hyprlang `monitor = name, mode, position, scale, key, value...` rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub name: String,
    pub mode: String,
    pub position: String,
    pub scale: String,
    /// The rest of the args, in pairs (transform, bitdepth, cm, vrr, icc...).
    pub extras: Vec<(String, String)>,
    pub disabled: bool,
}

impl Rule {
    /// Parses a `monitor = ...` line. Special forms (`addreserved`, bare
    /// `transform`) aren't full rules, so we leave them alone.
    pub fn parse(line: &str) -> Option<Rule> {
        let line = line.split('#').next()?.trim();
        let (key, value) = line.split_once('=')?;
        if key.trim() != "monitor" {
            return None;
        }

        let args: Vec<String> = value.split(',').map(|arg| arg.trim().to_string()).collect();
        let name = args.first()?.clone();
        match args.get(1).map(String::as_str) {
            Some("disable" | "disabled") => {
                return Some(Rule {
                    name,
                    mode: String::new(),
                    position: String::new(),
                    scale: String::new(),
                    extras: Vec::new(),
                    disabled: true,
                });
            }
            Some("addreserved" | "transform") | None => return None,
            _ => {}
        }

        if args.len() < 4 {
            return None;
        }
        let extras =
            args[4..].chunks(2).filter(|pair| pair.len() == 2).map(|pair| (pair[0].clone(), pair[1].clone())).collect();
        Some(Rule {
            name,
            mode: args[1].clone(),
            position: args[2].clone(),
            scale: args[3].clone(),
            extras,
            disabled: false,
        })
    }

    pub fn extra(&self, key: &str) -> Option<&str> {
        self.extras.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn set_extra(&mut self, key: &str, value: Option<String>) {
        match value {
            Some(value) => match self.extras.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = value,
                None => self.extras.push((key.to_string(), value)),
            },
            None => self.extras.retain(|(k, _)| k != key),
        }
    }

    pub fn is_hdr(&self) -> bool {
        matches!(self.extra("cm"), Some("hdr" | "hdredid"))
    }

    /// Without the size and place Hyprland gives a screen that's off (0x0 at
    /// -1x-1), which an older version of ours could write down.
    fn sane(mut self) -> Rule {
        if self.mode.starts_with("0x0") {
            self.mode.clear();
        }
        if self.position == "-1x-1" {
            self.position.clear();
        }
        self
    }

    /// Same rule, color profile aside.
    fn same_but_profile(&self, other: &Rule) -> bool {
        let plain = |rule: &Rule| {
            let mut rule = rule.clone();
            rule.set_extra("icc", None);
            rule
        };
        plain(self) == plain(other)
    }

    /// Rule args without "monitor = " (for `hyprctl keyword monitor`).
    pub fn arguments(&self) -> String {
        if self.disabled {
            return format!("{}, disable", self.name);
        }
        let mut parts = vec![self.name.clone(), self.mode.clone(), self.position.clone(), self.scale.clone()];
        for (key, value) in &self.extras {
            parts.push(key.clone());
            parts.push(value.clone());
        }
        parts.join(", ")
    }

    pub fn line(&self) -> String {
        format!("monitor = {}", self.arguments())
    }

    /// Same rule for Hyprland 0.57+: `hl.monitor({ ... })`. Args we don't know
    /// get dropped (an unknown field would be a config error).
    pub fn lua(&self) -> String {
        use super::hypr_lua::string;
        if self.disabled {
            return format!("hl.monitor({{ output = {}, disabled = true }})", string(&self.name));
        }
        let mut fields = vec![
            format!("output = {}", string(&self.name)),
            format!("mode = {}", string(&self.mode)),
            format!("position = {}", string(&self.position)),
            format!("scale = {}", string(&self.scale)),
        ];

        for (key, value) in &self.extras {
            let number = |v: &str| v.parse::<f64>().ok().map(|n| format!("{key} = {n}"));
            let field = match key.as_str() {
                "transform"
                | "bitdepth"
                | "vrr"
                | "supports_wide_color"
                | "supports_hdr"
                | "sdr_max_luminance"
                | "max_luminance"
                | "max_avg_luminance" => value.parse::<i64>().ok().map(|n| format!("{key} = {n}")),
                "sdrbrightness" | "sdrsaturation" | "sdr_min_luminance" | "min_luminance" => number(value),
                "cm" | "sdr_eotf" | "icc" | "mirror" => Some(format!("{key} = {}", string(value))),
                _ => None,
            };
            fields.extend(field);
        }
        format!("hl.monitor({{ {} }})", fields.join(", "))
    }
}

/// monitors.conf: the rules, with the other lines kept where they are.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MonitorsFile {
    lines: Vec<String>,
}

impl MonitorsFile {
    pub fn parse(text: &str) -> Self {
        Self { lines: text.lines().map(str::to_string).collect() }
    }

    /// All active rules (not the saved ones of screens that are off).
    pub fn rules(&self) -> Vec<Rule> {
        self.lines.iter().filter_map(|line| Rule::parse(line)).collect()
    }

    /// Rule we saved aside when we turned the screen off.
    pub fn saved_rule(&self, name: &str) -> Option<Rule> {
        self.lines
            .iter()
            .filter_map(|line| Rule::parse(line.strip_prefix(SAVED)?))
            .rfind(|rule| rule.name == name && !rule.disabled)
    }

    pub fn rule(&self, name: &str) -> Option<Rule> {
        // Hyprland keeps the last rule with a given name
        self.lines.iter().filter_map(|line| Rule::parse(line)).rfind(|rule| rule.name == name)
    }

    /// The rule Hyprland uses for a screen: by its connector or its
    /// description, else the one for every screen, under the connector's name.
    fn applied(&self, name: &str, description: &str) -> Option<Rule> {
        let description = description.replace(',', "");
        let theirs = |rule: &Rule| match rule.name.strip_prefix("desc:") {
            Some(start) => !start.trim().is_empty() && description.starts_with(start.trim()),
            None => rule.name == name,
        };
        let rules = self.rules();
        let any = || rules.iter().rfind(|rule| rule.name.is_empty()).cloned();
        rules.iter().rfind(|rule| theirs(rule)).cloned().or_else(|| Some(Rule { name: name.to_string(), ..any()? }))
    }

    pub fn is_gtl_auto(&self) -> bool {
        self.lines.first().is_some_and(|line| line.trim() == GTL_AUTO)
    }

    /// Rules an older version of ours wrote wrong, put right: a color profile
    /// next to HDR (which Hyprland then ignores), moved to `waiting`, the size
    /// and place of a screen that's off, and VRR in videos too where the
    /// desktop only wants it in games (`games_only`). True if something changed.
    fn repair(&mut self, games_only: bool, waiting: &mut BTreeMap<String, String>) -> bool {
        let mut changed = false;
        for line in &mut self.lines {
            let (start, text) = match line.strip_prefix(SAVED) {
                Some(rest) => (SAVED, rest),
                None => ("", line.as_str()),
            };
            let Some(before) = Rule::parse(text).filter(|rule| !rule.disabled) else { continue };
            let mut rule = before.clone().sane();
            if rule.mode.is_empty() {
                rule.mode = "preferred".into();
            }
            if rule.position.is_empty() {
                rule.position = "auto".into();
            }
            if rule.is_hdr()
                && let Some(icc) = rule.extra("icc").map(str::to_string)
            {
                waiting.entry(rule.name.clone()).or_insert(icc);
                rule.set_extra("icc", None);
            }
            if games_only && rule.extra("vrr") == Some("2") {
                rule.set_extra("vrr", Some("3".into()));
            }
            if rule != before {
                let comment = text.find('#').map(|at| format!(" {}", &text[at..])).unwrap_or_default();
                *line = format!("{start}{}{comment}", rule.line());
                changed = true;
            }
        }
        changed
    }

    /// Replaces this screen's rule (or appends it).
    pub fn set_rule(&mut self, rule: &Rule) {
        let colours_only = self.rule(&rule.name).is_some_and(|before| before.same_but_profile(rule));
        if self.is_gtl_auto() && !colours_only {
            // swap go-to-linux's header ("# gtl:auto" and its two explanation
            // lines) for ours
            let explanation = self.lines.iter().skip(1).take_while(|line| line.starts_with('#')).count();
            self.lines.splice(0..1 + explanation, HEADER.iter().map(|line| line.to_string()));
        } else if self.lines.is_empty() {
            self.lines.extend(HEADER.iter().map(|line| line.to_string()));
        }

        // screen back on: its saved rule isn't needed anymore. Screen off: the
        // full rule stays as a comment
        let was_off = self.rule(&rule.name).is_some_and(|before| before.disabled);
        let saved = (rule.disabled && !(was_off && self.saved_rule(&rule.name).is_some()) && !rule.mode.is_empty())
            .then(|| format!("{SAVED}{}", Rule { disabled: false, ..rule.clone() }.line()));
        if !rule.disabled || saved.is_some() {
            self.lines.retain(|line| {
                !line.strip_prefix(SAVED).and_then(Rule::parse).is_some_and(|saved| saved.name == rule.name)
            });
        }

        let mut replaced = false;
        self.lines.retain_mut(|line| match Rule::parse(line) {
            Some(existing) if existing.name == rule.name => {
                if replaced {
                    false
                } else {
                    // keep the user's end of line comment
                    let comment = line.find('#').map(|at| line[at..].to_string());
                    *line = match comment {
                        Some(comment) => format!("{} {comment}", rule.line()),
                        None => rule.line(),
                    };
                    replaced = true;
                    true
                }
            }
            _ => true,
        });

        if !replaced {
            self.lines.push(rule.line());
        }
        if let Some(saved) = saved {
            let at = self.lines.iter().position(|line| Rule::parse(line).is_some_and(|r| r.name == rule.name));
            self.lines.insert(at.unwrap_or(self.lines.len()), saved);
        }
    }

    pub fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }
}

/// The scale Hyprland will actually use: the closest one (in 1/120 steps)
/// that gives a whole size, like CMonitor::applyMonitorRule.
pub fn valid_scale(width: u32, height: u32, scale: f64) -> f64 {
    let (w, h) = (f64::from(width), f64::from(height));
    let clean = |s: f64| (w / s) == (w / s).round() && (h / s) == (h / s).round();
    if scale <= 0.0 || clean(scale) {
        return scale;
    }

    let search = (scale * 120.0).round();
    if clean(search / 120.0) {
        return search / 120.0;
    }

    for i in 1..90 {
        let (up, down) = ((search + f64::from(i)) / 120.0, (search - f64::from(i)) / 120.0);
        if clean(up) {
            return up;
        }
        if down > 0.0 && clean(down) {
            return down;
        }
    }
    scale
}

fn format_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

pub struct Hyprland {
    exec: Arc<dyn Exec>,
    sys: PathBuf,
    /// ~/.config/hypr
    config_dir: PathBuf,
    /// Socket of its Xwayland.
    x11: Option<PathBuf>,
}

impl Hyprland {
    pub fn new(exec: Arc<dyn Exec>, sys: PathBuf, config_dir: PathBuf) -> Self {
        Self { exec, sys, config_dir, x11: None }
    }

    /// With the display X11 games are on (`DISPLAY`).
    pub fn with_x11(self, display: Option<String>) -> Self {
        Self { x11: display.and_then(|display| x11::socket(&display)), ..self }
    }

    fn monitors_conf(&self) -> PathBuf {
        self.config_dir.join("monitors.conf")
    }

    fn file(&self) -> CoreResult<MonitorsFile> {
        Ok(MonitorsFile::parse(&player_file::read(&self.monitors_conf())?))
    }

    /// Lua config (Hyprland 0.57+): hyprland.conf and monitors.conf aren't read
    /// anymore and `hyprctl keyword` is refused.
    fn lua(&self) -> bool {
        super::hypr_lua::uses_lua(&self.config_dir)
    }

    /// go-to-linux's Signal desktop.
    fn signal(&self) -> bool {
        self.config_dir.join("gtl-machine.conf").exists()
    }

    fn monitors(&self) -> CoreResult<Vec<Monitor>> {
        let output = self.exec.run_ok(PROGRAM, &["-j".into(), "monitors".into(), "all".into()])?;
        serde_json::from_str(&output.stdout).map_err(|error| CoreError::Unreadable(PROGRAM.into(), error.to_string()))
    }

    /// Default VRR (`misc:vrr`), for screens without a `vrr` rule.
    fn default_vrr(&self) -> u32 {
        let Ok(output) = self.exec.run(PROGRAM, &["-j".into(), "getoption".into(), "misc:vrr".into()]) else {
            return 0;
        };
        serde_json::from_str::<serde_json::Value>(&output.stdout)
            .ok()
            .and_then(|value| value.get("int")?.as_u64())
            .unwrap_or(0) as u32
    }

    /// `COLOURS`: which color profile each screen has.
    fn colours(&self) -> CoreResult<BTreeMap<String, String>> {
        let text = player_file::read(&self.config_dir.join(COLOURS))?;
        Ok(text
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once(" = "))
            .map(|(name, icc)| (name.trim().to_string(), icc.trim().to_string()))
            .collect())
    }

    fn save_colours(&self, colours: &BTreeMap<String, String>) -> CoreResult<bool> {
        let path = self.config_dir.join(COLOURS);
        if colours.is_empty() && !path.exists() {
            return Ok(false);
        }
        let mut text = String::from("# Profils de couleurs des écrans, écrits par Last1 Panel.\n");
        for (name, icc) in colours {
            text.push_str(&format!("{name} = {icc}\n"));
        }
        player_file::write(&path, &text)
    }

    /// Color profile in place on a screen whose rule is `rule` (or waiting for
    /// HDR to be turned off).
    fn colour_of(&self, rule: &Rule, colours: &BTreeMap<String, String>) -> Option<String> {
        let waiting = colours.get(&rule.name).cloned();
        let written = rule.extra("icc").map(str::to_string);
        match (self.lua(), rule.is_hdr()) {
            (false, false) => written,
            _ => waiting.or(written),
        }
    }

    /// Did the player pick a main screen?
    pub fn main_screen_picked(config_dir: &std::path::Path) -> bool {
        config_dir.join(MAIN).exists()
    }

    /// What's on screen for a try, empty once its time is up (hypr_screens.lua
    /// reads it the same way).
    fn tried(&self) -> String {
        let text = player_file::read(&self.config_dir.join(TRY)).unwrap_or_default();
        let until = text.lines().next().and_then(|line| line.rsplit(' ').next()?.parse().ok()).unwrap_or(0);
        let current = SystemTime::now() < SystemTime::UNIX_EPOCH + Duration::from_secs(until);
        if current { text } else { String::new() }
    }

    /// The main screen picked by the player, or being tried.
    fn main(&self) -> Option<Main> {
        if !self.lua() {
            return None;
        }
        let read = |name: &str| player_file::read(&self.config_dir.join(name)).unwrap_or_default();
        let tried = self.tried().lines().find_map(|line| Main::parse(line.strip_prefix(TRY_MAIN)?));
        tried.or_else(|| read(MAIN).lines().filter(|line| !line.starts_with('#')).find_map(Main::parse))
    }

    /// Name of the main screen the player picked, `None` if nobody did or if
    /// it isn't there.
    pub fn main_screen(&self) -> Option<String> {
        let main = self.main()?;
        Some(main.among(&self.monitors().ok()?)?.name.clone())
    }

    /// Main screen right away for X11 games. The session service does it again
    /// when it's lost (`keep_main_screen`), so no failure here.
    fn show_main(&self) {
        if let (Some(socket), Some(name)) = (&self.x11, self.main_screen()) {
            let _ = x11::set_primary(socket, &name);
        }
    }

    /// Keeps the main screen the player picked as the one X11 games see, until
    /// Xwayland goes away.
    pub fn keep_main_screen(&self) -> std::io::Result<()> {
        let socket = self.x11.as_ref().ok_or(std::io::ErrorKind::NotConnected)?;
        x11::keep_primary(socket, || self.main_screen())
    }

    fn to_output(
        &self,
        monitor: &Monitor,
        file: &MonitorsFile,
        default_vrr: u32,
        colours: &BTreeMap<String, String>,
        monitors: &[Monitor],
    ) -> Output {
        let applied = file.applied(&monitor.name, &monitor.description);
        // off: Hyprland doesn't know its size and place anymore, its rule does
        let name = applied.as_ref().map_or(&monitor.name, |rule| &rule.name);
        let rule =
            if monitor.disabled { file.saved_rule(name) } else { applied.filter(|r| !r.disabled) }.map(Rule::sane);
        let extra = |key: &str| rule.as_ref().and_then(|rule| rule.extra(key).map(str::to_string));
        let edid = crate::system::edid::for_connector(&self.sys, &monitor.name);

        let mut modes: Vec<Mode> = monitor.available_modes.iter().filter_map(|mode| parse_mode(mode)).collect();
        model::sort_modes(&mut modes);
        let (current, scale, transform) = if monitor.disabled {
            let mode = rule.as_ref().and_then(|rule| parse_mode(&rule.mode)).or_else(|| modes.first().cloned());
            let scale = rule.as_ref().and_then(|rule| rule.scale.parse().ok()).unwrap_or(1.0);
            (mode, scale, extra("transform").and_then(|value| value.parse().ok()).unwrap_or(0))
        } else {
            let mode = Mode::new(monitor.width, monitor.height, monitor.refresh_rate);
            (Some(mode), monitor.scale, monitor.transform)
        };
        let current_mode = current
            .as_ref()
            .and_then(|current| model::closest(&modes, |m| m, current).cloned())
            .or(current)
            .filter(|mode| mode.width > 0);
        let vrr = extra("vrr").and_then(|v| v.parse().ok()).unwrap_or(default_vrr);
        let shown = monitors.iter().find(|other| monitor.mirror_of == other.id.to_string());
        let twin = twin(monitor, rule.as_ref(), monitors);

        Output {
            name: monitor.name.clone(),
            label: edid
                .as_ref()
                .map(|m| m.label())
                .unwrap_or_else(|| if monitor.model.is_empty() { monitor.name.clone() } else { monitor.model.clone() }),
            enabled: !monitor.disabled,
            primary: false,
            primary_by_default: false,
            // off, it'll be one again once back on
            mirror_of: shown
                .or(twin.filter(|other| monitor.disabled && !other.disabled))
                .map(|other| other.name.clone()),
            twin_of: twin.map(|other| other.name.clone()),
            preferred_mode: modes.first().cloned(),
            modes,
            current_mode,
            position: Position { x: monitor.x, y: monitor.y },
            // Hyprland only uses multiples of 1/120 and only shows two
            // decimals (4/3 reads as 1.33)
            scale: (scale * 120.0).round() / 120.0,
            rotation: match transform {
                1 => Rotation::Left,
                2 => Rotation::Inverted,
                3 => Rotation::Right,
                _ => Rotation::Normal,
            },
            vrr: Some(match vrr {
                0 => Vrr::Never,
                1 => Vrr::Always,
                _ => Vrr::Fullscreen,
            }),
            hdr: edid.filter(|m| m.hdr).map(|_| rule.as_ref().is_some_and(Rule::is_hdr)),
            bit_depth: Some(
                if extra("bitdepth").as_deref() == Some("10") || monitor.current_format.contains("2101010") {
                    10
                } else {
                    8
                },
            ),
            icc_profile: Some(rule.as_ref().and_then(|rule| self.colour_of(rule, colours)).unwrap_or_default()),
        }
    }

    /// Full rule for a screen after a change: the rule Hyprland uses (or the one
    /// saved when it was turned off), then whatever changed between `before` and
    /// `after`. Args we don't touch stay as written (mirrored rotations,
    /// `vrr, 3`, args added by hand, `auto`), the `also` ones excepted.
    fn rule_for(&self, before: &Output, after: &Output, file: &MonitorsFile, description: &str, also: Also) -> Rule {
        let applied = file.applied(&after.name, description);
        let name = applied.as_ref().map_or_else(|| after.name.clone(), |rule| rule.name.clone());
        let mut rule =
            applied.filter(|rule| !rule.disabled).or_else(|| file.saved_rule(&name)).map(Rule::sane).unwrap_or_else(
                || Rule {
                    name,
                    mode: String::new(),
                    position: String::new(),
                    scale: String::new(),
                    extras: Vec::new(),
                    disabled: false,
                },
            );

        let turned_on = after.enabled && !before.enabled;
        let resized = after.current_mode != before.current_mode || after.scale != before.scale;
        // a new size goes with its place, or the neighbours end up on top of it
        let placed = resized
            || matches!(also, Also::PlaceAndSize | Also::Size)
            || after.position != before.position
            || after.rotation != before.rotation;
        if (resized || placed && !turned_on || rule.mode.is_empty())
            && let Some(mode) = &after.current_mode
        {
            rule.mode = format!("{}x{}@{}", mode.width, mode.height, format_number(mode.refresh_hz(), 3));
        }
        let position = format!("{}x{}", after.position.x, after.position.y);
        // its old place may be taken since
        let taken = turned_on && !rule.position.starts_with("auto") && rule.position != position;
        // a duplicate has none, see `plan`
        let arranged =
            matches!(also, Also::Place | Also::PlaceAndSize) || before.mirror_of.is_none() && (placed || taken);
        if arranged || rule.position.is_empty() {
            rule.position = position;
        }
        if resized || placed && !turned_on || rule.scale.is_empty() {
            rule.scale = format_number(after.scale, 4);
        }

        // a rule of ours replaces the one that said so, wherever it's written
        if let Some(source) = before.mirror_of.clone().filter(|_| rule.extra("mirror").is_none()) {
            rule.set_extra("mirror", Some(source));
        }

        if !after.enabled {
            return Rule { disabled: true, ..rule };
        }

        // back to normal is written too: on 0.57 and up, a rule without it keeps
        // what hyprland.lua says
        if after.rotation != before.rotation {
            let transform = match after.rotation {
                Rotation::Normal => "0",
                Rotation::Left => "1",
                Rotation::Inverted => "2",
                Rotation::Right => "3",
            };
            rule.set_extra("transform", Some(transform.into()));
        }
        if after.vrr != before.vrr
            && let Some(vrr) = after.vrr
        {
            let value = match vrr {
                Vrr::Never => "0",
                Vrr::Always => "1",
                // go-to-linux's own choice: in games only, never in a video,
                // which it tells apart with window rules
                Vrr::Fullscreen if self.signal() || self.default_vrr() == 3 => "3",
                Vrr::Fullscreen => "2",
            };
            rule.set_extra("vrr", Some(value.into()));
        }
        if after.bit_depth != before.bit_depth
            && let Some(bits) = after.bit_depth
        {
            rule.set_extra("bitdepth", Some(if bits == 10 { "10" } else { "8" }.into()));
        }
        if after.hdr != before.hdr {
            match after.hdr {
                Some(true) => rule.set_extra("cm", Some("hdr".into())),
                Some(false) if rule.is_hdr() => rule.set_extra("cm", Some("srgb".into())),
                _ => {}
            }
        }
        rule
    }

    /// What `changes` make of monitors.conf and of the color profiles, and the
    /// rules that change. `tried`: the rules on screen for a try, kept as they are.
    fn plan(&self, before: &[Output], changes: &[OutputChange], tried: &str) -> CoreResult<Plan> {
        let monitors = self.monitors()?;
        let mut plan =
            Plan { file: self.file()?, colours: self.colours()?, rules: Vec::new(), main: None, reunited: false };
        let described = |name: &str| monitors.iter().find(|m| m.name == name).map_or("", |m| &m.description);

        // Hyprland lines up screens in `auto` after all those with a place:
        // once one has its place written, they all do. One that's turned off
        // finds its own when it comes back
        let places = changes.iter().any(|c| {
            let sized = c.mode.is_some() || c.scale.is_some() || c.rotation.is_some();
            c.position.is_some() || sized || c.enabled == Some(false)
        });
        // our script isn't there yet: monitors.conf may be an old one nobody reads
        let unread = self.lua() && !super::hypr_lua::is_required(&self.config_dir, SCRIPT);
        let tried = MonitorsFile::parse(tried);

        for output in before {
            let change = changes.iter().find(|c| c.name == output.name);
            let after = change.map_or_else(|| output.clone(), |change| change.applied_to(output));
            let description = described(&output.name);
            if self.lua() && change.is_some_and(|change| change.primary == Some(true)) {
                let alone = monitors.iter().filter(|m| m.description == *description).count() == 1;
                let description = if alone { description.to_string() } else { String::new() };
                plan.main = Some(Main { connector: output.name.clone(), description });
            }

            let rule = plan.file.applied(&output.name, description).map(Rule::sane);
            let name = rule.as_ref().map_or(&output.name, |rule| &rule.name).clone();
            // the one it duplicates comes back
            let twin = monitors.iter().find(|m| m.name == output.name).and_then(|m| twin(m, rule.as_ref(), &monitors));
            let again = output.enabled
                && twin.is_some_and(|twin| changes.iter().any(|c| c.name == twin.name && c.enabled == Some(true)));
            plan.reunited |= again;
            let loose = rule.is_none_or(|rule| rule.position.is_empty() || rule.position.starts_with("auto"));
            // one being turned off already is by the time it's kept
            let there = output.enabled && monitors.iter().any(|m| m.name == output.name);
            // a duplicate is only given a place when what it showed goes off
            let freed = output.mirror_of.is_some() && change.is_some_and(|change| change.position.is_some());
            let also = match places && there {
                true if unread && (freed || output.mirror_of.is_none()) => Also::PlaceAndSize,
                true if unread => Also::Size,
                true if freed || loose && output.mirror_of.is_none() => Also::Place,
                _ => Also::Nothing,
            };
            let nothing = OutputChange { name: output.name.clone(), ..Default::default() };
            let asked = change.is_some_and(|change| OutputChange { primary: None, ..change.clone() } != nothing);
            let mut rule = match tried.rule(&name) {
                Some(rule) if !asked => rule,
                _ if asked || again || also != Also::Nothing => {
                    self.rule_for(output, &after, &plan.file, description, also)
                }
                _ => continue,
            };
            // a duplicate again: the place it was given goes, or it would leave a hole
            // the day the other one is unplugged
            if again {
                rule.position = "auto".into();
            }

            // Hyprland drops HDR for a color profile: it waits aside
            if rule.is_hdr() {
                if let Some(icc) = rule.extra("icc").map(str::to_string) {
                    plan.colours.insert(rule.name.clone(), icc);
                    rule.set_extra("icc", None);
                }
            } else if !self.lua()
                && !rule.disabled
                && let Some(icc) = plan.colours.remove(&rule.name)
            {
                rule.set_extra("icc", Some(icc));
            }
            plan.file.set_rule(&rule);
            plan.rules.push(rule);
        }
        Ok(plan)
    }

    fn hyprctl(&self, args: &[&str]) -> CoreResult<()> {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let output = self.exec.run_ok(PROGRAM, &args)?;
        // several orders at once, several answers
        match output.stdout.lines().map(str::trim).find(|answer| !matches!(*answer, "" | "ok")) {
            Some(answer) => Err(CoreError::ToolFailed { program: PROGRAM.into(), detail: answer.to_string() }),
            None => Ok(()),
        }
    }

    /// The screens as the files have them.
    fn reload(&self) -> CoreResult<()> {
        self.hyprctl(&["reload"])
    }

    /// The VCGT curve of a color profile only reaches the GPU gamma table when
    /// the whole screen gets reapplied.
    fn repaint(&self) -> CoreResult<()> {
        let reload = if self.lua() { "hl.dsp.force_renderer_reload()" } else { "forcerendererreload" };
        self.hyprctl(&["dispatch", reload])
    }

    /// Has hyprland.lua load this script of ours. True if it wasn't already the
    /// case.
    fn load(&self, name: &str, script: &str) -> CoreResult<bool> {
        let folder = super::hypr_lua::string(&format!("{}/", self.config_dir.display()));
        let program = super::hypr_lua::string(&crate::paths::cli().to_string_lossy());
        let script = script.replace("@DOSSIER@", &folder).replace("@PROGRAMME@", &program);
        let changed = player_file::write(&self.config_dir.join(name), &script)?;
        let loaded = super::hypr_lua::is_required(&self.config_dir, name);
        super::hypr_lua::ensure_required(&self.config_dir, name)?;
        Ok(changed || !loaded)
    }

    fn load_script(&self) -> CoreResult<bool> {
        self.load(SCRIPT, include_str!("hypr_screens.lua"))
    }

    fn load_main_script(&self) -> CoreResult<bool> {
        self.load(MAIN_SCRIPT, include_str!("hypr_main_screen.lua"))
    }

    /// Writes the main screen down, and has hyprland.lua load what follows it.
    fn write_main(&self, main: &Main) -> CoreResult<()> {
        let text = format!(
            "# Écran principal choisi dans Last1 Panel : les jeux s'y ouvrent.\n# Supprimez ce fichier pour ne plus en avoir.\n{}\n",
            main.line()
        );
        player_file::write(&self.config_dir.join(MAIN), &text)?;
        self.load_main_script().map(drop)
    }

    fn end_try(&self) -> CoreResult<()> {
        match std::fs::remove_file(self.config_dir.join(TRY)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn write(&self, plan: &Plan) -> CoreResult<()> {
        player_file::write(&self.monitors_conf(), &plan.file.text())?;
        self.save_colours(&plan.colours)?;
        if self.lua() {
            self.load_script()?;
        }
        Ok(())
    }
}

/// The screen this one duplicates. Hyprland forgets it as soon as one of the two is
/// off, the rule doesn't.
fn twin<'a>(monitor: &Monitor, rule: Option<&Rule>, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
    let shown = monitors.iter().find(|other| monitor.mirror_of == other.id.to_string());
    shown.or_else(|| {
        let name = rule?.extra("mirror")?;
        // the start of a description is enough, like for the rule itself
        let theirs = |other: &&Monitor| match name.strip_prefix("desc:") {
            Some(start) => !start.trim().is_empty() && other.description.replace(',', "").starts_with(start.trim()),
            None => name == other.name,
        };
        // a rule for every screen says it of the original too: Hyprland leaves that one alone
        monitors.iter().find(theirs).filter(|other| other.name != monitor.name)
    })
}

/// What a rule says about a screen that didn't change (`Hyprland::rule_for`).
#[derive(Clone, Copy, PartialEq)]
enum Also {
    Nothing,
    Place,
    Size,
    PlaceAndSize,
}

/// See `Hyprland::plan`.
struct Plan {
    file: MonitorsFile,
    colours: BTreeMap<String, String>,
    rules: Vec<Rule>,
    main: Option<Main>,
    /// A screen that another one duplicates is turned on: up to 0.56, Hyprland only
    /// puts the two back together when it loads its files.
    reunited: bool,
}

/// Screens that are off keep the place they had (`model::tidy` has the others make
/// room for them), or get one at the end.
fn place_disabled(outputs: &mut [Output], places: &BTreeMap<String, Position>) {
    let end = |output: &Output| (output.position.x + output.logical_size().0, output.position.y);
    let mut last = outputs.iter().filter(|o| o.enabled).map(end).max_by_key(|(x, _)| *x);
    for output in outputs.iter_mut().filter(|o| !o.enabled) {
        output.position = places.get(&output.name).copied().unwrap_or_else(|| {
            let (x, y) = last.unwrap_or_default();
            Position { x, y }
        });
        last = last.into_iter().chain([end(output)]).max_by_key(|(x, _)| *x);
    }
}

impl DisplayBackend for Hyprland {
    fn features(&self) -> Features {
        // up to 0.56 no script of ours can send games there: a main screen would
        // change nothing
        Features { primary: self.lua(), bit_depths: vec![8, 10], live_color: false, read_only: None }
    }

    fn icc_transfer(&self) -> Transfer {
        // Hyprland's main branch has a better table since, whichever release
        // comes next: only those known for the old one
        let release = super::hypr_health::running_release(self.exec.as_ref());
        if release.is_some_and(|release| ([0, 55, 0]..=[0, 57, 2]).contains(&release)) {
            Transfer::SrgbTable
        } else {
            Transfer::Srgb
        }
    }

    fn outputs(&self) -> CoreResult<Vec<Output>> {
        // only shown here: a file that can't be read stops what would write it
        let file = self.file().unwrap_or_default();
        let colours = self.colours().unwrap_or_default();
        let default_vrr = self.default_vrr();
        let monitors = self.monitors()?;
        let mut outputs: Vec<Output> =
            monitors.iter().map(|monitor| self.to_output(monitor, &file, default_vrr, &colours, &monitors)).collect();

        let places = monitors.iter().filter(|monitor| monitor.disabled).filter_map(|monitor| {
            let name = file.applied(&monitor.name, &monitor.description).map_or(monitor.name.clone(), |r| r.name);
            let (x, y) =
                file.saved_rule(&name)?.sane().position.split_once('x').map(|(x, y)| (x.parse(), y.parse()))?;
            Some((monitor.name.clone(), Position { x: x.ok()?, y: y.ok()? }))
        });
        place_disabled(&mut outputs, &places.collect());

        // nobody picked one: the one X11 games take, the first to have come in
        // unless a tool of the player's says otherwise
        let picked = self.main().and_then(|main| Some(main.among(&monitors)?.name.clone()));
        let several = monitors.iter().filter(|m| m.active()).count() > 1;
        let theirs = || {
            let socket = self.x11.as_ref().filter(|_| several)?;
            let name = x11::primary(socket).ok()??;
            monitors.iter().any(|m| m.active() && m.name == name).then_some(name)
        };
        let main = picked.clone().or_else(theirs).or_else(|| Some(monitors.iter().find(|m| m.active())?.name.clone()));
        for output in &mut outputs {
            output.primary = main.as_ref() == Some(&output.name);
            output.primary_by_default = output.primary && picked.is_none();
        }
        Ok(outputs)
    }

    fn normalize_scale(&self, mode: Option<&Mode>, scale: f64) -> f64 {
        mode.map(|m| valid_scale(m.width, m.height, scale)).unwrap_or(scale)
    }

    fn apply(&self, changes: &[OutputChange]) -> CoreResult<()> {
        let before = self.outputs()?;
        self.show(changes, SystemTime::now() + Duration::from_secs(60))?;
        self.keep(&before, changes)?;
        // up to 0.56 a rule waits for the next frame, a reload doesn't: the screens
        // are read again right after
        if self.lua() || changes.is_empty() { Ok(()) } else { self.reload() }
    }

    fn show(&self, changes: &[OutputChange], until: SystemTime) -> CoreResult<()> {
        // one that nobody ended (killed in between) says nothing about this one
        self.end_try()?;
        let plan = self.plan(&self.outputs()?, changes, "")?;
        if self.lua() {
            let until = until.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
            let mut text = format!("# réglage à l'essai jusqu'à {until}\n");
            plan.main.iter().for_each(|main| text.push_str(&format!("{TRY_MAIN}{}\n", main.line())));
            plan.rules.iter().for_each(|rule| text.push_str(&format!("{}\n", rule.line())));
            player_file::write(&self.config_dir.join(TRY), &text)?;
        }
        let shown = match plan.rules.as_slice() {
            // nothing moves on screen
            [] => Ok(()),
            _ if self.lua() => self.load_script().and_then(|_| self.reload()),
            // in one go: one after the other, they'd be on top of each other
            // in between
            rules => {
                let orders: Vec<String> = rules.iter().map(|r| format!("keyword monitor {}", r.arguments())).collect();
                // `;` starts another order there, even in a screen's name or a
                // color profile's path
                if rules.len() > 1 && !orders.iter().any(|order| order.contains([';', '[', ']'])) {
                    self.hyprctl(&["--batch", &orders.join(" ; ")])
                } else {
                    rules.iter().try_for_each(|rule| self.hyprctl(&["keyword", "monitor", &rule.arguments()]))
                }
            }
        };
        // refused halfway: the other screens don't stay changed either
        if shown.is_err() {
            let _ = self.undo(&[]);
        }
        shown?;
        // HDR just went off: the colors that waited are back
        let back = |rule: &Rule| !rule.disabled && !rule.is_hdr() && self.colour_of(rule, &plan.colours).is_some();
        if changes.iter().any(|change| change.hdr == Some(false)) && plan.rules.iter().any(back) {
            self.repaint()?;
        }
        Ok(())
    }

    fn keep(&self, before: &[Output], changes: &[OutputChange]) -> CoreResult<()> {
        let written = self.plan(before, changes, &self.tried()).and_then(|plan| {
            if !plan.rules.is_empty() {
                self.write(&plan)?;
            }
            plan.main.iter().try_for_each(|main| self.write_main(main))?;
            Ok(plan.reunited)
        });
        self.end_try()?;
        // 0.57 and up: from the try to the file, nothing moves on screen
        if self.lua() || *written.as_ref().unwrap_or(&true) {
            self.reload()?;
        }
        self.show_main();
        written.map(drop)
    }

    /// Nothing was written: the files still have the screens as they were.
    fn undo(&self, before: &[Output]) -> CoreResult<()> {
        self.end_try()?;
        self.reload()?;
        let coloured = |o: &Output| {
            o.enabled && o.hdr != Some(true) && o.icc_profile.as_deref().is_some_and(|icc| !icc.is_empty())
        };
        if before.iter().any(coloured) { self.repaint() } else { Ok(()) }
    }

    fn profile(&self, output: &str) -> CoreResult<ProfileState> {
        let monitors = self.monitors()?;
        let description = monitors.iter().find(|m| m.name == output).map_or("", |m| &m.description);
        let file = self.file()?;
        let rule = file.applied(output, description).and_then(|rule| match rule.disabled {
            true => file.saved_rule(&rule.name),
            false => Some(rule),
        });
        let colours = self.colours()?;
        let icc = match rule {
            Some(rule) => self.colour_of(&rule, &colours),
            None => colours.get(output).cloned(),
        };
        Ok(ProfileState { icc, source: None })
    }

    fn set_profile(&self, output: &str, state: &ProfileState) -> CoreResult<()> {
        let current = self.outputs()?;
        let screen = current
            .iter()
            .find(|o| o.name == output)
            .ok_or_else(|| CoreError::message(format!("{output} : {}", t("écran introuvable", "screen not found"))))?;
        let monitors = self.monitors()?;
        let description = monitors.iter().find(|m| m.name == output).map_or("", |m| &m.description);
        let icc = state.icc.clone().filter(|path| !path.is_empty());

        let (mut file, mut colours) = (self.file()?, self.colours()?);
        let mut rule = self.rule_for(screen, screen, &file, description, Also::Nothing);
        // aside on 0.57 and up, and as long as HDR (or a screen that's off)
        // can't have it
        let aside = self.lua() || rule.is_hdr() || !screen.enabled;
        match icc.clone().filter(|_| aside) {
            Some(icc) => colours.insert(rule.name.clone(), icc),
            None => colours.remove(&rule.name),
        };
        rule.set_extra("icc", icc.filter(|_| !aside));
        // a screen that follows the rule of every screen goes on doing so, the
        // profile alone doesn't need one of its own
        if !aside || file.rule(&rule.name).is_some() || file.applied(output, description).is_none() {
            file.set_rule(&rule);
        }

        if !aside {
            self.hyprctl(&["keyword", "monitor", &rule.arguments()])?;
        }
        self.write(&Plan { file, colours, rules: Vec::new(), main: None, reunited: false })?;
        if self.lua() {
            self.reload()?;
        }
        if screen.enabled && !rule.is_hdr() { self.repaint() } else { Ok(()) }
    }

    fn repair(&self) -> CoreResult<()> {
        // left by a window killed in between: nobody is trying anything now
        self.end_try()?;
        let mut file = self.file()?;
        let mut colours = self.colours()?;
        let mut changed = file.repair(self.default_vrr() == 3, &mut colours);
        if changed {
            self.write(&Plan {
                file: file.clone(),
                colours: colours.clone(),
                rules: Vec::new(),
                main: None,
                reunited: false,
            })?;
        }
        if !self.lua() {
            return Ok(());
        }

        // the script takes the place of the copy of monitors.conf an older
        // version of ours froze there, and brings colors set before 0.57
        let coloured = !colours.is_empty() || file.rules().iter().any(|rule| rule.extra("icc").is_some());
        if coloured || self.config_dir.join(SCRIPT).exists() {
            changed |= self.load_script()?;
        }
        if self.main().is_some() {
            changed |= self.load_main_script()?;
        }
        if changed {
            self.reload()?;
            if coloured {
                self.repaint()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output as Out};
    use std::fs;

    const MONITORS: &str = include_str!("../../tests/fixtures/hyprctl-monitors.json");

    fn setup(conf: Option<&str>) -> (tempfile::TempDir, Arc<FakeExec>, Hyprland) {
        setup_with(conf, MONITORS, 2)
    }

    /// Signal desktop on 0.57 (Lua), misc:vrr as go-to-linux sets it.
    fn setup_lua(conf: Option<&str>) -> (tempfile::TempDir, Arc<FakeExec>, Hyprland) {
        let setup = setup_with(conf, MONITORS, 3);
        fs::write(setup.0.path().join("hyprland.lua"), "dofile(\"signal.lua\")\n").unwrap();
        fs::write(setup.0.path().join("gtl-machine.conf"), "").unwrap();
        setup
    }

    fn setup_with(conf: Option<&str>, monitors: &str, vrr: u32) -> (tempfile::TempDir, Arc<FakeExec>, Hyprland) {
        let dir = tempfile::tempdir().unwrap();
        if let Some(conf) = conf {
            fs::write(dir.path().join("monitors.conf"), conf).unwrap();
        }
        let fake = Arc::new(
            FakeExec::new()
                .on_args(
                    PROGRAM,
                    &["-j", "monitors", "all"],
                    Out { status: 0, stdout: monitors.into(), stderr: String::new() },
                )
                .on_args(
                    PROGRAM,
                    &["-j", "getoption", "misc:vrr"],
                    Out {
                        status: 0,
                        stdout: format!(r#"{{"option":"misc:vrr","int":{vrr},"set":true}}"#),
                        stderr: String::new(),
                    },
                )
                .on(PROGRAM, "ok"),
        );
        let hypr = Hyprland::new(fake.clone(), PathBuf::from("/nonexistent"), dir.path().to_path_buf());
        (dir, fake, hypr)
    }

    fn conf(dir: &tempfile::TempDir) -> String {
        fs::read_to_string(dir.path().join("monitors.conf")).unwrap_or_default()
    }

    /// Commands sent, the questions aside.
    fn orders(fake: &FakeExec) -> Vec<String> {
        fake.calls().into_iter().map(|(_, args)| args.join(" ")).filter(|line| !line.starts_with("-j ")).collect()
    }

    /// What Hyprland 0.57 is told when it loads our script, one line per
    /// `hl.monitor`. `None` without a Lua to run it.
    fn loaded(dir: &tempfile::TempDir) -> Option<Vec<String>> {
        let script = dir.path().join(SCRIPT);
        let stub = r#"hl = { monitor = function(rule)
                local keys = {}
                for key in pairs(rule) do keys[#keys + 1] = key end
                table.sort(keys)
                for i, key in ipairs(keys) do keys[i] = key .. "=" .. tostring(rule[key]) end
                print(table.concat(keys, " "))
            end }"#;
        let test = dir.path().join("test.lua");
        fs::write(&test, format!("{stub}\ndofile({})\n", super::super::hypr_lua::string(&script.to_string_lossy())))
            .unwrap();
        let run = ["lua", "lua5.4", "lua5.5"].iter().find_map(|lua| {
            std::process::Command::new(lua).env("LAST1_PANEL_SYS", dir.path().join("sys")).arg(&test).output().ok()
        })?;
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        Some(String::from_utf8(run.stdout).unwrap().lines().map(str::to_string).collect())
    }

    /// A monitor as hyprctl tells it.
    fn monitor(
        name: &str,
        description: &str,
        size: (u32, u32, f64),
        at: (i32, i32),
        scale: f64,
        transform: u32,
    ) -> String {
        format!(
            r#"{{"name":"{name}","description":"{description}","model":"{name}","width":{},"height":{},"refreshRate":{},
                "x":{},"y":{},"scale":{scale},"transform":{transform},"disabled":false,"mirrorOf":"none",
                "availableModes":["{}x{}@{}Hz"]}}"#,
            size.0, size.1, size.2, at.0, at.1, size.0, size.1, size.2
        )
    }

    const DELL: &str = "Dell Inc. DELL P2422H 5F8K2M3";
    const P27: &str = "Xiaomi Corporation P2710S 1070P2700";

    /// The desktop of the one who asked for it: DELL upright on the left, the
    /// 240 Hz one on the right.
    fn dell_and_p27(scale: f64) -> String {
        let p27 = monitor("DP-2", P27, (2560, 1440, 240.0), (1080, 0), scale, 0);
        format!("[{},{p27}]", monitor("DP-1", DELL, (1920, 1080, 60.0), (0, 0), 1.0, 1))
    }

    /// The same settings, with these screens now.
    fn with(dir: &tempfile::TempDir, monitors: &str) -> (Arc<FakeExec>, Hyprland) {
        let (_, fake, _) = setup_with(None, monitors, 3);
        (fake.clone(), Hyprland::new(fake, PathBuf::from("/nonexistent"), dir.path().to_path_buf()))
    }

    fn to(name: &str, x: i32, y: i32) -> OutputChange {
        OutputChange { name: name.into(), position: Some(Position { x, y }), ..Default::default() }
    }

    fn main(name: &str) -> OutputChange {
        OutputChange { name: name.into(), primary: Some(true), ..Default::default() }
    }

    fn mains(outputs: &[Output]) -> Vec<(&str, bool)> {
        outputs.iter().filter(|o| o.primary).map(|o| (o.name.as_str(), o.primary_by_default)).collect()
    }

    /// What our main screen script does in Hyprland 0.57 with these screens
    /// ("name description"), then `steps`, those before "LOAD" ahead of it
    /// (`then_load`: what the player's files load after it).
    /// `None` without a Lua to run it.
    fn session(dir: &tempfile::TempDir, screens: &[(&str, &str)], steps: &str) -> Option<Vec<String>> {
        let quoted = super::super::hypr_lua::string;
        let screens: Vec<String> =
            screens.iter().map(|(n, d)| format!("{{ name = {}, description = {} }}", quoted(n), quoted(d))).collect();
        let test = dir.path().join("test.lua");
        let (ahead, steps) = steps.split_once("LOAD").unwrap_or(("", steps));
        fs::write(
            &test,
            format!(
                "{}\nscreens = {{ {} }}\n{ahead}\ndofile({})\nif then_load then then_load() end run()\n{steps}\n",
                include_str!("../../tests/fixtures/hyprland-stub.lua"),
                screens.join(", "),
                quoted(&dir.path().join(MAIN_SCRIPT).to_string_lossy())
            ),
        )
        .unwrap();
        let run = ["lua", "lua5.4", "lua5.5"]
            .iter()
            .find_map(|lua| std::process::Command::new(lua).arg(&test).output().ok())?;
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        Some(String::from_utf8(run.stdout).unwrap().lines().map(str::to_string).collect())
    }

    const GTL_AUTO_FILE: &str = "# gtl:auto\n# Écrans réglés par go-to-linux à chaque connexion (définition native, fréquence\n# maximale). Pour garder vos propres réglages : nwg-displays, ou supprimez la 1re ligne.\nmonitor = DP-1, 2560x1440@165.0, auto, auto\nmonitor = HDMI-A-1, 3840x2160@143.99, auto, auto\n";

    #[test]
    fn rules_round_trip() {
        let rule = Rule::parse("monitor = DP-1, 2560x1440@165, 0x0, 1, bitdepth, 10, vrr, 2 # comment").unwrap();
        assert_eq!(rule.name, "DP-1");
        assert_eq!(rule.mode, "2560x1440@165");
        assert_eq!(rule.extra("bitdepth"), Some("10"));
        assert_eq!(rule.extra("vrr"), Some("2"));
        assert_eq!(rule.line(), "monitor = DP-1, 2560x1440@165, 0x0, 1, bitdepth, 10, vrr, 2");
        assert!(Rule::parse("monitor=HDMI-A-1,disable").unwrap().disabled);
        assert!(Rule::parse("monitor = DP-1, addreserved, 10, 0, 0, 0").is_none());
        assert!(Rule::parse("monitor = DP-1, transform, 1").is_none());
        assert!(Rule::parse("source = ~/.config/hypr/monitors.conf").is_none());
        assert_eq!(Rule::parse("monitor = , preferred, auto, auto").unwrap().name, "");
    }

    #[test]
    fn reads_monitors_with_their_rules() {
        let conf = "monitor = HDMI-A-1, 3840x2160@60, 2560x0, 1.5, cm, hdr, vrr, 1\n";
        let (_dir, _fake, hypr) = setup(Some(conf));
        let outputs = hypr.outputs().unwrap();
        assert_eq!(outputs.len(), 2);
        let dp = &outputs[0];
        assert_eq!(dp.name, "DP-1");
        assert_eq!(dp.label, "Q27G2G3R3B");
        assert_eq!(dp.current_mode, Some(Mode::new(2560, 1440, 165.0)));
        assert_eq!(dp.modes.len(), 4);
        assert_eq!(dp.vrr, Some(Vrr::Fullscreen), "misc:vrr = 2 with no rule");
        assert_eq!(dp.bit_depth, Some(8));
        assert_eq!(dp.hdr, None, "no HDR EDID");
        let tv = &outputs[1];
        assert_eq!(tv.current_mode, Some(Mode::new(3840, 2160, 60.0)), "59.997 Hz shown as 60.00Hz");
        assert_eq!(tv.vrr, Some(Vrr::Always));
        assert_eq!(tv.bit_depth, Some(10), "format XRGB2101010");
        assert_eq!(tv.scale, 1.5);
    }

    #[test]
    fn first_change_replaces_the_gtl_auto_header() {
        let (dir, fake, hypr) = setup(Some(GTL_AUTO_FILE));
        let change = OutputChange {
            name: "DP-1".into(),
            mode: Some(Mode::new(2560, 1440, 143.91)),
            vrr: Some(Vrr::Fullscreen),
            bit_depth: Some(10),
            ..Default::default()
        };
        hypr.apply(&[change]).unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(!text.starts_with(GTL_AUTO), "go-to-linux stops resetting it");
        assert!(text.starts_with(HEADER[0]));
        // VRR already "fullscreen" (misc:vrr), nothing to write
        assert!(text.contains("monitor = DP-1, 2560x1440@143.91, 0x0, 1, bitdepth, 10\n"), "{text}");
        // in `auto`, the other one would jump past every screen with a place
        assert!(text.contains("monitor = HDMI-A-1, 3840x2160@143.99, 2560x0, auto\n"), "other screens stay put");
        assert_eq!(text.matches("monitor =").count(), 2);
        assert_eq!(
            orders(&fake),
            [
                "--batch keyword monitor DP-1, 2560x1440@143.91, 0x0, 1, bitdepth, 10 ; keyword monitor HDMI-A-1, 3840x2160@143.99, 2560x0, auto",
                "reload"
            ]
        );
    }

    #[test]
    fn two_screens_trade_places_in_one_go() {
        let auto = "# gtl:auto\n# a\n# b\nmonitor = DP-1, 1920x1080@60, auto, auto, transform, 1\nmonitor = DP-2, 2560x1440@240, auto, auto\n";
        for (scale, dell_at) in [(1.0, 2560), (1.25, 2048)] {
            let scale_text = format_number(scale, 4);
            let written = format!(
                "monitor = DP-1, 1920x1080@60, {dell_at}x0, 1, transform, 1\nmonitor = DP-2, 2560x1440@240, 0x0, {scale_text}\n"
            );
            let swap = [to("DP-1", dell_at, 0), to("DP-2", 0, 0)];

            // both at once: one after the other, they'd be on top of each other
            let (dir, fake, hypr) = setup_with(Some(auto), &dell_and_p27(scale), 3);
            hypr.apply(&swap).unwrap();
            assert_eq!(conf(&dir), format!("{}\n{written}", HEADER.join("\n")));
            assert_eq!(
                orders(&fake),
                [
                    format!(
                        "--batch keyword monitor DP-1, 1920x1080@60, {dell_at}x0, 1, transform, 1 ; keyword monitor DP-2, 2560x1440@240, 0x0, {scale_text}"
                    ),
                    "reload".into()
                ]
            );

            // 0.57 and up
            let (dir, _fake, _) = setup_lua(Some(auto));
            with(&dir, &dell_and_p27(scale)).1.apply(&swap).unwrap();
            assert_eq!(conf(&dir), format!("{}\n{written}", HEADER.join("\n")));
            if let Some(loaded) = loaded(&dir) {
                assert_eq!(
                    loaded,
                    [
                        format!(
                            "disabled=false mode=1920x1080@60 output=DP-1 position={dell_at}x0 scale=1 transform=1"
                        ),
                        format!("disabled=false mode=2560x1440@240 output=DP-2 position=0x0 scale={scale_text}"),
                    ]
                );
            }
        }
    }

    #[test]
    fn a_place_is_written_for_every_screen_or_none() {
        // only the right one changes: the left one, in `auto`, would jump past it
        let auto = "monitor = , preferred, auto, auto\n";
        let slower =
            OutputChange { name: "DP-2".into(), mode: Some(Mode::new(2560, 1440, 120.0)), ..Default::default() };
        let (dir, _fake, hypr) = setup_with(Some(auto), &dell_and_p27(1.0), 2);
        hypr.apply(&[slower]).unwrap();
        assert_eq!(
            conf(&dir),
            format!("{auto}monitor = DP-1, preferred, 0x0, auto\nmonitor = DP-2, 2560x1440@120, 1080x0, 1\n")
        );
        // nothing about places: they stay in `auto`
        let vrr = OutputChange { name: "DP-2".into(), vrr: Some(Vrr::Never), ..Default::default() };
        let (dir, _fake, hypr) = setup_with(Some(auto), &dell_and_p27(1.0), 2);
        hypr.apply(&[vrr]).unwrap();
        assert_eq!(conf(&dir), format!("{auto}monitor = DP-2, preferred, auto, auto, vrr, 0\n"));

        // a monitors.conf left from before 0.57 that nothing reads: our script
        // will, so every screen is written the way it is now
        let old = "monitor = DP-1, 1280x720@60, 0x0, 2\nmonitor = DP-2, 640x480@60, 640x0, 1\n";
        let (dir, _fake, _) = setup_lua(Some(old));
        let (_, hypr) = with(&dir, &dell_and_p27(1.0));
        hypr.apply(&[to("DP-1", 0, 480)]).unwrap();
        assert_eq!(conf(&dir), "monitor = DP-1, 1920x1080@60, 0x480, 1\nmonitor = DP-2, 2560x1440@240, 1080x0, 1\n");
    }

    fn panel(dir: &tempfile::TempDir, hypr: Hyprland) -> crate::panel::Panel {
        crate::panel::Panel::with(
            hypr.exec.clone(),
            crate::system::desktop::Desktop::Hyprland,
            crate::system::gpu::SysPaths { sys: dir.path().join("sys"), pci_ids: vec![] },
            dir.path().join("settings.json"),
            dir.path().join("icc"),
            Some(Box::new(hypr)),
        )
    }

    /// Windows + P: DP-2 shows what DP-1 does, Hyprland puts it at the same place.
    #[test]
    fn a_duplicated_screen_stays_one() {
        let screens = format!(
            "[{},{},{}]",
            monitor("DP-1", DELL, (1920, 1080, 60.0), (0, 0), 1.0, 0).replacen('{', "{\"id\":0,", 1),
            monitor("DP-2", P27, (2560, 1440, 240.0), (0, 0), 1.0, 0)
                .replacen('{', "{\"id\":1,", 1)
                .replace("\"mirrorOf\":\"none\"", "\"mirrorOf\":\"0\""),
            monitor("DP-3", "Third 1", (1920, 1080, 60.0), (1920, 0), 1.0, 0).replacen('{', "{\"id\":2,", 1),
        );
        let one = "monitor = DP-1, 1920x1080@60, 0x0, 1\n";
        let two = "monitor = DP-2, 2560x1440@240, auto, 1, mirror, DP-1\n";
        let three = "monitor = DP-3, 1920x1080@60, 1920x0, 1\n";
        let mine = format!("{one}{two}{three}");
        let sized = |name: &str| OutputChange { name: name.into(), scale: Some(1.25), ..Default::default() };
        let turned = OutputChange { name: "DP-1".into(), rotation: Some(Rotation::Left), ..Default::default() };
        let off = OutputChange { name: "DP-2".into(), enabled: Some(false), ..Default::default() };
        // the window sends the place of every screen that's on
        let dragged = [to("DP-1", 1920, 0), to("DP-2", 1920, 0), to("DP-3", 0, 0)];
        let turned_one = one.replace("0x0, 1", "0x0, 1, transform, 1");
        for (changes, written) in [
            (
                vec![sized("DP-1")],
                format!("{}{two}{}", one.replace("0x0, 1", "0x0, 1.25"), three.replace("1920x0", "1536x0")),
            ),
            (vec![sized("DP-2")], mine.replace("auto, 1,", "auto, 1.25,")),
            (vec![turned], format!("{turned_one}{two}{}", three.replace("1920x0", "1080x0"))),
            (dragged.to_vec(), format!("{}{two}{}", one.replace("0x0", "1920x0"), three.replace("1920x0", "0x0"))),
            (vec![off], mine.replace(two, "# gardé pour la remettre : monitor = DP-2")),
        ] {
            for lua in [false, true] {
                let (dir, _fake, _) = if lua { setup_lua(Some(&mine)) } else { setup(Some(&mine)) };
                let (_, hypr) = with(&dir, &screens);
                if lua {
                    hypr.load_script().unwrap();
                }
                let before = hypr.outputs().unwrap();
                assert_eq!(
                    before.iter().map(|o| o.mirror_of.as_deref()).collect::<Vec<_>>(),
                    [None, Some("DP-1"), None]
                );
                let panel = panel(&dir, hypr);
                if panel.try_outputs(&changes, crate::screen_trial::Owner::this_process()).unwrap() {
                    panel.answer_outputs(true).unwrap();
                }
                if changes[0].enabled == Some(false) {
                    assert!(conf(&dir).contains("mirror, DP-1") && conf(&dir).contains(three), "{}", conf(&dir));
                } else {
                    assert_eq!(conf(&dir), written, "{changes:?}");
                }
            }
        }
        // its place isn't even asked for, wherever the window puts it
        let (dir, _fake, _) = setup_lua(Some(&mine));
        let (_, hypr) = with(&dir, &screens);
        let before = hypr.outputs().unwrap();
        let asked = [to("DP-1", 1920, 0), to("DP-2", 3840, 0), to("DP-3", 0, 0)];
        let changes = panel(&dir, hypr).whole_change(&before, &asked).unwrap();
        assert_eq!(changes, [to("DP-1", 1920, 0), to("DP-3", 0, 0)]);
        // the main screen is the one it shows
        let (dir, _fake, _) = setup_lua(Some(&mine));
        let (_, hypr) = with(&dir, &screens);
        panel(&dir, hypr).try_outputs(&[main("DP-2")], crate::screen_trial::Owner::this_process()).unwrap();
        assert!(fs::read_to_string(dir.path().join(MAIN)).unwrap().ends_with(&format!("\nDP-1 = {DELL}\n")));
        // said somewhere else than in monitors.conf: our rule says it too
        let (dir, _fake, _) = setup_lua(None);
        let (_, hypr) = with(&dir, &screens);
        hypr.apply(&[sized("DP-2")]).unwrap();
        assert!(conf(&dir).contains("monitor = DP-2, 2560x1440@240, 0x0, 1.25, mirror, DP-1\n"), "{}", conf(&dir));
    }

    /// Name, description, mode and place of each screen Hyprland has with this
    /// monitors.conf, and the one it duplicates: rules with a place first, `auto`
    /// ones at the end, a duplicate where the other one is as long as it's on.
    fn hyprland(conf: &str, screens: &[(&str, (u32, u32), f64)], last: &[Output]) -> String {
        let file = MonitorsFile::parse(conf);
        let described = |name: &str| format!("{name} SERIE");
        let rule = |name: &str| file.applied(name, &described(name));
        let on = |name: &str| rule(name).is_none_or(|rule| !rule.disabled);
        let source = |name: &str| {
            let of = rule(name)?.extra("mirror")?.to_string();
            let is = |other: &str| match of.strip_prefix("desc:") {
                Some(start) => described(other).starts_with(start.trim()),
                None => other == of,
            };
            // never itself
            screens.iter().position(|screen| is(screen.0) && on(screen.0)).filter(|at| screens[*at].0 != name)
        };
        let scale = |name: &str, own: f64| rule(name).and_then(|rule| rule.scale.parse().ok()).unwrap_or(own);
        let mut at: BTreeMap<&str, (i32, i32)> = BTreeMap::new();
        let mut end = 0;
        for auto in [false, true] {
            for (name, size, own) in screens.iter().filter(|(name, ..)| on(name) && source(name).is_none()) {
                let place = rule(name).map(|rule| rule.position).unwrap_or_else(|| "auto".into());
                let place = place.split_once('x').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                if place.is_none() == auto {
                    let place = place.unwrap_or((end, 0));
                    at.insert(name, place);
                    end = end.max(place.0 + (f64::from(size.0) / scale(name, *own)) as i32);
                }
            }
        }
        let all: Vec<String> = screens
            .iter()
            .enumerate()
            .map(|(id, (name, size, own))| {
                let twin = source(name).filter(|_| on(name));
                let old =
                    last.iter().find(|output| output.name == *name).map_or((0, 0), |o| (o.position.x, o.position.y));
                let place = twin.map_or_else(|| at.get(name), |of| at.get(screens[of].0)).copied().unwrap_or(old);
                monitor(name, &described(name), (size.0, size.1, 60.0), place, scale(name, *own), 0)
                    .replacen('{', &format!("{{\"id\":{id},"), 1)
                    .replace("\"disabled\":false", &format!("\"disabled\":{}", !on(name)))
                    .replace(
                        "\"mirrorOf\":\"none\"",
                        &twin.map_or("\"mirrorOf\":\"none\"".into(), |of| format!("\"mirrorOf\":\"{of}\"")),
                    )
            })
            .collect();
        format!("[{}]", all.join(","))
    }

    /// The desktop is in one piece, nothing on top of anything else.
    fn in_one_piece(outputs: &[Output]) -> bool {
        let boxes: Vec<[i32; 4]> = outputs
            .iter()
            .map(|o| (o.position.x, o.position.y, o.logical_size()))
            .map(|(x, y, (w, h))| [x, y, x + w, y + h])
            .collect();
        let common =
            |a: &[i32; 4], b: &[i32; 4]| [0, 1].map(|axis| a[axis + 2].min(b[axis + 2]) - a[axis].max(b[axis]));
        let mut reached = vec![0];
        for turn in 0..boxes.len() {
            let Some(&from) = reached.get(turn) else { return false };
            for to in 0..boxes.len() {
                let [x, y] = common(&boxes[from], &boxes[to]);
                if to != from && x > 0 && y > 0 {
                    return false;
                }
                if !reached.contains(&to) && (x == 0 && y > 0 || y == 0 && x > 0) {
                    reached.push(to);
                }
            }
        }
        true
    }

    /// Changes kept one after the other from this monitors.conf: what's on after
    /// each, without the duplicates, and what monitors.conf says at the end.
    fn after_each(
        lua: bool,
        start: &str,
        screens: &[(&str, (u32, u32), f64)],
        changes: &[OutputChange],
    ) -> (Vec<Vec<Output>>, String) {
        let (dir, _fake, _) = if lua { setup_lua(Some(start)) } else { setup(Some(start)) };
        let mut last = Vec::new();
        let mut seen = Vec::new();
        for change in std::iter::once(None).chain(changes.iter().map(Some)) {
            let (_, hypr) = with(&dir, &hyprland(&conf(&dir), screens, &last));
            if lua {
                hypr.load_script().unwrap();
            }
            if let Some(change) = change {
                let panel = panel(&dir, hypr);
                if panel.try_outputs(std::slice::from_ref(change), crate::screen_trial::Owner::this_process()).unwrap()
                {
                    panel.answer_outputs(true).unwrap();
                }
            }
            let now = hyprland(&conf(&dir), screens, &last);
            last = with(&dir, &now).1.outputs().unwrap();
            let doubles: Vec<serde_json::Value> = serde_json::from_str(&now).unwrap();
            let own =
                |o: &&Output| o.enabled && doubles.iter().any(|m| m["name"] == *o.name && m["mirrorOf"] == "none");
            seen.push(last.iter().filter(own).cloned().collect());
        }
        (seen, conf(&dir))
    }

    fn turned(name: &str, on: bool) -> OutputChange {
        OutputChange { name: name.into(), enabled: Some(on), ..Default::default() }
    }

    fn where_they_are(outputs: &[Output]) -> Vec<(&str, i32, i32)> {
        outputs.iter().map(|o| (o.name.as_str(), o.position.x, o.position.y)).collect()
    }

    /// The TV shows what DP-1 does: DP-1 off, then back on.
    #[test]
    fn a_duplicated_screen_turned_off_then_on_leaves_no_hole() {
        let screens = [("DP-1", (2560, 1440), 1.0), ("DP-2", (1920, 1080), 1.0), ("HDMI-A-1", (3840, 2160), 2.0)];
        for (one, two) in [(0, 2560), (1920, 0)] {
            for (tv, of) in [
                ("auto", "DP-1"),
                ("0x0", "DP-1"),
                ("4480x0", "DP-1"),
                (&format!("{}x0", one.max(two)), "DP-1"),
                ("auto", "desc:DP-1 SER"),
                ("auto", "desc: DP-1 SERIE"),
            ] {
                let start = format!(
                    "monitor = DP-1, 2560x1440@60, {one}x0, 1\nmonitor = DP-2, 1920x1080@60, {two}x0, 1\n\
                     monitor = HDMI-A-1, 3840x2160@60, {tv}, 2, mirror, {of}\n"
                );
                for lua in [false, true] {
                    let steps = [turned("DP-1", false), turned("DP-1", true)];
                    let (seen, conf) = after_each(lua, &start, &screens, &steps);
                    let places: Vec<_> = seen.iter().map(|outputs| where_they_are(outputs)).collect();
                    let tv_at = if one == 0 { 0 } else { 1920 };
                    assert_eq!(
                        places[1],
                        [("DP-2", if one == 0 { 1920 } else { 0 }, 0), ("HDMI-A-1", tv_at, 0)],
                        "{conf}"
                    );
                    assert_eq!(places[2], places[0], "{conf}");
                    assert!(conf.contains(&format!(", auto, 2, mirror, {of}")), "{conf}");
                }
            }
        }
    }

    /// "Any other screen shows what DP-1 does", which goes for DP-1 as well.
    #[test]
    fn a_rule_to_duplicate_for_every_screen_leaves_the_original_in_its_place() {
        let screens = [("DP-1", (2560, 1440), 1.0), ("DP-2", (1920, 1080), 1.0)];
        let scaled = |scale: f64| OutputChange { name: "DP-2".into(), scale: Some(scale), ..Default::default() };
        for (dp2, steps) in [
            ("auto, 1", vec![to("DP-2", -1920, 0), to("DP-2", 2560, 0), to("DP-2", 0, 1440)]),
            ("0x0, 1.25", vec![scaled(1.0), scaled(1.5)]),
        ] {
            let start =
                format!("monitor = DP-2, 1920x1080@60, {dp2}\nmonitor = , 2560x1440@60, auto, 1, mirror, DP-1\n");
            for lua in [false, true] {
                let (seen, conf) = after_each(lua, &start, &screens, &steps);
                for (step, outputs) in seen.iter().enumerate() {
                    let places = where_they_are(outputs);
                    assert!(places.len() == 2 && in_one_piece(outputs), "{dp2}, step {step}: {places:?}\n{conf}");
                }
            }
        }
    }

    /// The same, with something else done in between, or more screens.
    #[test]
    fn a_duplicated_screen_comes_back_whatever_was_done_since() {
        let two = [("DP-1", (2560, 1440), 1.0), ("DP-2", (1920, 1080), 1.0), ("HDMI-A-1", (3840, 2160), 2.0)];
        let four = [two[0], two[1], two[2], ("DP-3", (1280, 1024), 1.0)];
        let row = "monitor = DP-1, 2560x1440@60, 1280x0, 1\nmonitor = DP-2, 1920x1080@60, 3840x0, 1\n\
                   monitor = DP-3, 1280x1024@60, 0x0, 1\nmonitor = HDMI-A-1, 3840x2160@60, auto, 2, mirror, DP-1\n";
        let pair = "monitor = DP-1, 2560x1440@60, 0x0, 1\nmonitor = DP-2, 1920x1080@60, 2560x0, 1\n\
                    monitor = HDMI-A-1, 3840x2160@60, 4480x0, 2, mirror, DP-1\n";
        let pile = pair.replace("2560x0, 1", "0x1440, 1");
        let twins = row.replace("DP-3, 1280x1024@60, 0x0, 1", "DP-3, 1280x1024@60, auto, 1, mirror, DP-1");
        let twins = twins.replace("1280x0", "0x0").replace("3840x0", "2560x0");
        let bigger = OutputChange { name: "HDMI-A-1".into(), scale: Some(1.5), ..Default::default() };
        let (off, on) = (turned("DP-1", false), turned("DP-1", true));
        for (what, start, screens, steps, same) in [
            ("in the middle", row, &four[..], vec![off.clone(), on.clone()], true),
            ("one above the other", &pile, &two[..], vec![off.clone(), on.clone()], true),
            ("two duplicates", &twins, &four[..], vec![off.clone(), on.clone()], true),
            (
                "the duplicate too",
                pair,
                &two[..],
                vec![off.clone(), turned("HDMI-A-1", false), turned("HDMI-A-1", true), on.clone()],
                false,
            ),
            (
                "the duplicate first",
                pair,
                &two[..],
                vec![turned("HDMI-A-1", false), off.clone(), turned("HDMI-A-1", true), on.clone()],
                false,
            ),
            (
                "the other one too",
                pair,
                &two[..],
                vec![off.clone(), turned("DP-2", false), on.clone(), turned("DP-2", true)],
                false,
            ),
            ("the other one moved", pair, &two[..], vec![off.clone(), to("DP-2", 0, 0), on.clone()], false),
            ("the duplicate resized", pair, &two[..], vec![off.clone(), bigger, on.clone()], false),
        ] {
            for lua in [false, true] {
                let (seen, conf) = after_each(lua, start, screens, &steps);
                for (step, outputs) in seen.iter().enumerate() {
                    assert!(in_one_piece(outputs), "{what}, step {step}: {:?}\n{conf}", where_they_are(outputs));
                }
                if same {
                    assert_eq!(where_they_are(&seen[seen.len() - 1]), where_they_are(&seen[0]), "{what}\n{conf}");
                }
                assert!(conf.contains("mirror, DP-1"), "{what}\n{conf}");
            }
        }
        // up to 0.56 as well, Hyprland puts the two back together when it loads its files
        let (_, off) = after_each(false, pair, &two, &[off]);
        let (dir, _fake, _) = setup(Some(&off));
        let (fake, hypr) = with(&dir, &hyprland(&off, &two, &[]));
        let panel = self::panel(&dir, hypr);
        assert!(panel.try_outputs(&[on], crate::screen_trial::Owner::this_process()).unwrap());
        panel.answer_outputs(true).unwrap();
        assert_eq!(orders(&fake).last().unwrap(), "reload");
    }

    #[test]
    fn a_try_nobody_ended_says_nothing_later() {
        let mine = "monitor = DP-1, 1920x1080@60, 0x0, 1, transform, 1\nmonitor = DP-2, 2560x1440@240, 1080x0, 1\n";
        let slow = OutputChange { name: "DP-2".into(), mode: Some(Mode::new(2560, 1440, 120.0)), ..Default::default() };
        let vrr = OutputChange { name: "DP-1".into(), vrr: Some(Vrr::Always), ..Default::default() };
        for later in [60, -1] {
            // the window is killed between the try and the answer
            let (dir, _fake, _) = setup_lua(Some(mine));
            let (_, hypr) = with(&dir, &dell_and_p27(1.0));
            hypr.load_script().unwrap();
            let until = SystemTime::now() + Duration::from_secs(100) - Duration::from_secs((100 - later) as u64);
            hypr.show(std::slice::from_ref(&slow), until).unwrap();
            hypr.apply(std::slice::from_ref(&vrr)).unwrap();
            assert!(conf(&dir).contains("DP-1, 1920x1080@60, 0x0, 1, transform, 1, vrr, 1\n"), "{}", conf(&dir));
            assert!(conf(&dir).contains("DP-2, 2560x1440@240, 1080x0, 1\n"), "{}", conf(&dir));
            // its time is up: not kept either
            hypr.show(std::slice::from_ref(&slow), SystemTime::now() - Duration::from_secs(1)).unwrap();
            hypr.keep(&hypr.outputs().unwrap(), &[]).unwrap();
            assert!(!conf(&dir).contains("@120"), "{}", conf(&dir));
            // the next login clears it
            hypr.show(std::slice::from_ref(&slow), until).unwrap();
            hypr.repair().unwrap();
            assert!(!dir.path().join(TRY).exists());
        }
    }

    #[test]
    fn a_semicolon_in_a_rule_is_not_an_order() {
        for odd in ["/home/a/p;exec kill.icc", "/home/a/[p].icc"] {
            let mine =
                format!("monitor = DP-1, 1920x1080@60, 0x0, 1, icc, {odd}\nmonitor = DP-2, 2560x1440@240, 1920x0, 1\n");
            let (dir, fake, hypr) = setup_with(Some(&mine), &dell_and_p27(1.0), 2);
            hypr.apply(&[to("DP-1", 2560, 0), to("DP-2", 0, 0)]).unwrap();
            assert_eq!(
                orders(&fake),
                [
                    format!("keyword monitor DP-1, 1920x1080@60, 2560x0, 1, icc, {odd}"),
                    "keyword monitor DP-2, 2560x1440@240, 0x0, 1".into(),
                    "reload".into()
                ]
            );
            assert!(conf(&dir).contains(odd));
        }
    }

    #[test]
    fn nobody_picked_a_main_screen_nothing_changes() {
        for (dir, fake, hypr) in [setup(None), setup_lua(None)] {
            // Hyprland has none: the first to have come in stands for it
            let outputs = hypr.outputs().unwrap();
            assert_eq!(mains(&outputs), [("DP-1", true)]);
            assert!(outputs.iter().all(|o| !o.is_main()));
            hypr.repair().unwrap();
            hypr.apply(&[]).unwrap();
            assert_eq!(hypr.main_screen(), None);
            assert!(!Hyprland::main_screen_picked(dir.path()));
            let ours = fs::read_dir(dir.path()).unwrap().flatten().map(|f| f.file_name().into_string().unwrap());
            assert_eq!(ours.filter(|name| name.starts_with("last1-panel") || name == "monitors.conf").count(), 0);
            assert!(orders(&fake).iter().all(|order| order == "reload"));
        }
        // a tool of the player's says which one X11 games take
        let (dir, _fake, hypr) = setup(None);
        let (socket, screens) = x11::tests::xwayland(dir.path(), &["DP-1", "HDMI-A-1"]);
        let hypr = Hyprland { x11: Some(socket), ..hypr };
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-1", true)]);
        screens.lock().unwrap().primary = Some("HDMI-A-1");
        assert_eq!(mains(&hypr.outputs().unwrap()), [("HDMI-A-1", true)]);
    }

    #[test]
    fn the_main_screen_is_the_players() {
        // up to 0.56 nothing could send games there: not offered, nothing done
        let (dir, _fake, hypr) = setup_with(None, &dell_and_p27(1.0), 3);
        assert!(!hypr.features().primary);
        hypr.show(&[main("DP-2")], SystemTime::now() + Duration::from_secs(20)).unwrap();
        hypr.keep(&hypr.outputs().unwrap(), &[main("DP-2")]).unwrap();
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-1", true)]);
        assert!(!dir.path().join(MAIN).exists() && !dir.path().join(TRY).exists());
        // picked with 0.57, then back to an older one: it waits
        fs::write(dir.path().join(MAIN), format!("DP-2 = {P27}\n")).unwrap();
        assert_eq!(hypr.main_screen(), None);

        // 0.57 and up: a script of its own, monitors.conf stays as it is
        let (dir, _fake, _) = setup_lua(Some(GTL_AUTO_FILE));
        let (fake, hypr) = with(&dir, &dell_and_p27(1.0));
        assert!(hypr.features().primary);
        let (socket, screens) = x11::tests::xwayland(dir.path(), &["DP-1", "DP-2"]);
        let hypr = Hyprland { x11: Some(socket), ..hypr };
        hypr.apply(&[main("DP-2")]).unwrap();
        assert_eq!(screens.lock().unwrap().primary, Some("DP-2"), "X11 games are told");
        assert_eq!(conf(&dir), GTL_AUTO_FILE);
        assert_eq!(orders(&fake), ["reload"]);
        assert!(!dir.path().join(SCRIPT).exists());
        let picked = fs::read_to_string(dir.path().join(MAIN)).unwrap();
        assert!(picked.ends_with(&format!("\nDP-2 = {P27}\n")), "{picked}");
        assert!(super::super::hypr_lua::is_required(dir.path(), MAIN_SCRIPT));
        // our script comes back if it's lost, once
        fs::remove_file(dir.path().join(MAIN_SCRIPT)).unwrap();
        let (fake, hypr) = with(&dir, &dell_and_p27(1.0));
        hypr.repair().unwrap();
        hypr.repair().unwrap();
        assert_eq!(orders(&fake), ["reload"]);

        // unplugged or off, another one stands in; plugged back in, even on
        // another connector, it's the main one again
        let dell = monitor("DP-1", DELL, (1920, 1080, 60.0), (0, 0), 1.0, 1);
        let p27 = |name: &str| monitor(name, P27, (2560, 1440, 240.0), (1080, 0), 1.0, 0);
        let seen = |monitors: &[String]| {
            let outputs = with(&dir, &format!("[{}]", monitors.join(","))).1.outputs().unwrap();
            mains(&outputs).into_iter().map(|(name, default)| (name.to_string(), default)).collect::<Vec<_>>()
        };
        let one = |name: &str, default: bool| vec![(name.to_string(), default)];
        assert_eq!(seen(std::slice::from_ref(&dell)), one("DP-1", true));
        let off = p27("DP-2").replace("\"disabled\":false", "\"disabled\":true");
        assert_eq!(seen(&[dell.clone(), off]), one("DP-1", true));
        let twin = p27("DP-2").replace("\"mirrorOf\":\"none\"", "\"mirrorOf\":\"0\"");
        assert_eq!(seen(&[dell.clone(), twin]), one("DP-1", true));
        assert_eq!(seen(&[dell.clone(), p27("HDMI-A-1")]), one("HDMI-A-1", false));
        // cables traded: DP-2 is the other one now
        let traded = [p27("DP-1"), monitor("DP-2", DELL, (1920, 1080, 60.0), (0, 0), 1.0, 1)];
        assert_eq!(seen(&traded), one("DP-1", false));
        // a new one took its place on the same connector
        let new = monitor("DP-2", "New Screen 1", (3840, 2160, 240.0), (1080, 0), 1.0, 0);
        assert_eq!(seen(&[dell, new]), one("DP-2", false));

        // two that nothing tells apart: the connector does
        let twins = format!("[{},{}]", p27("DP-1"), p27("DP-2"));
        let (dir, _fake, _) = setup_lua(None);
        let (_, hypr) = with(&dir, &twins);
        hypr.apply(&[main("DP-2")]).unwrap();
        assert!(fs::read_to_string(dir.path().join(MAIN)).unwrap().ends_with("\nDP-2 = \n"));
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-2", false)]);
    }

    #[test]
    fn a_main_screen_tried_with_a_new_mode_goes_back_with_it() {
        let soon = SystemTime::now() + Duration::from_secs(20);
        let mine = "monitor = DP-1, 1920x1080@60, 0x0, 1, transform, 1\nmonitor = DP-2, 2560x1440@240, 1080x0, 1\n";
        let slower = OutputChange { mode: Some(Mode::new(2560, 1440, 120.0)), ..main("DP-2") };
        let (dir, _fake, _) = setup_lua(Some(mine));
        let (_, hypr) = with(&dir, &dell_and_p27(1.0));
        let before = hypr.outputs().unwrap();
        hypr.show(std::slice::from_ref(&slower), soon).unwrap();
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-2", false)], "the window shows it");
        assert!(!dir.path().join(MAIN).exists());
        hypr.undo(&before).unwrap();
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-1", true)]);
        assert_eq!(conf(&dir), mine);
        // nobody left to undo it: it's over by itself
        hypr.show(std::slice::from_ref(&slower), SystemTime::now() - Duration::from_secs(1)).unwrap();
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-1", true)]);
        hypr.keep(&before, std::slice::from_ref(&slower)).unwrap();
        assert_eq!(mains(&hypr.outputs().unwrap()), [("DP-2", false)]);
        assert!(conf(&dir).contains("DP-2, 2560x1440@120") && !dir.path().join(TRY).exists());
    }

    #[test]
    fn games_and_the_session_go_to_the_main_screen() {
        let (dir, _fake, _) = setup_lua(None);
        with(&dir, &dell_and_p27(1.0)).1.apply(&[main("DP-2")]).unwrap();
        let both = [("DP-1", DELL), ("DP-2", P27)];
        // Hyprland says it started before the second screen is there
        let start = "screens = { screens[1] }\nfire('hyprland.start')\nscreens = all\nfire('monitor.added')\nrun()";
        let start = format!("all = screens\n{start}");
        let Some(done) = session(&dir, &[], "run()") else { return };
        assert!(done.is_empty(), "no screen yet: {done:?}");
        assert_eq!(session(&dir, &both, &start).unwrap(), ["rule to DP-2 true", "swap DP-1 DP-2", "focus DP-2",]);
        // a reload isn't a start
        assert_eq!(session(&dir, &both, "fire('monitor.added') run()").unwrap(), ["rule to DP-2 true"]);
        // nothing done during an event: Hyprland closing would crash
        assert_eq!(
            session(&dir, &both, "hl.get_windows = nil hl.get_monitors = nil fire('window.destroy')").unwrap(),
            ["rule to DP-2 true"]
        );
        // unplugged, then back on another connector
        let unplug = "screens = { all[1] } fire('monitor.removed') run()\n\
                      all[2].name = 'HDMI-A-1' screens = all fire('monitor.added') run()";
        assert_eq!(
            session(&dir, &both, &format!("all = screens\n{unplug}")).unwrap(),
            ["rule to DP-2 true", "rule false", "rule to HDMI-A-1 true"]
        );
        // the player put the game elsewhere: its next windows open there too
        let moved = "open_window('steam_app_1', 900, 2) open_window('firefox') windows[1].monitor = screens[1]\n\
                     fire('window.move_to_workspace') run() windows = { windows[2] } fire('window.destroy') run()";
        assert_eq!(session(&dir, &both, moved).unwrap(), ["rule to DP-2 true", "rule false", "rule true"]);

        // the player's own rules come first
        let own = |file: &str, text: &str| {
            let path = dir.path().join(file);
            let before = fs::read_to_string(&path).ok();
            fs::write(&path, format!("{}{text}\n", before.clone().unwrap_or_default())).unwrap();
            let done = session(&dir, &both, &start).unwrap();
            before.map_or_else(|| fs::remove_file(&path), |text| fs::write(&path, text)).unwrap();
            done
        };
        assert_eq!(own("workspaces.conf", "workspace = 1, monitor:DP-1, default:true"), ["rule to DP-2 true"]);
        assert_eq!(
            own("hyprland.lua", "hl.workspace_rule({ workspace = '1', monitor = 'DP-1' })"),
            ["rule to DP-2 true"]
        );
        assert_eq!(own("hyprland.lua", "hl.config({ cursor = { default_monitor = 'DP-1' } })"), ["rule to DP-2 true"]);
        let placed = "hl.window_rule({ match = { class = 'steam_app_1' },\n  monitor = 'DP-1' })";
        assert_eq!(own("hyprland.lua", placed), ["swap DP-1 DP-2", "focus DP-2"]);
        assert_eq!(own("hyprland.lua", &format!("-- {}", placed.replace('\n', " "))).len(), 3, "only a comment");
        // Last1 Panel is gone, its files are still there
        assert_eq!(session(&dir, &both, "").unwrap(), ["rule to DP-2 true"]);
        let gone = "installed = false\n".to_string() + include_str!("hypr_main_screen.lua");
        fs::write(
            dir.path().join(MAIN_SCRIPT),
            gone.replace("@DOSSIER@", "'/'").replace("@PROGRAMME@", "'last1-panel-cli'"),
        )
        .unwrap();
        assert!(session(&dir, &both, &start).unwrap().is_empty());
    }

    #[test]
    fn a_game_opens_on_the_main_screen_whatever_its_name() {
        use crate::games::screen::tests::{WINDOWS, processes};
        let (dir, _fake, _) = setup_lua(None);
        with(&dir, &dell_and_p27(1.0)).1.apply(&[main("DP-2")]).unwrap();
        let proc_dir = dir.path().join("proc");
        processes(&proc_dir);
        let both = [("DP-1", DELL), ("DP-2", P27)];
        let opened = |steps: &str| {
            let steps = format!("proc = '{}'\n{steps}", proc_dir.display());
            session(&dir, &both, &steps).map(|done| done.into_iter().skip(1).collect::<Vec<_>>())
        };
        for (class, pid, game) in WINDOWS {
            let Some(done) = opened(&format!("open_window('{class}', {pid})")) else { return };
            let moved = (!game.is_empty()).then(|| format!("move {class} to DP-2"));
            assert_eq!(done, moved.into_iter().collect::<Vec<_>>(), "{class} {pid}");
        }
        // already on it, or sent elsewhere by the player: left alone, its next windows too
        assert!(opened("open_window('cs2', 4002, 2)").unwrap().is_empty());
        let taken_away = "open_window('cs2', 4002, 2) windows[1].monitor = screens[1] fire('window.move_to_workspace') run()\n\
                          open_window('hl2_linux', 4002)";
        assert_eq!(opened(taken_away).unwrap(), ["rule false"]);
        // only that game: another one, or its launcher, left there takes nothing from
        // the main screen, wherever its class comes from
        for (left, then) in [
            ("'steam_app_default', 5000", "'steam_app_default', 5001"),
            ("'steam_app_3012345678', 5000", "'steam_app_3012345678', 5001"),
            ("'steam_app_default', 5002", "'steam_app_default', 5001"),
            ("'Battle.net.exe', 900", "'Overwatch.exe', 900"),
            ("'steam_app_1', 900", "'steam_app_2', 900"),
            ("'cs2', 4002", "'steam_app_2', 900"),
        ] {
            let class = then.split('\'').nth(1).unwrap();
            // already there when the script was loaded, or put there since
            for first in [
                format!("windows = {{ window({left}) }} LOAD fire('window.open') run()"),
                format!(
                    "open_window({left}, 2) windows[1].monitor = screens[1] fire('window.move_to_workspace') run()"
                ),
            ] {
                let done = opened(&format!("{first} open_window({then}) open_window({then})")).unwrap();
                let moved = done.iter().filter(|line| **line == format!("move {class} to DP-2")).count();
                assert_eq!(moved, 2, "{left} then {then}: {done:?}");
            }
        }
        let second = "open_window('steam_app_default', 5001, 2) windows[1].monitor = screens[1]\n\
                      fire('window.move_to_workspace') run() open_window('steam_app_default', 5001)";
        assert_eq!(opened(second).unwrap(), ["rule false"], "its own next window stays with it");
        // open before the script was (re)loaded
        let there = "windows = { window('cs2', 4002) } fire('window.open') run() open_window('hl2_linux', 4002)";
        assert_eq!(opened(there).unwrap(), ["move cs2 to DP-2", "move hl2_linux to DP-2"]);
    }

    #[test]
    fn only_a_rule_that_can_be_about_the_game_comes_first() {
        let (dir, _fake, _) = setup_lua(None);
        with(&dir, &dell_and_p27(1.0)).1.apply(&[main("DP-2")]).unwrap();
        let conf = dir.path().join("hyprland.lua");
        let before = fs::read_to_string(&conf).unwrap();
        // what a rule of the player's says, does it place this Proton game?
        let placed_as = |class: &str, rule: &str| {
            fs::write(&conf, format!("{before}hl.window_rule({rule})\n")).unwrap();
            let steps = format!("open_window('{class}', 900, 1, 'Counter-Strike 2')");
            let done = session(&dir, &[("DP-1", DELL), ("DP-2", P27)], &steps)?;
            Some(!done.iter().any(|line| *line == format!("move {class} to DP-2") || line == "rule to DP-2 true"))
        };
        let placed = |rule: &str| placed_as("steam_app_730", rule);
        // written in another file, loaded in any of the ways Hyprland has
        let rules = dir.path().join("conf/rules.lua");
        fs::create_dir_all(dir.path().join("conf/more")).unwrap();
        for (load, file) in [
            ("require('conf.rules')", "conf/rules.lua"),
            ("pcall(require, \"./conf/rules.lua\")", "conf/rules.lua"),
            ("require 'conf/rules'", "conf/rules.lua"),
            ("require('conf.more')", "conf/more/init.lua"),
            ("-- require('conf.rules')", ""),
            // its name isn't in the text: Lua has it
            ("for _, name in ipairs(mine) do require('conf.' .. name) end", "conf/rules.lua"),
        ] {
            fs::write(&conf, format!("{before}{load}\n")).unwrap();
            let named = dir.path().join(if file.is_empty() { "conf/rules.lua" } else { file });
            fs::write(&named, "hl.window_rule({ match = { class = 'steam_app_.*' }, workspace = '5' })\n").unwrap();
            let loaded = if load.starts_with("for") {
                "then_load = function() package.loaded['conf.rules'] = true end LOAD"
            } else {
                ""
            };
            let steps = format!("{loaded} open_window('steam_app_730', 900)");
            let Some(done) = session(&dir, &[("DP-1", DELL), ("DP-2", P27)], &steps) else { return };
            assert_eq!(done.contains(&"move steam_app_730 to DP-2".to_string()), file.is_empty(), "{load}: {done:?}");
            fs::remove_file(&named).unwrap();
        }
        assert!(!rules.exists());
        for (class, theirs) in [
            // Discord on the other screen, Steam on its desktop: the most common ones
            ("^(discord)$", false),
            ("discord", false),
            ("^(steam)$", false),
            ("[Ss]team", false),
            ("^(vesktop|discord|org\\\\.telegram\\\\.desktop)$", false),
            ("(?i)spotify.*", false),
            ("steam_app_", false),
            ("steam_app_.*", true),
            ("^steam_app_\\\\d+$", true),
            ("^(steam_app_[0-9]+)$", true),
            ("steam_(app|proton)_730", true),
            ("(gamescope|steam_app_730)", true),
            (".*", true),
            ("negative:discord", true),
            ("(steam_app_)?.*", true),
            ("steam_app_[[:digit:]]+", true),
            ("steam_app_730\\\\*?", true),
            ("firefox_[[:digit:]]+", false),
            ("steam_app_[0-9]{3,}", true),
        ] {
            let Some(done) = placed(&format!("{{ match = {{ class = \"{class}\" }}, workspace = '3' }}")) else {
                return;
            };
            assert_eq!(done, theirs, "{class}");
        }
        // a rule with several blanks and a long title: read in no time, the desktop waits for it
        let editor = "{ match = { title = \"^(.*)( - )(.*)(Visual Studio Code)$\" }, workspace = '2' }";
        fs::write(&conf, format!("{before}hl.window_rule({editor})\n")).unwrap();
        let steps = "open_window('steam_app_1086940', 900, 1, \"Baldur's Gate 3 (3840x2160) - (Vulkan) - (16 + 16 WT)\")\n\
                     if os.clock() > 1 then print('slow') end";
        let done = session(&dir, &[("DP-1", DELL), ("DP-2", P27)], steps).unwrap();
        assert_eq!(done.last().unwrap(), "move steam_app_1086940 to DP-2", "{done:?}");
        // Steam's games, not the ones started without it
        for number in ["[0-9]+", "\\\\d*", "[[:digit:]]+", "[0-9]{1,7}"] {
            let rule = format!("{{ match = {{ class = \"^steam_app_{number}$\" }}, workspace = '3' }}");
            assert_eq!(placed_as("steam_app_default", &rule), Some(false), "{number}");
            assert_eq!(placed(&rule), Some(true), "{number}");
        }
        for (rule, theirs) in [
            ("{ match = { title = 'Counter.*' }, monitor = 'DP-1' }", true),
            ("{ match = { title = 'Friends List' }, monitor = 'DP-1' }", false),
            ("{ match = { class = 'steam_app_.*', title = 'Friends List' }, monitor = 'DP-1' }", false),
            ("{ match = { initial_class = 'discord' }, monitor = 'DP-1' }", false),
            ("{ match = { fullscreen = true }, workspace = '3' }", true),
            ("{ monitor = 'DP-1', match = { class = names[i] } }", true),
            // it places nothing
            ("{ match = { class = 'steam_app_.*', workspace = '3' }, immediate = true }", false),
        ] {
            assert_eq!(placed(rule).unwrap(), theirs, "{rule}");
        }
    }

    #[test]
    fn user_arguments_are_kept() {
        let conf = "# my screens\nmonitor = DP-1, 2560x1440@165, 0x0, 1, sdrbrightness, 1.2, mirror, eDP-1\n";
        let (dir, _fake, hypr) = setup(Some(conf));
        hypr.apply(&[OutputChange { name: "DP-1".into(), rotation: Some(Rotation::Left), ..Default::default() }])
            .unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(text.starts_with("# my screens\n"));
        assert!(
            text.contains("monitor = DP-1, 2560x1440@165, 0x0, 1, sdrbrightness, 1.2, mirror, eDP-1, transform, 1\n"),
            "{text}"
        );
    }

    #[test]
    fn icc_profile_is_written_and_reloaded() {
        let (dir, fake, hypr) = setup(None);
        let icc = "/home/j/.local/share/icc/last1-panel-DP-1.icc";
        hypr.set_profile("DP-1", &ProfileState { icc: Some(icc.into()), source: None }).unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(text.contains(&format!("monitor = DP-1, 2560x1440@165, 0x0, 1, icc, {icc}\n")), "{text}");
        assert_eq!(hypr.profile("DP-1").unwrap().icc.as_deref(), Some(icc));
        assert_eq!(orders(&fake).last().unwrap(), "dispatch forcerendererreload");

        hypr.set_profile("DP-1", &ProfileState::default()).unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(!text.contains("icc"), "{text}");
    }

    #[test]
    fn hdr_removes_the_icc_profile() {
        let conf = "monitor = DP-1, 2560x1440@165, 0x0, 1, icc, /p.icc\n";
        let (dir, _fake, hypr) = setup(Some(conf));
        hypr.apply(&[OutputChange { name: "DP-1".into(), hdr: Some(true), ..Default::default() }]).unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(text.contains("cm, hdr") && !text.contains("icc"), "{text}");
    }

    #[test]
    fn turning_a_screen_off_keeps_its_rule() {
        let conf = "monitor = DP-1, 2560x1440@165, 0x0, 1, sdrbrightness, 1.2, mirror, eDP-1 # mine\n";
        let (dir, _fake, hypr) = setup(Some(conf));
        hypr.apply(&[OutputChange { name: "DP-1".into(), enabled: Some(false), ..Default::default() }]).unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(text.contains("monitor = DP-1, disable # mine"), "{text}");
        assert!(
            text.contains(&format!("{SAVED}monitor = DP-1, 2560x1440@165, 0x0, 1, sdrbrightness, 1.2, mirror, eDP-1"))
        );

        hypr.apply(&[OutputChange { name: "DP-1".into(), enabled: Some(true), ..Default::default() }]).unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(!text.contains(SAVED), "{text}");
        assert!(
            text.contains("monitor = DP-1, 2560x1440@165, 0x0, 1, sdrbrightness, 1.2, mirror, eDP-1 # mine"),
            "{text}"
        );
    }

    #[test]
    fn untouched_arguments_stay_as_written() {
        let conf = "monitor = DP-1, 2560x1440@165, 0x0, 1, transform, 5, vrr, 3\n";
        let (dir, _fake, hypr) = setup(Some(conf));
        hypr.apply(&[OutputChange {
            name: "DP-1".into(),
            mode: Some(Mode::new(2560, 1440, 143.91)),
            ..Default::default()
        }])
        .unwrap();
        let text = fs::read_to_string(dir.path().join("monitors.conf")).unwrap();
        assert!(text.contains("monitor = DP-1, 2560x1440@143.91, 0x0, 1, transform, 5, vrr, 3\n"), "{text}");
    }

    #[test]
    fn refused_rules_are_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("monitors.conf"), "monitor = DP-1, 2560x1440@165, 0x0, 1\n").unwrap();
        let fake = Arc::new(
            FakeExec::new()
                .on_args(
                    PROGRAM,
                    &["-j", "monitors", "all"],
                    Out { status: 0, stdout: MONITORS.into(), stderr: String::new() },
                )
                .on(PROGRAM, "invalid syntax at \"icc\""),
        );
        let hypr = Hyprland::new(fake, PathBuf::from("/nonexistent"), dir.path().to_path_buf());
        assert!(hypr.set_profile("DP-1", &ProfileState { icc: Some("/p.icc".into()), source: None }).is_err());
        assert_eq!(
            fs::read_to_string(dir.path().join("monitors.conf")).unwrap(),
            "monitor = DP-1, 2560x1440@165, 0x0, 1\n"
        );
    }

    #[test]
    fn scales_follow_hyprland() {
        // hyprctl shows 4/3 as 1.33
        let dir = tempfile::tempdir().unwrap();
        let monitors = MONITORS.replacen("\"scale\":1,", "\"scale\":1.33,", 1);
        let fake = Arc::new(FakeExec::new().on(PROGRAM, &monitors));
        let hypr = Hyprland::new(fake, PathBuf::from("/nonexistent"), dir.path().to_path_buf());
        let scale = hypr.outputs().unwrap()[0].scale;
        assert!((scale - 4.0 / 3.0).abs() < 1e-9, "{scale}");

        // 1.75 doesn't divide 2560x1440, Hyprland picks 1.6667
        assert!((valid_scale(2560, 1440, 1.75) - 200.0 / 120.0).abs() < 1e-9);
        assert_eq!(valid_scale(2560, 1440, 1.25), 1.25);
        assert_eq!(valid_scale(3840, 2160, 1.5), 1.5);
    }

    #[test]
    fn a_change_is_only_written_once_kept() {
        const OTHER: &str = "monitor = HDMI-A-1, 3840x2160@60, 2560x0, 1.5\n";
        let mine = format!("monitor = DP-1, 2560x1440@165, 0x0, 1\n{OTHER}");
        let mine = mine.as_str();
        let kept = format!("monitor = DP-1, 2560x1440@165, 0x0, 1.25\n{OTHER}");
        let change = [OutputChange { name: "DP-1".into(), scale: Some(1.25), ..Default::default() }];
        let soon = SystemTime::now() + Duration::from_secs(20);

        let (dir, fake, hypr) = setup(Some(mine));
        let before = hypr.outputs().unwrap();
        hypr.show(&change, soon).unwrap();
        assert_eq!(conf(&dir), mine, "nothing written yet");
        hypr.undo(&before).unwrap();
        assert_eq!(orders(&fake), ["keyword monitor DP-1, 2560x1440@165, 0x0, 1.25", "reload"]);
        assert_eq!(conf(&dir), mine);
        hypr.keep(&before, &change).unwrap();
        assert_eq!(conf(&dir), kept);

        // 0.57 and up: the same, through our script
        let other = "disabled=false mode=3840x2160@60 output=HDMI-A-1 position=2560x0 scale=1.5";
        let (dir, fake, hypr) = setup_lua(Some(mine));
        hypr.show(&change, soon).unwrap();
        assert_eq!((conf(&dir).as_str(), orders(&fake)), (mine, vec!["reload".to_string()]));
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(loaded, ["disabled=false mode=2560x1440@165 output=DP-1 position=0x0 scale=1.25", other]);
        }
        hypr.undo(&before).unwrap();
        assert!(!dir.path().join(TRY).exists());
        // nobody left to undo it: the next load goes back by itself
        hypr.show(&change, SystemTime::now() - Duration::from_secs(1)).unwrap();
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(loaded, ["disabled=false mode=2560x1440@165 output=DP-1 position=0x0 scale=1", other]);
        }
        hypr.keep(&before, &change).unwrap();
        assert_eq!(conf(&dir), kept);
        assert!(!dir.path().join(TRY).exists());
        assert!(fs::read_to_string(dir.path().join("hyprland.lua")).unwrap().contains(SCRIPT));
    }

    #[test]
    fn a_screen_off_comes_back_when_no_other_is_plugged_in() {
        let (dir, _fake, hypr) =
            setup_lua(Some("monitor = DP-1, 2560x1440@165, 0x0, 1\nmonitor = HDMI-A-1, disable\n"));
        fs::write(dir.path().join(SCRIPT), "").unwrap();
        hypr.repair().unwrap();
        let plugged = |name: &str, status: &str| {
            let output = dir.path().join("sys/class/drm").join(format!("card1-{name}"));
            fs::create_dir_all(&output).unwrap();
            fs::write(output.join("status"), format!("{status}\n")).unwrap();
        };
        let main = "disabled=false mode=2560x1440@165 output=DP-1 position=0x0 scale=1";
        let off = "disabled=true output=HDMI-A-1";
        let back = "disabled=false mode=preferred output=HDMI-A-1 position=auto scale=auto";

        // both there: off stays off
        plugged("DP-1", "connected");
        plugged("HDMI-A-1", "connected");
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(loaded, [main, off]);
        }
        // the main one unplugged, broken, or gone with the old graphics card
        plugged("DP-1", "disconnected");
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(loaded, [main, back]);
        }
        // a screen never set shows a picture: nothing to bring back
        plugged("DP-2", "connected");
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(loaded, [main, off]);
        }
    }

    #[test]
    fn a_setting_made_elsewhere_is_never_covered() {
        let (dir, _fake, hypr) = setup_lua(Some("monitor = DP-1, 2560x1440@60, 0x0, 1\n"));
        // the copy an older version of ours froze
        fs::write(dir.path().join(SCRIPT), "hl.monitor({ output = \"DP-1\", mode = \"2560x1440@60\" })\n").unwrap();
        hypr.repair().unwrap();
        // nwg-displays, later
        fs::write(
            dir.path().join("monitors.conf"),
            "# Generated by nwg-displays\nmonitor=DP-1,2560x1440@165.0,1920x0,1.0,cm,hdr,sdr_max_luminance,250,vrr,1\nmonitor=HDMI-A-1,disable\nworkspace=1,monitor:DP-1\n",
        )
        .unwrap();
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(
                loaded,
                [
                    "cm=hdr disabled=false mode=2560x1440@165.0 output=DP-1 position=1920x0 scale=1.0 sdr_max_luminance=250 vrr=1",
                    "disabled=true output=HDMI-A-1"
                ]
            );
        }
    }

    #[test]
    fn colors_alone_leave_the_screens_to_go_to_linux() {
        let icc = |path: &str| ProfileState { icc: Some(path.into()), source: None };
        let (dir, _fake, hypr) = setup(Some(GTL_AUTO_FILE));
        hypr.set_profile("DP-1", &icc("/p.icc")).unwrap();
        assert!(hypr.file().unwrap().is_gtl_auto());
        assert!(conf(&dir).contains("monitor = DP-1, 2560x1440@165.0, auto, auto, icc, /p.icc\n"), "{}", conf(&dir));
        // go-to-linux wrote the file again: seen as gone, to put back
        fs::write(dir.path().join("monitors.conf"), GTL_AUTO_FILE).unwrap();
        assert_eq!(hypr.profile("DP-1").unwrap().icc, None);

        // 0.57 and up: aside, monitors.conf isn't touched at all
        let (dir, _fake, hypr) = setup_lua(Some(GTL_AUTO_FILE));
        let profile = dir.path().join("p.icc").to_string_lossy().into_owned();
        fs::write(&profile, "icc").unwrap();
        hypr.set_profile("DP-1", &icc(&profile)).unwrap();
        assert_eq!(conf(&dir), GTL_AUTO_FILE);
        assert_eq!(hypr.profile("DP-1").unwrap().icc.as_deref(), Some(profile.as_str()));
        assert_eq!(hypr.outputs().unwrap()[0].icc_profile.as_deref(), Some(profile.as_str()));
        if let Some(loaded) = loaded(&dir) {
            assert_eq!(
                loaded,
                [
                    format!("icc={profile} mode=2560x1440@165.0 output=DP-1 position=auto scale=auto"),
                    "mode=3840x2160@143.99 output=HDMI-A-1 position=auto scale=auto".into()
                ]
            );
        }
        // a profile that's gone would be an error on screen
        fs::remove_file(&profile).unwrap();
        assert!(loaded(&dir).is_none_or(|lines| !lines[0].contains("icc")));
        hypr.set_profile("DP-1", &ProfileState::default()).unwrap();
        assert_eq!(hypr.profile("DP-1").unwrap().icc, None);
    }

    #[test]
    fn colors_wait_while_hdr_is_on() {
        for lua in [false, true] {
            let mine = Some("monitor = DP-1, 2560x1440@165, 0x0, 1, icc, /dev/null\n");
            let (dir, _fake, hypr) = if lua { setup_lua(mine) } else { setup(mine) };
            let before = hypr.outputs().unwrap();
            let hdr = |on| [OutputChange { name: "DP-1".into(), hdr: Some(on), ..Default::default() }];
            hypr.apply(&hdr(true)).unwrap();
            assert_eq!(conf(&dir), "monitor = DP-1, 2560x1440@165, 0x0, 1, cm, hdr\n");
            assert_eq!(hypr.profile("DP-1").unwrap().icc.as_deref(), Some("/dev/null"), "waiting");
            // changed meanwhile: HDR stays
            hypr.set_profile("DP-1", &ProfileState { icc: Some("/dev/zero".into()), source: None }).unwrap();
            assert_eq!(conf(&dir), "monitor = DP-1, 2560x1440@165, 0x0, 1, cm, hdr\n");
            assert!(!lua || loaded(&dir).is_none_or(|lines| !lines[0].contains("icc")));

            let on = before.iter().map(|o| Output { hdr: Some(true), ..o.clone() }).collect::<Vec<_>>();
            hypr.keep(&on, &hdr(false)).unwrap();
            if lua {
                assert_eq!(conf(&dir), "monitor = DP-1, 2560x1440@165, 0x0, 1, cm, srgb\n");
                assert!(loaded(&dir).is_none_or(|lines| lines[0].contains("icc=/dev/zero")));
            } else {
                assert_eq!(conf(&dir), "monitor = DP-1, 2560x1440@165, 0x0, 1, cm, srgb, icc, /dev/zero\n");
            }
        }
    }

    /// DP-1 off since before the PC started: Hyprland has no size nor place for it.
    fn dp1_off() -> String {
        let mut monitors: serde_json::Value = serde_json::from_str(MONITORS).unwrap();
        for (key, value) in [
            ("width", 0.into()),
            ("height", 0.into()),
            ("refreshRate", 60.0.into()),
            ("x", (-1).into()),
            ("y", (-1).into()),
        ] {
            monitors[0][key] = value;
        }
        monitors[0]["disabled"] = true.into();
        monitors.to_string()
    }

    /// Three in a row, all in `auto`: the middle one is turned off, then on again.
    #[test]
    fn a_screen_turned_off_comes_back_between_the_others() {
        let row = |middle: &str, last: i32| {
            let screen = |name, x| monitor(name, P27, (2560, 1440, 240.0), (x, 0), 1.0, 0);
            let off = screen("DP-2", 2560).replace("\"disabled\":false", middle);
            format!("[{},{off},{}]", screen("DP-1", 0), screen("DP-3", last))
        };
        // tried first: Hyprland has already done it when it's kept
        let (on, off) = (row("\"disabled\":false", 5120), row("\"disabled\":true", 2560));
        let switch = |dir: &tempfile::TempDir, was: &str, is: &str, enabled: bool| {
            let before = with(dir, was).1.outputs().unwrap();
            let mut after = before.clone();
            after[1].enabled = enabled;
            super::super::model::relayout(&before, &mut after);
            super::super::model::tidy(&before, &mut after, false);
            with(dir, is).1.keep(&before, &super::super::model::diff(&before, &after)).unwrap();
            conf(dir)
        };
        let (dir, _fake, _hypr) = setup_with(None, &on, 3);
        let text = switch(&dir, &on, &off, false);
        assert!(text.contains(&format!("{SAVED}monitor = DP-2, 2560x1440@240, 2560x0, 1")), "{text}");
        assert!(text.contains("monitor = DP-3, 2560x1440@240, 2560x0, 1"), "{text}");

        let text = switch(&dir, &off, &on, true);
        for (name, x) in [("DP-1", 0), ("DP-2", 2560), ("DP-3", 5120)] {
            assert!(text.contains(&format!("\nmonitor = {name}, 2560x1440@240, {x}x0, 1")), "{text}");
        }
    }

    #[test]
    fn a_screen_turned_back_on_finds_its_size_and_place() {
        let turn_on = |text: &str| {
            let (dir, _fake, hypr) = setup_with(Some(text), &dp1_off(), 3);
            let before = hypr.outputs().unwrap();
            let mut after = before.clone();
            after[0].enabled = true;
            super::super::model::tidy(&before, &mut after, false);
            hypr.keep(&before, &super::super::model::diff(&before, &after)).unwrap();
            let text = conf(&dir);
            (before[0].clone(), text.lines().find(|line| line.starts_with("monitor = DP-1")).unwrap().to_string())
        };
        // HDMI-A-1 is at 2560x0
        let off = "monitor = DP-1, disable\nmonitor = HDMI-A-1, 3840x2160@60, 2560x0, 1.5\n";
        let (shown, line) = turn_on(&format!("{SAVED}monitor = DP-1, 2560x1440@143.91, 0x0, 1, vrr, 1\n{off}"));
        assert_eq!(shown.current_mode, Some(Mode::new(2560, 1440, 143.91)));
        assert_eq!((shown.position, shown.vrr), (Position { x: 0, y: 0 }, Some(Vrr::Always)));
        assert_eq!(line, "monitor = DP-1, 2560x1440@143.91, 0x0, 1, vrr, 1");

        // its place was taken since: right next to the others
        let (_, line) = turn_on(&format!("{SAVED}monitor = DP-1, 2560x1440@143.91, 2560x0, 1\n{off}"));
        assert_eq!(line, "monitor = DP-1, 2560x1440@143.91, 5120x0, 1");
        // nothing kept, or what an older version of ours wrote: its best mode
        for saved in [String::new(), format!("{SAVED}monitor = DP-1, 0x0@60, -1x-1, 1\n")] {
            let (shown, line) = turn_on(&format!("{saved}{off}"));
            assert_eq!(shown.current_mode, Some(Mode::new(2560, 1440, 165.0)));
            assert_eq!(line, "monitor = DP-1, 2560x1440@165, 5120x0, 1");
        }
    }

    #[test]
    fn a_screen_known_by_its_description_keeps_its_rule() {
        let text = "monitor = desc:AOC Q27G2G3R3B, 2560x1440@144, 100x0, 1\n";
        let (dir, _fake, hypr) = setup(Some(text));
        hypr.set_profile("DP-1", &ProfileState { icc: Some("/p.icc".into()), source: None }).unwrap();
        assert_eq!(conf(&dir), "monitor = desc:AOC Q27G2G3R3B, 2560x1440@144, 100x0, 1, icc, /p.icc\n");
    }

    #[test]
    fn fullscreen_vrr_is_the_one_of_the_desktop() {
        let change = [OutputChange { name: "DP-1".into(), vrr: Some(Vrr::Fullscreen), ..Default::default() }];
        let mine = Some("monitor = DP-1, 2560x1440@165, 0x0, 1, vrr, 0\n");
        let (dir, _fake, hypr) = setup_lua(mine);
        hypr.apply(&change).unwrap();
        assert!(conf(&dir).contains("vrr, 3\n"), "never in a video: {}", conf(&dir));
        let (dir, _fake, hypr) = setup(mine);
        hypr.apply(&change).unwrap();
        assert!(conf(&dir).contains("vrr, 2\n"), "no rule tells games apart there: {}", conf(&dir));
    }

    #[test]
    fn what_older_versions_wrote_is_put_right() {
        let old = format!(
            "# mine\nmonitor = DP-1, 2560x1440@165, 0x0, 1, cm, hdr, vrr, 2, icc, /p.icc # main\nmonitor = HDMI-A-1, 0x0@60, -1x-1, 1\n{SAVED}monitor = DP-2, 0x0@60, -1x-1, 1\n"
        );
        let (dir, fake, hypr) = setup_lua(Some(&old));
        hypr.repair().unwrap();
        assert_eq!(
            conf(&dir),
            format!(
                "# mine\nmonitor = DP-1, 2560x1440@165, 0x0, 1, cm, hdr, vrr, 3 # main\nmonitor = HDMI-A-1, preferred, auto, 1\n{SAVED}monitor = DP-2, preferred, auto, 1\n"
            )
        );
        assert_eq!(hypr.profile("DP-1").unwrap().icc.as_deref(), Some("/p.icc"), "back once HDR is off");
        assert!(orders(&fake).contains(&"reload".to_string()));
        // nothing left to do: nothing written, nothing reloaded
        let calls = orders(&fake).len();
        hypr.repair().unwrap();
        assert_eq!(orders(&fake).len(), calls);
        // never touched by us: not one more file
        let (dir, fake, hypr) = setup_lua(Some(GTL_AUTO_FILE));
        hypr.repair().unwrap();
        assert!(orders(&fake).is_empty() && !dir.path().join(SCRIPT).exists());
    }

    #[test]
    fn the_table_of_old_releases_is_known() {
        let transfer = |version: &str, tag: &str| {
            let json = format!(r#"{{"tag": "{tag}", "version": "{version}"}}"#);
            let args = ["-i", "0", "-j", "version"];
            let fake = FakeExec::new().on_args(PROGRAM, &args, Out { stdout: json, ..Default::default() });
            Hyprland::new(Arc::new(fake), PathBuf::new(), PathBuf::new()).icc_transfer()
        };
        assert_eq!(transfer("0.57.2", "v0.57.2"), Transfer::SrgbTable);
        assert_eq!(transfer("0.55.0", "v0.55.0"), Transfer::SrgbTable);
        // better table on the main branch, or maybe there
        assert_eq!(transfer("0.57.0", "v0.57.0-123-gabcdef1"), Transfer::Srgb);
        assert_eq!(transfer("0.57.3", "v0.57.3"), Transfer::Srgb);
        assert_eq!(transfer("0.58.0", "v0.58.0"), Transfer::Srgb);
    }

    #[test]
    fn rules_in_lua() {
        let rule =
            Rule::parse("monitor = DP-1, 2560x1440@143.91, 0x0, 1, bitdepth, 10, cm, hdr, vrr, 1, foo, bar").unwrap();
        assert_eq!(
            rule.lua(),
            "hl.monitor({ output = \"DP-1\", mode = \"2560x1440@143.91\", position = \"0x0\", scale = \"1\", bitdepth = 10, cm = \"hdr\", vrr = 1 })"
        );
        assert_eq!(
            Rule::parse("monitor = HDMI-A-1, disable").unwrap().lua(),
            "hl.monitor({ output = \"HDMI-A-1\", disabled = true })"
        );
    }

    #[test]
    fn hyprctl_errors_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(
            FakeExec::new()
                .on_args(
                    PROGRAM,
                    &["-j", "monitors", "all"],
                    Out { status: 0, stdout: MONITORS.into(), stderr: String::new() },
                )
                .on(PROGRAM, "invalid syntax at \"bitdepht\""),
        );
        let hypr = Hyprland::new(fake, PathBuf::from("/nonexistent"), dir.path().to_path_buf());
        let error =
            hypr.apply(&[OutputChange { name: "DP-1".into(), scale: Some(1.25), ..Default::default() }]).unwrap_err();
        assert!(error.to_string().contains("invalid syntax"));
    }
}
