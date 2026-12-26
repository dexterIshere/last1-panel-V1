//! Plasma: screens read and set through kscreen-doctor (libkscreen package).
//!
//! `kscreen-doctor -j` gives the state as JSON. Settings go in one command
//! (`output.DP-2.mode.4 output.DP-2.scale.1.5 ...`) that KWin applies in one
//! go and saves (~/.config/kwinoutputconfig.json).
//! kscreen-doctor always exits 0, so a KWin refusal only shows up in its
//! output ("applying config failed!").

use super::model::{self, Mode, Output, OutputChange, Position, Rotation, Vrr};
use super::{DisplayBackend, Features, ProfileState};
use crate::color::icc::Transfer;
use crate::error::{CoreError, CoreResult};
use crate::exec::Exec;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;

const PROGRAM: &str = "kscreen-doctor";

#[derive(Deserialize)]
struct Config {
    outputs: Vec<JsonOutput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsonOutput {
    #[serde(default)]
    id: i32,
    name: String,
    /// Shows the same as the output with this id.
    #[serde(default)]
    replication_source: i32,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default = "yes")]
    connected: bool,
    #[serde(default)]
    priority: u32,
    #[serde(default)]
    current_mode_id: String,
    #[serde(default)]
    preferred_modes: Vec<String>,
    #[serde(default)]
    modes: Vec<JsonMode>,
    #[serde(default)]
    pos: JsonPoint,
    #[serde(default = "one")]
    scale: f64,
    #[serde(default = "one_u")]
    rotation: u32,
    vrr_policy: Option<u32>,
    hdr: Option<bool>,
    /// Wide gamut, only on screens that have it.
    wcg: Option<bool>,
    max_bpc: Option<u32>,
    icc_profile_path: Option<String>,
}

fn yes() -> bool {
    true
}
fn one() -> f64 {
    1.0
}
fn one_u() -> u32 {
    1
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsonMode {
    id: String,
    refresh_rate: f64,
    size: JsonSize,
}

#[derive(Deserialize, Default)]
struct JsonSize {
    width: u32,
    height: u32,
}

#[derive(Deserialize, Default)]
struct JsonPoint {
    x: i32,
    y: i32,
}

/// What it takes to write the next command for an output.
struct Known {
    /// kscreen-doctor id of each mode (only good for the next command).
    ids: Vec<(Mode, String)>,
    /// Wide gamut, `None` if the screen can't.
    wcg: Option<bool>,
    priority: u32,
}

/// Outputs from `kscreen-doctor -j`.
fn parse(json: &str) -> CoreResult<Vec<(Output, Known)>> {
    let config: Config =
        serde_json::from_str(json).map_err(|error| CoreError::Unreadable(PROGRAM.into(), error.to_string()))?;
    // the lowest one: they start at 0 as long as nobody touched Plasma's screen
    // settings, at 1 afterwards, and a screen that's off keeps its own
    // (one that shows the same as another is the main one through it)
    let lit = |output: &&JsonOutput| output.connected && output.enabled;
    let source = |output: &JsonOutput| {
        let id = output.replication_source;
        config.outputs.iter().find(|other| id != 0 && other.id == id)
    };
    let main = config.outputs.iter().filter(lit).filter(|output| source(output).filter(lit).is_none());
    let main = main.min_by_key(|output| output.priority).map(|output| output.name.clone());
    let name = |output: Option<&JsonOutput>| output.map(|output| output.name.clone());
    let sources: Vec<_> = config.outputs.iter().map(source).map(|twin| (name(twin.filter(lit)), name(twin))).collect();
    Ok(config
        .outputs
        .into_iter()
        .zip(sources)
        .filter(|(output, _)| output.connected)
        .map(|(json, (mirror_of, twin_of))| {
            let ids: Vec<(Mode, String)> = json
                .modes
                .iter()
                .map(|mode| (Mode::new(mode.size.width, mode.size.height, mode.refresh_rate), mode.id.clone()))
                .collect();
            let find = |id: &str| ids.iter().find(|(_, mode_id)| mode_id == id).map(|(mode, _)| mode.clone());
            let mut modes: Vec<Mode> = ids.iter().map(|(mode, _)| mode.clone()).collect();
            model::sort_modes(&mut modes);

            let output = Output {
                label: json.name.clone(),
                enabled: json.enabled,
                primary: main.as_ref() == Some(&json.name),
                primary_by_default: false,
                mirror_of,
                twin_of,
                current_mode: find(&json.current_mode_id),
                preferred_mode: json.preferred_modes.first().and_then(|id| find(id)),
                modes,
                position: Position { x: json.pos.x, y: json.pos.y },
                scale: json.scale,
                rotation: match json.rotation {
                    2 => Rotation::Left,
                    4 => Rotation::Inverted,
                    8 => Rotation::Right,
                    _ => Rotation::Normal,
                },
                vrr: json.vrr_policy.map(|policy| match policy {
                    0 => Vrr::Never,
                    1 => Vrr::Always,
                    _ => Vrr::Fullscreen,
                }),
                hdr: json.hdr,
                bit_depth: json.max_bpc,
                icc_profile: json.icc_profile_path,
                name: json.name,
            };
            (output, Known { ids, wcg: json.wcg, priority: json.priority })
        })
        .collect())
}

/// kscreen-doctor args for these changes, on the outputs we just read (an
/// unknown mode gets asked by name).
fn arguments(changes: &[OutputChange], outputs: &[(Output, Known)]) -> Vec<String> {
    let mut args = Vec::new();
    // last, then first: `primary` alone means priority 1, which does nothing for
    // the second screen when they're counted from 0
    let main = |name: &str| ["priority.100", "primary"].map(|order| format!("output.{name}.{order}"));
    // counted from 0, a screen turned off would come back as the main one: it
    // keeps its number, the others are counted again from 1
    let counted_from_0 = outputs.iter().find(|(output, known)| output.primary && known.priority == 0);
    if let Some((output, _)) = counted_from_0
        && changes.iter().any(|change| change.enabled == Some(false))
    {
        args.extend(main(&output.name));
    }
    for change in changes {
        let known = outputs.iter().find(|(output, _)| output.name == change.name).map(|(_, known)| known);
        let prefix = format!("output.{}", change.name);
        let mut push = |what: String| args.push(format!("{prefix}.{what}"));
        match change.enabled {
            Some(true) => push("enable".into()),
            Some(false) => {
                push("disable".into());
                continue;
            }
            None => {}
        }

        if let Some(mode) = &change.mode {
            let id = known.and_then(|known| model::closest(&known.ids, |(m, _)| m, mode)).map(|(_, id)| id.clone());
            push(format!(
                "mode.{}",
                id.unwrap_or_else(|| format!("{}x{}@{}", mode.width, mode.height, mode.refresh_hz().round()))
            ));
        }
        if let Some(position) = change.position {
            push(format!("position.{},{}", position.x, position.y));
        }
        if let Some(scale) = change.scale {
            push(format!("scale.{}", format_scale(scale)));
        }
        if let Some(rotation) = change.rotation {
            push(format!(
                "rotation.{}",
                match rotation {
                    Rotation::Normal => "normal",
                    Rotation::Left => "left",
                    Rotation::Inverted => "inverted",
                    Rotation::Right => "right",
                }
            ));
        }
        if let Some(vrr) = change.vrr {
            push(format!(
                "vrrpolicy.{}",
                match vrr {
                    Vrr::Never => "never",
                    Vrr::Always => "always",
                    Vrr::Fullscreen => "automatic",
                }
            ));
        }
        if let Some(hdr) = change.hdr {
            let switch = if hdr { "enable" } else { "disable" };
            push(format!("hdr.{switch}"));
            // both, like Plasma's own HDR switch: without it games don't get
            // the wide colors, and left on it keeps color profiles off
            if known.is_some_and(|known| known.wcg.is_some()) {
                push(format!("wcg.{switch}"));
            }
        }
        if let Some(bits) = change.bit_depth {
            push(if bits == 0 { "maxbpc.automatic".into() } else { format!("maxbpc.{bits}") });
        }
        if change.primary == Some(true) {
            args.extend(main(&change.name));
        }
    }
    args
}

/// Scale with no trailing zeros (1.25, 1.5, 2).
fn format_scale(scale: f64) -> String {
    let text = format!("{:.4}", (scale * 120.0).round() / 120.0);
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Color profile source of each output, from `kscreen-doctor -o` (it's not in
/// the JSON). That output has ANSI color codes in it.
fn parse_profile_sources(text: &str) -> Vec<(String, String)> {
    let plain = strip_ansi(text);
    let mut found = Vec::new();
    let mut current: Option<String> = None;
    for line in plain.lines() {
        if let Some(rest) = line.strip_prefix("Output: ") {
            current = rest.split_whitespace().nth(1).map(str::to_string);
        } else if let Some(source) = line.trim().strip_prefix("Color profile source: ")
            && let Some(name) = &current
        {
            found.push((name.clone(), source.trim().to_string()));
        }
    }
    found
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// KWin refusal or a rejected arg: kscreen-doctor only says so in text.
fn check(output: &crate::exec::Output) -> CoreResult<()> {
    let refused = output.stdout.lines().find(|line| line.contains("applying config failed!"));
    let wrong = output.stderr.lines().find(|line| line.contains("Wrong input") || line.contains("not found"));
    match refused.or(wrong) {
        Some(line) => Err(CoreError::ToolFailed {
            program: PROGRAM.into(),
            detail: line.replace("applying config failed!", "").trim().to_string(),
        }),
        None if !output.success() => {
            Err(CoreError::ToolFailed { program: PROGRAM.into(), detail: output.stderr.clone() })
        }
        None => Ok(()),
    }
}

pub struct Kde {
    exec: Arc<dyn Exec>,
    sys: PathBuf,
    /// The player's own KWin scripts.
    scripts: Option<PathBuf>,
}

/// KWin opens a game wherever the player is, unless the game goes to the main
/// screen by itself (Proton through X11). This script sends the others there, as
/// long as our session service tells it what's a game (games/bus.rs). On by default,
/// so there's nothing to write in the player's KWin settings, where it can be turned
/// off.
const SCRIPT: &str = "last1-panel-ecran-principal";
const SCRIPT_FILES: [(&str, &str); 2] = [
    ("contents/code/main.js", include_str!("kwin_main_screen.js")),
    (
        "metadata.json",
        r#"{
    "KPackageStructure": "KWin/Script",
    "KPlugin": {
        "Authors": [{ "Name": "Last1 Panel" }],
        "Description": "Games open on the main screen picked in Last1 Panel",
        "Description[fr]": "Les jeux s'ouvrent sur l'écran principal choisi dans Last1 Panel",
        "EnabledByDefault": true,
        "Id": "last1-panel-ecran-principal",
        "Name": "Games on the main screen",
        "Name[fr]": "Jeux sur l'écran principal",
        "Version": "1.0"
    },
    "X-Plasma-API": "javascript",
    "X-Plasma-MainScript": "code/main.js"
}
"#,
    ),
];

impl Kde {
    pub fn new(exec: Arc<dyn Exec>, sys: PathBuf) -> Self {
        Self { exec, sys, scripts: None }
    }

    /// Was a main screen picked here on Plasma?
    pub fn games_go_to_main(scripts: &std::path::Path) -> bool {
        scripts.join(SCRIPT).exists()
    }

    /// `kwin/scripts` in the player's data folder.
    pub fn with_scripts(self, scripts: PathBuf) -> Self {
        Self { scripts: Some(scripts), ..self }
    }

    fn read(&self) -> CoreResult<Vec<(Output, Known)>> {
        let output = self.exec.run_ok(PROGRAM, &["-j".into()])?;
        let mut outputs = parse(&output.stdout)?;
        for (output, _) in &mut outputs {
            if let Some(monitor) = crate::system::edid::for_connector(&self.sys, &output.name) {
                output.label = monitor.label();
            }
        }
        Ok(outputs)
    }

    fn run(&self, args: Vec<String>) -> CoreResult<()> {
        if args.is_empty() {
            return Ok(());
        }
        check(&self.exec.run(PROGRAM, &args)?)
    }
}

impl DisplayBackend for Kde {
    fn features(&self) -> Features {
        Features { primary: true, bit_depths: vec![0, 8, 10], live_color: true, read_only: None }
    }

    fn icc_transfer(&self) -> Transfer {
        Transfer::Gamma22
    }

    fn outputs(&self) -> CoreResult<Vec<Output>> {
        Ok(self.read()?.into_iter().map(|(output, _)| output).collect())
    }

    fn apply(&self, changes: &[OutputChange]) -> CoreResult<()> {
        self.run(arguments(changes, &self.read()?))
    }

    fn send_games_to_main(&self) -> CoreResult<()> {
        let Some(scripts) = &self.scripts else { return Ok(()) };
        let mut changed = false;
        for (name, text) in SCRIPT_FILES {
            changed |= crate::player_file::write(&scripts.join(SCRIPT).join(name), text)?;
        }
        if changed {
            // now rather than at the next login; `start` drops it again if the
            // player turned it off
            let main = scripts.join(SCRIPT).join(SCRIPT_FILES[0].0).to_string_lossy().into_owned();
            for order in [vec!["unloadScript", "s", SCRIPT], vec!["loadScript", "ss", &main, SCRIPT], vec!["start"]] {
                let kwin = ["--user", "call", "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting"];
                let args: Vec<String> = kwin.into_iter().chain(order).map(String::from).collect();
                self.exec.run_ok("busctl", &args)?;
            }
        }
        Ok(())
    }

    /// HDR we turned on without the wide colors, or off leaving them on.
    fn repair(&self) -> CoreResult<()> {
        let outputs = self.read()?;
        let odd = outputs
            .iter()
            .filter(|(output, known)| output.enabled && output.hdr.zip(known.wcg).is_some_and(|(hdr, wcg)| hdr != wcg));
        let args = odd.map(|(output, _)| {
            let switch = if output.hdr == Some(true) { "enable" } else { "disable" };
            format!("output.{}.wcg.{switch}", output.name)
        });
        self.run(args.collect())
    }

    fn profile(&self, output: &str) -> CoreResult<ProfileState> {
        let icc = self.outputs()?.into_iter().find(|o| o.name == output).and_then(|o| o.icc_profile);
        let text = self.exec.run_ok(PROGRAM, &["-o".into()])?.stdout;
        let source = parse_profile_sources(&text).into_iter().find(|(name, _)| name == output).map(|(_, s)| s);
        Ok(ProfileState { icc: icc.filter(|path| !path.is_empty()), source })
    }

    fn set_profile(&self, output: &str, state: &ProfileState) -> CoreResult<()> {
        let mut args = vec![format!("output.{output}.iccprofile.{}", state.icc.as_deref().unwrap_or(""))];
        if let Some(source) = &state.source {
            args.push(format!("output.{output}.colorProfileSource.{source}"));
        }
        self.run(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output as Out};

    const FIXTURE: &str = include_str!("../../tests/fixtures/kscreen-doctor.json");

    #[test]
    fn reads_outputs_from_json() {
        let outputs = parse(FIXTURE).unwrap();
        assert_eq!(outputs.len(), 2);
        let (laptop, _) = &outputs[0];
        assert_eq!(laptop.name, "eDP-1");
        assert!(laptop.primary);
        assert_eq!(laptop.current_mode, Some(Mode::new(2560, 1600, 165.0)));
        assert_eq!(laptop.scale, 1.25);
        assert_eq!(laptop.vrr, Some(Vrr::Fullscreen));
        assert_eq!(laptop.hdr, None, "no HDR on this screen");
        assert_eq!(laptop.icc_profile.as_deref(), Some(""));

        let (screen, known) = &outputs[1];
        assert_eq!(screen.name, "DP-2");
        assert!(!screen.primary);
        assert_eq!(screen.current_mode, Some(Mode::new(3840, 2160, 143.981)));
        assert_eq!(screen.preferred_mode, Some(Mode::new(3840, 2160, 60.0)));
        assert_eq!(screen.position, Position { x: 2048, y: 0 });
        assert_eq!(screen.hdr, Some(false));
        assert_eq!(screen.bit_depth, Some(10));
        // 59.997 Hz and 60 Hz stay two separate modes
        assert_eq!(screen.modes.iter().filter(|m| m.width == 3840 && m.refresh_hz().round() == 60.0).count(), 2);
        assert_eq!(screen.modes[0], Mode::new(3840, 2160, 143.981));
        assert_eq!((known.ids.len(), known.wcg), (4, Some(false)));
    }

    #[test]
    fn the_main_screen_has_the_lowest_priority() {
        let main = |priorities: [(u32, bool); 3]| {
            let outputs: Vec<_> = (0..3)
                .map(|n| {
                    let (priority, enabled) = priorities[n];
                    serde_json::json!({ "name": format!("DP-{n}"), "enabled": enabled, "priority": priority })
                })
                .collect();
            let outputs = parse(&serde_json::json!({ "outputs": outputs }).to_string()).unwrap();
            outputs.iter().filter(|(o, _)| o.primary).map(|(o, _)| o.name.clone()).collect::<Vec<_>>().join(" ")
        };
        // nobody chose anything yet (what KWin 6.8.4 says), then somebody did
        assert_eq!(main([(2, true), (1, true), (0, true)]), "DP-2");
        assert_eq!(main([(1, true), (3, true), (2, true)]), "DP-0");
        // off, it keeps its number
        assert_eq!(main([(1, false), (2, true), (1, true)]), "DP-2");
    }

    #[test]
    fn builds_one_command_for_all_changes() {
        let outputs = parse(FIXTURE).unwrap();
        let changes = vec![
            OutputChange {
                name: "DP-2".into(),
                mode: Some(Mode::new(3840, 2160, 60.0)),
                scale: Some(1.25),
                vrr: Some(Vrr::Always),
                hdr: Some(true),
                bit_depth: Some(10),
                primary: Some(true),
                ..Default::default()
            },
            OutputChange {
                name: "eDP-1".into(),
                position: Some(Position { x: 0, y: 360 }),
                rotation: Some(Rotation::Left),
                ..Default::default()
            },
        ];
        assert_eq!(
            arguments(&changes, &outputs),
            [
                "output.DP-2.mode.7",
                "output.DP-2.scale.1.25",
                "output.DP-2.vrrpolicy.always",
                "output.DP-2.hdr.enable",
                "output.DP-2.wcg.enable",
                "output.DP-2.maxbpc.10",
                "output.DP-2.priority.100",
                "output.DP-2.primary",
                "output.eDP-1.position.0,360",
                "output.eDP-1.rotation.left",
            ]
        );
        let off =
            vec![OutputChange { name: "eDP-1".into(), enabled: Some(false), scale: Some(2.0), ..Default::default() }];
        assert_eq!(arguments(&off, &outputs), ["output.eDP-1.disable"]);
        // nobody touched Plasma's screen settings yet
        let mut fresh = parse(FIXTURE).unwrap();
        (fresh[0].1.priority, fresh[1].1.priority) = (0, 1);
        let off = [OutputChange { name: "DP-2".into(), enabled: Some(false), ..Default::default() }];
        assert_eq!(
            arguments(&off, &fresh),
            ["output.eDP-1.priority.100", "output.eDP-1.primary", "output.DP-2.disable"]
        );
    }

    #[test]
    fn a_duplicate_is_known_and_never_the_main_screen() {
        // DP-2, the main one, shows what the laptop screen does
        let twin = |on: bool| {
            let mut config: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
            let outputs = config["outputs"].as_array_mut().unwrap();
            let laptop = outputs.iter_mut().find(|o| o["name"] == "eDP-1").unwrap();
            (laptop["priority"], laptop["enabled"]) = (2.into(), on.into());
            let id = laptop["id"].clone();
            let dp = outputs.iter_mut().find(|o| o["name"] == "DP-2").unwrap();
            (dp["priority"], dp["enabled"], dp["replicationSource"]) = (1.into(), true.into(), id);
            let screens = parse(&config.to_string()).unwrap();
            let about = |name: &str| {
                let (screen, _) = screens.iter().find(|(o, _)| o.name == name).unwrap();
                (screen.primary, screen.mirror_of.clone())
            };
            [about("eDP-1"), about("DP-2")]
        };
        assert_eq!(twin(true), [(true, None), (false, Some("eDP-1".into()))]);
        // the one it showed is off: an ordinary screen
        assert_eq!(twin(false), [(false, None), (true, None)]);
    }

    #[test]
    fn games_go_to_the_main_screen_once_it_is_picked() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeExec::new().on("busctl", ""));
        let kde = Kde::new(fake.clone(), PathBuf::from("/nonexistent"));
        kde.send_games_to_main().unwrap();
        assert!(fake.calls().is_empty());

        let kde = kde.with_scripts(dir.path().to_path_buf());
        kde.send_games_to_main().unwrap();
        let script = dir.path().join(SCRIPT);
        let about: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(script.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(about["KPlugin"]["Id"], SCRIPT);
        assert_eq!(about["KPlugin"]["EnabledByDefault"], true);
        assert!(script.join("contents/code/main.js").is_file());
        // already there at the next login: KWin is left alone
        kde.send_games_to_main().unwrap();
        let asked: Vec<String> = fake.calls().iter().map(|(_, args)| args[5..].join(" ")).collect();
        let main = script.join("contents/code/main.js");
        let load = format!("loadScript ss {} {SCRIPT}", main.display());
        assert_eq!(asked, [format!("unloadScript s {SCRIPT}"), load, "start".into()]);
    }

    #[test]
    fn scale_is_written_without_trailing_zeros() {
        assert_eq!(format_scale(1.0), "1");
        assert_eq!(format_scale(1.5), "1.5");
        assert_eq!(format_scale(1.25), "1.25");
        assert_eq!(format_scale(1.175), "1.175");
    }

    #[test]
    fn reads_profile_source_through_colour_codes() {
        let text = "\u{1b}[01;32mOutput: \u{1b}[0;0m1 eDP-1 a1b2\n\t\u{1b}[01;33mColor profile source: \u{1b}[0;0mEDID\n\
                    \u{1b}[01;32mOutput: \u{1b}[0;0m2 DP-2 c3d4\n\t\u{1b}[01;33mICC profile: \u{1b}[0;0mnone\n\t\u{1b}[01;33mColor profile source: \u{1b}[0;0msRGB\n";
        assert_eq!(
            parse_profile_sources(text),
            [("eDP-1".to_string(), "EDID".to_string()), ("DP-2".to_string(), "sRGB".to_string())]
        );
    }

    #[test]
    fn kwin_refusal_becomes_an_error() {
        let refused = Out {
            status: 0,
            stdout: "applying config failed! Failed to load the ICC profile\n".into(),
            stderr: String::new(),
        };
        let error = check(&refused).unwrap_err().to_string();
        assert!(error.contains("Failed to load the ICC profile"), "{error}");
        assert!(check(&Out::default()).is_ok());
        let wrong = Out {
            status: 0,
            stdout: String::new(),
            stderr: "kscreen.doctor: Wrong input: only allowed values…\n".into(),
        };
        assert!(check(&wrong).is_err());
    }

    #[test]
    fn wide_colors_go_with_hdr() {
        // no wide gamut on the laptop screen: never asked
        let outputs = parse(FIXTURE).unwrap();
        let hdr = |name: &str| [OutputChange { name: name.into(), hdr: Some(false), ..Default::default() }];
        assert_eq!(arguments(&hdr("eDP-1"), &outputs), ["output.eDP-1.hdr.disable"]);
        assert_eq!(arguments(&hdr("DP-2"), &outputs), ["output.DP-2.hdr.disable", "output.DP-2.wcg.disable"]);

        // what an older version of ours left, put right once
        let repair = |json: String| {
            let fake = Arc::new(FakeExec::new().on("kscreen-doctor", &json));
            Kde::new(fake.clone(), PathBuf::from("/nonexistent")).repair().unwrap();
            fake.calls().into_iter().skip(1).flat_map(|(_, args)| args).collect::<Vec<_>>()
        };
        assert!(repair(FIXTURE.into()).is_empty());
        assert_eq!(repair(FIXTURE.replace("\"hdr\": false", "\"hdr\": true")), ["output.DP-2.wcg.enable"]);
        assert_eq!(repair(FIXTURE.replace("\"wcg\": false", "\"wcg\": true")), ["output.DP-2.wcg.disable"]);
    }

    #[test]
    fn sets_and_restores_profiles() {
        let fake = Arc::new(FakeExec::new().on("kscreen-doctor", FIXTURE));
        let kde = Kde::new(fake.clone(), PathBuf::from("/nonexistent"));
        kde.set_profile(
            "DP-2",
            &ProfileState {
                icc: Some("/home/j/.local/share/icc/last1-panel-DP-2.icc".into()),
                source: Some("ICC".into()),
            },
        )
        .unwrap();
        kde.set_profile("DP-2", &ProfileState { icc: None, source: Some("sRGB".into()) }).unwrap();
        let calls = fake.calls();
        assert_eq!(
            calls[0].1,
            [
                "output.DP-2.iccprofile./home/j/.local/share/icc/last1-panel-DP-2.icc",
                "output.DP-2.colorProfileSource.ICC"
            ]
        );
        assert_eq!(calls[1].1, ["output.DP-2.iccprofile.", "output.DP-2.colorProfileSource.sRGB"]);
    }
}
