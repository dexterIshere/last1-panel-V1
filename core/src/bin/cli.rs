//! last1-panel-cli: everything that runs without the window.
//!
//!   last1-panel-cli run <game command…>      game launcher (Steam launch option
//!                                            "$(last1-panel-cli run) %command%",
//!                                            where it first answers its own name)
//!   last1-panel-cli apply [--delay S]        reapply settings now
//!                                            (vibrance, color profiles)
//!   last1-panel-cli watch                    background service: reapplies
//!                                            settings at login and whenever a
//!                                            screen is plugged or woken up,
//!                                            tray icon, keeps the AppImage
//!                                            up to date
//!   last1-panel-cli give-back                put back what a game changed (cpu
//!                                            limit, fans, apps' cpu share), run
//!                                            by systemd when the service stops
//!   last1-panel-cli update                   update the AppImage now
//!   last1-panel-cli diagnostic [--json]      in-game performance, what's
//!                                            holding this PC back (text report,
//!                                            or JSON for go-to-linux)
//!   last1-panel-cli fix wrap-games           put our launch option on every
//!                                            Steam game while Steam is closed
//!                                            (go-to-linux)
//!   last1-panel-cli clip save|toggle         F8 / F9 (desktop shortcuts): keep
//!                                            the game's last minute, start or
//!                                            stop a video

use last1_panel_core::error::CoreResult;
use last1_panel_core::exec::SystemExec;
use last1_panel_core::games::launch::{self, Context};
use last1_panel_core::games::{smooth_motion, steam};
use last1_panel_core::i18n::{self, t};
use last1_panel_core::panel::Panel;
use last1_panel_core::settings::Settings;
use last1_panel_core::system::desktop;
use last1_panel_core::system::gpu::{self, SysPaths};
use last1_panel_core::update;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn main() -> ExitCode {
    i18n::init_from_env();
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "run") {
        start_anyway(std::env::args_os().skip(2).collect());
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("apply") => apply(&args[1..]),
        Some("watch") => watch(),
        // screens back as they were if nobody keeps the change (screen_trial.rs)
        Some("screens-guard") => match Panel::system().guard_trial() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("last1-panel-cli: {error}");
                ExitCode::FAILURE
            }
        },
        Some("give-back") => {
            game_power();
            ExitCode::SUCCESS
        }
        Some("update") => update_now(),
        Some("diagnostic") => {
            let report = Panel::system().performance_report();
            // --json is for go-to-linux, which sends it to last1.fun
            if args.get(1).is_some_and(|a| a == "--json") {
                println!("{}", serde_json::to_string(&report).expect("report serializes"));
            } else {
                print!("{}", report.text);
            }
            ExitCode::SUCCESS
        }
        Some("fix") if args.get(1).is_some_and(|a| a == "wrap-games") => wrap_games(),
        // F8 and F9, bound by the desktop (clip_keys.rs)
        Some("clip") => clip_key(args.get(1).map(String::as_str)),
        // called by gpu-screen-recorder for every saved video
        Some("clip-saved") => clip_saved(&args[1..]),
        // hyprland.conf to Lua (display/hypr_convert.rs), to stdout or a file.
        // Whatever didn't carry over goes to stderr
        Some("hypr-convert") => hypr_convert(&args[1..]),
        // for go-to-linux and Last1 Panel: dry-run the pending update on this
        // PC (exit 0 = fine, 3 = fine after the Lua conversion, 1 = held back),
        // then the conversion itself
        Some("update-check") => update_check(args.get(1).is_some_and(|a| a == "--json")),
        Some("hypr-migrate") => hypr_migrate(),
        _ => {
            eprintln!(
                "{}",
                t(
                    "Utilisation : last1-panel-cli run <commande du jeu…> | apply [--delay secondes] | watch | update | diagnostic [--json] | fix wrap-games",
                    "Usage: last1-panel-cli run <game command…> | apply [--delay seconds] | watch | update | diagnostic [--json] | fix wrap-games",
                )
            );
            ExitCode::from(2)
        }
    }
}

fn update_check(json: bool) -> ExitCode {
    use last1_panel_core::system::update_check::{self, Verdict};
    let exec = SystemExec { timeout: Duration::from_secs(600), ..SystemExec::default() };
    let check = update_check::check_now(&exec);
    if json {
        println!("{}", serde_json::to_string(&check).unwrap_or_default());
    }
    match check.verdict {
        Verdict::Ok => ExitCode::SUCCESS,
        Verdict::NeedsConversion => {
            if !json {
                println!(
                    "{}",
                    t(
                        "Passe une fois la configuration Hyprland convertie en Lua.",
                        "Passes once the Hyprland configuration is converted to Lua."
                    )
                );
            }
            ExitCode::from(3)
        }
        Verdict::Blocked { reasons } => {
            if !json {
                eprintln!("{}", update_check::why(&reasons));
            }
            ExitCode::from(1)
        }
        Verdict::Untried { reason } => {
            if !json {
                eprintln!("{}", update_check::why(&[reason]));
            }
            ExitCode::from(1)
        }
    }
}

fn hypr_migrate() -> ExitCode {
    use last1_panel_core::display::hypr_migrate;
    use last1_panel_core::system::update_check;
    let exec = SystemExec { timeout: Duration::from_secs(120), ..SystemExec::default() };
    let home = last1_panel_core::paths::home_dir();
    if !hypr_migrate::needed(&home.join(".config/hypr")) {
        return ExitCode::SUCCESS;
    }
    let root = update_check::work_dir().join("root");
    match hypr_migrate::migrate(&exec, &home, root.join("usr/bin/Hyprland").exists().then_some(root.as_path())) {
        Ok(done) => {
            println!("{}", done.lua.display());
            for script in done.scripts {
                println!("{}", script.display());
            }
            ExitCode::SUCCESS
        }
        Err(reasons) => {
            for reason in reasons {
                eprintln!("{reason}");
            }
            ExitCode::from(1)
        }
    }
}

/// `hypr-convert <hyprland.conf> [out.lua]`. Exits 0 if everything carried
/// over, 1 if some lines didn't (they get listed), 2 if unreadable.
fn hypr_convert(args: &[String]) -> ExitCode {
    use last1_panel_core::display::{hypr_conf, hypr_convert};
    // --verify: same as the migration, the output goes through the installed
    // Hyprland (unknown keys dropped)
    let verify = args.first().is_some_and(|a| a == "--verify");
    let args = if verify { &args[1..] } else { args };
    let Some(input) = args.first() else {
        eprintln!("last1-panel-cli hypr-convert [--verify] <hyprland.conf> [out.lua]");
        return ExitCode::from(2);
    };
    let config = hypr_conf::Config::read(std::path::Path::new(input), &last1_panel_core::paths::home_dir());
    if config.files.is_empty() {
        eprintln!("{}", config.problems.join("\n"));
        return ExitCode::from(2);
    }
    let mut conversion = hypr_convert::convert(&config);
    if verify {
        let Some(out) = args.get(1) else { return ExitCode::from(2) };
        let exec = SystemExec { timeout: Duration::from_secs(60), ..SystemExec::default() };
        match last1_panel_core::display::hypr_migrate::write_verified(
            &exec,
            None,
            std::path::Path::new(out),
            &conversion.lua,
        ) {
            Ok((text, notes)) => {
                conversion.lua = text;
                conversion.notes.extend(notes);
            }
            Err(errors) => {
                eprintln!("Hyprland refuse la conversion :\n{errors}");
                return ExitCode::from(1);
            }
        }
    }
    for note in &conversion.notes {
        eprintln!("changé : {note}");
    }
    match args.get(1) {
        Some(out) => {
            if let Err(error) = std::fs::write(out, &conversion.lua) {
                eprintln!("{out} : {error}");
                return ExitCode::from(2);
            }
        }
        None => print!("{}", conversion.lua),
    }
    for line in config.problems.iter().chain(&conversion.skipped) {
        eprintln!("non repris : {line}");
    }
    if config.problems.is_empty() && conversion.skipped.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

/// From now on the game starts, whatever happens while we get it ready: if we crash (the
/// hook runs before the abort) or something doesn't answer (disk, tool, graphics card
/// waking up), it starts the way Steam asked, without our settings.
fn start_anyway(command: Vec<OsString>) {
    let game = move || {
        if let Some((program, args)) = command.split_first() {
            let error = Command::new(program).args(args).exec();
            eprintln!("last1-panel-cli: {}: {error}", program.display());
        }
    };
    let late = game.clone();
    std::thread::spawn(move || {
        std::thread::sleep(READY_WITHIN);
        eprintln!("last1-panel-cli: still not ready, starting the game without our settings");
        late();
    });
    let message = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        message(panic);
        game();
    }));
}

/// Getting a game ready takes well under a second.
const READY_WITHIN: Duration = Duration::from_secs(10);

/// Starts the game with our settings. The game always starts, if the
/// settings can't be read it just runs as is.
fn run(command: &[String]) -> ExitCode {
    let Some((program, rest)) = command.split_first() else {
        // the launch option asks who starts the game (games/steam.rs)
        if let Some(answer) = std::env::args().next().and_then(|name| steam::answer(&name)) {
            println!("{answer}");
        }
        return ExitCode::SUCCESS;
    };

    let settings = Settings::load();
    let profile = match launch::steam_app_id(|name| std::env::var(name).ok()) {
        Some(id) => settings.games.per_game.get(&id).cloned().unwrap_or_default().merged_over(&settings.games.global),
        None => settings.games.global.clone(),
    };
    let gpus = gpu::detect(&SysPaths::default());
    let proton = launch::is_proton(command);
    let tools = launch::working_aids(
        &SystemExec { timeout: Duration::from_secs(5), ..SystemExec::default() },
        last1_panel_core::system::game_context::on_battery(std::path::Path::new("/sys")),
    );

    // smooth motion only where it actually works (games/smooth_motion.rs)
    let smooth = smooth_motion_decision(command, proton, &profile, &gpus, &tools);

    // screens as Steam's desktop sees them (hyprctl, kscreen-doctor), auto HDR
    // and frame generation follow them
    let outputs = Panel::session().outputs().unwrap_or_default();

    // MangoHud measuring. Where it slows the game down (NVIDIA, MangoHud
    // before 0.8.5) only one run in five (games/measure.rs)
    let logs = game_logs();
    let mut skip_measure = false;
    let mut mangohud_hides_logging = false;
    let mut measure_line = None;
    if logs.is_some() && tools.iter().any(|tool| tool == "mangohud") {
        use last1_panel_core::games::measure;
        let exec = SystemExec { timeout: Duration::from_secs(5), ..SystemExec::default() };
        let version = measure::installed_version(&exec);
        mangohud_hides_logging = measure::hides_while_logging(version);
        let shown = version.map_or_else(|| "?".to_string(), |(a, b, c)| format!("{a}.{b}.{c}"));
        measure_line = Some(if measure::costly(&gpus, version) {
            let game = measure::turn_name(launch::steam_app_id(|name| std::env::var(name).ok()), command);
            skip_measure = !measure::take_turn(&last1_panel_core::paths::measure_turns_file(), &game);
            format!("{} (MangoHud {shown})", if skip_measure { "skipped" } else { "1-in-5" })
        } else {
            format!("every (MangoHud {shown})")
        });
    }

    let context = Context {
        proton,
        smooth_motion: smooth.is_ok(),
        tools,
        logs,
        skip_measure,
        mangohud_hides_logging,
        hdr_screen: outputs.iter().any(|output| output.enabled && output.hdr == Some(true)),
        main_screen: settings.main_screen(&outputs).map(|output| output.name.clone()),
        ..Context::default()
    }
    .with_gpus(&gpus);
    let mut plan = launch::plan(&profile, &context);

    // game color profile, only in its own window (vkBasalt). If that fails the
    // game just gets the screen's colors
    if let Some(color) = profile.color_profile.as_deref().and_then(|id| settings.color_profile(id)) {
        match last1_panel_core::color::lut::game_environment(&settings, &outputs, color) {
            Ok(vars) => plan.env.extend(vars),
            Err(error) => eprintln!("last1-panel-cli: color profile: {error}"),
        }
    }
    let mut env = plan.environment(|name| std::env::var(name).ok());

    // MangoHud turned on by the player (GOverlay, MANGOHUD_CONFIG=read_cfg…):
    // their file and options plus our measuring keys last, instead of
    // read_cfg (games/launch.rs)
    let user_env = std::env::var("MANGOHUD_CONFIG").unwrap_or_default();
    let reads_file = if user_env.trim().is_empty() {
        std::env::var("MANGOHUD").as_deref() == Ok("1")
    } else {
        user_env.split(',').any(|option| option.trim() == "read_cfg")
    };
    // player vars removed from the game env (ours replace them)
    let mut unset: Vec<String> = Vec::new();
    if reads_file && !plan.mangohud.is_empty() {
        let user_file = std::env::var_os("MANGOHUD_CONFIGFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| last1_panel_core::paths::user_config_dir().join("MangoHud/MangoHud.conf"));
        let user = std::fs::read_to_string(&user_file).unwrap_or_default();
        // next to the game logs (MangoHud already writes there, so the game can
        // reach it). ~/.cache/last1-panel can be owned by root
        let dir = last1_panel_core::paths::data_home().join("last1-panel");
        let merged = dir.join("mangohud.conf");
        let _ = std::fs::create_dir_all(&dir);
        match std::fs::write(&merged, launch::merged_mangohud_file(&user, &user_env, &plan.mangohud)) {
            Ok(()) => {
                env.retain(|(name, _)| name != "MANGOHUD_CONFIG" && name != "MANGOHUD_CONFIGFILE");
                env.push(("MANGOHUD_CONFIGFILE".into(), merged.display().to_string()));
                // their options are in the file now, so their MANGOHUD_CONFIG
                // (no_display) must not reach the game
                unset.push("MANGOHUD_CONFIG".into());
            }
            // logged in the last launch (diagnostic), read_cfg stays
            Err(error) => env.push(("LAST1_MANGOHUD_MERGE".into(), format!("{}: {error}", merged.display()))),
        }
    }

    // frame generation: on for testers unless the game setting or Smooth
    // Motion says otherwise, one log per run (summed up in the diagnostic and
    // the Games section)
    {
        use last1_panel_core::games::framegen;
        let data = last1_panel_core::paths::data_home();
        // smooth motion wanted but it won't work here: testers get ours
        // instead, unless they turned it off
        let mut fg_profile = profile.clone();
        if profile.smooth_motion == Some(true)
            && fg_profile.frame_generation.is_none()
            && matches!(smooth, Err(why) if why != smooth_motion::Why::Player)
        {
            fg_profile.frame_generation = Some(true);
        }
        let mut refresh_hz = None;
        let decision = framegen::decide(
            &fg_profile,
            framegen::tester(std::path::Path::new("/var/lib/gtl")),
            framegen::installed(&data),
            framegen::lsfg_installed(&data) || smooth_motion::lsfg_env(|name| std::env::var(name).ok()),
            framegen::smooth_motion(&env, |name| std::env::var(name).ok()),
        )
        .and_then(|()| {
            // no main screen (Hyprland): the game opens on the one in use
            refresh_hz = framegen::screen_refresh_hz(&outputs, || {
                use last1_panel_core::games::screen;
                let desktop = last1_panel_core::system::desktop::Desktop::detect();
                let exec = SystemExec { timeout: Duration::from_secs(2), ..SystemExec::default() };
                Some(screen::find(&exec, desktop, std::path::Path::new("/proc"), &outputs)?.screen)
            });
            framegen::room_for_more(refresh_hz)
        });
        let log = decision.ok().and_then(|()| {
            let game = std::env::var("SteamAppId").ok().filter(|id| !id.is_empty()).unwrap_or_else(|| {
                std::path::Path::new(program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            });
            framegen::new_log(&framegen::log_dir(&data), &game, update::now())
        });
        framegen::launch_environment(
            &mut env,
            |name| std::env::var(name).ok(),
            decision,
            log.as_deref(),
            framegen::under_gamescope(command),
            refresh_hz,
        );
        // the plan, read back from the game by the service, so the run report
        // can say if frame generation actually kicked in
        let planned = smooth_motion::planned(&smooth).or_else(|| decision.is_ok().then(|| "last1".to_string()));
        if let Some(planned) = planned {
            env.push((smooth_motion::PLANNED.into(), planned));
        }
    }

    log_launch(command, &env, &plan.wrappers, measure_line.as_deref());

    let mut full: Vec<&String> = plan.wrappers.iter().collect();
    full.push(program);
    full.extend(rest);
    // frame generation layer settings are never inherited, only ours count
    let inherited: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| name.starts_with("LAST1_FG_") && !env.iter().any(|(ours, _)| ours == name))
        .chain(unset)
        .collect();
    let command_for = |program: &str, args: &[&String]| {
        let mut cmd = Command::new(program);
        cmd.args(args).envs(env.iter().map(|(k, v)| (k, v)));
        for name in &inherited {
            cmd.env_remove(name);
        }
        cmd
    };

    let error = command_for(full[0], &full[1..]).exec();
    // a chained tool is missing, run the game alone with our vars
    eprintln!("last1-panel-cli: {error}");
    let rest_refs: Vec<&String> = rest.iter().collect();
    let error = command_for(program, &rest_refs).exec();
    eprintln!("last1-panel-cli: {program}: {error}");
    ExitCode::from(127)
}

/// Smooth Motion for this launch: player wants it and the card, driver, layer
/// and game can all handle it. Otherwise why not.
fn smooth_motion_decision(
    command: &[String],
    proton: bool,
    profile: &last1_panel_core::games::profile::GameProfile,
    gpus: &[gpu::Gpu],
    tools: &[String],
) -> Result<String, smooth_motion::Why> {
    use last1_panel_core::games::framegen;
    let var = |name: &str| std::env::var(name).ok();
    let on = |v: &str| !v.trim().is_empty() && v.trim() != "0";
    let mut facts = smooth_motion::Launch {
        wanted: profile.smooth_motion == Some(true),
        player: var(smooth_motion::ENABLE).map(|v| on(&v)),
        ..Default::default()
    };
    if !facts.wanted || facts.player.is_some() {
        return smooth_motion::decide(&facts);
    }

    let data = last1_panel_core::paths::data_home();
    let layer =
        smooth_motion::layer_library(&smooth_motion::implicit_layer_dirs(&data), smooth_motion::LAYER).is_some();
    let pc = smooth_motion::pc_supports(gpu::games_gpu(gpus), layer);
    let binary = smooth_motion::game_binary(command, proton);
    facts.bits = binary.as_deref().and_then(smooth_motion::binary_bits);
    facts.gamescope = framegen::under_gamescope(command);
    facts.wined3d = proton && var("PROTON_USE_WINED3D").is_some_and(|v| on(&v));
    facts.native_fps_limit =
        !proton && profile.fps_limit.is_some_and(|fps| fps > 0) && tools.iter().any(|t| t == "mangohud");
    // lsfg-vk env vars, its layer can live outside the dirs we read
    facts.lsfg = smooth_motion::lsfg_env(var)
        || framegen::lsfg_installed(&data)
            && smooth_motion::lsfg_targets(&last1_panel_core::paths::user_config_dir(), var, binary.as_deref());
    if let Ok(driver) = &pc {
        let program = binary.as_deref().and_then(|b| b.file_name()).map(|n| n.to_string_lossy().into_owned());
        facts.failed_before = smooth_motion::failed_before(
            &last1_panel_core::paths::game_logs_dir(),
            launch::steam_app_id(var),
            program.as_deref(),
            driver,
        );
    }
    facts.pc = Some(pc);
    smooth_motion::decide(&facts)
}

/// Puts our launch option on every installed Steam game, every account,
/// without ever closing Steam. go-to-linux calls it at boot and while Steam is
/// closed. Prints how many options changed. Exits 0 when done or nothing to do,
/// 3 if Steam is running (nothing written), 1 on error.
fn wrap_games() -> ExitCode {
    let proc_dir = std::path::Path::new("/proc");
    let nothing = |why: String| {
        eprintln!("{why}");
        println!("0");
        ExitCode::SUCCESS
    };
    let Some(root) = steam::find_root(&last1_panel_core::paths::home_dir()) else {
        return nothing(t("Steam n'est pas installé : rien à faire.", "Steam is not installed: nothing to do."));
    };
    if steam::is_flatpak(&root) {
        return nothing(t(
            "Steam est en Flatpak : un jeu ne pourrait pas lancer Last1 Panel depuis son bac à sable.",
            "Steam is a Flatpak: a game could not start Last1 Panel from its sandbox.",
        ));
    }
    if steam::local_configs(&root).is_empty() {
        return nothing(t(
            "Aucun compte Steam sur ce PC : rien à faire.",
            "No Steam account on this PC: nothing to do.",
        ));
    }
    if steam::is_running(proc_dir) {
        eprintln!("{}", t("Steam est lancé : rien n'est écrit.", "Steam is running: nothing is written."));
        return ExitCode::from(3);
    }

    let ids: Vec<u32> = steam::installed_games(&root).iter().map(|game| game.app_id).collect();
    match steam::set_wrapped(&root, proc_dir, &ids, true) {
        Ok(changed) => {
            println!("{changed}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("last1-panel-cli fix wrap-games : {error}");
            ExitCode::FAILURE
        }
    }
}

/// Game measure dir, created if needed, keeps the last 30 logs.
fn game_logs() -> Option<String> {
    let dir = last1_panel_core::paths::game_logs_dir();
    std::fs::create_dir_all(&dir).ok()?;
    last1_panel_core::system::sessions::prune(&dir, 30);
    dir.to_str().map(str::to_string)
}

/// Writes the last launch to ~/.cache/last1-panel/last-launch.txt, handy to
/// check what a game actually got. `measure` ends up as `LAST1_MEASURE=…`.
fn log_launch(command: &[String], env: &[(String, String)], wrappers: &[String], measure: Option<&str>) {
    let file = last1_panel_core::paths::last_launch_file();
    let mut text = format!("SteamAppId={}\n", std::env::var("SteamAppId").unwrap_or_default());
    // which binary launched the game. An old copy ahead of the package one in
    // PATH was skipping fixes on a tester's PC (11/2026)
    text.push_str(&format!(
        "LAST1_PANEL_CLI={} {}\n",
        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        update::RELEASE.unwrap_or(env!("CARGO_PKG_VERSION"))
    ));
    for (name, value) in env {
        text.push_str(&format!("{name}={value}\n"));
    }
    if let Some(measure) = measure {
        text.push_str(&format!("{}={measure}\n", last1_panel_core::games::measure::LAUNCH_KEY));
    }
    text.push_str(&format!("{}\n", wrappers.iter().chain(command).cloned().collect::<Vec<_>>().join(" ")));
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, text);
}

fn apply(args: &[String]) -> ExitCode {
    if let Some(index) = args.iter().position(|a| a == "--delay")
        && let Some(seconds) = args.get(index + 1).and_then(|s| s.parse::<u64>().ok())
    {
        std::thread::sleep(Duration::from_secs(seconds.min(60)));
    }
    if apply_until_ready(10, false) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Reapplies settings. A screen the desktop hasn't turned on yet (right after
/// login, or on wake) gets retried every 3s.
fn apply_until_ready(tries: u32, playing: bool) -> bool {
    for attempt in 1..=tries {
        let problems = Panel::session().apply_saved(playing);
        if problems.is_empty() {
            return true;
        }
        if attempt == tries {
            for problem in &problems {
                eprintln!("last1-panel-cli: {problem}");
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    false
}

#[derive(Clone, Copy, PartialEq)]
enum Plugged {
    Screen,
    Input,
}

/// The player's screens and mice, kept as they were set. Whatever writes a file
/// or redraws the screen waits for the end of the game.
#[derive(Default)]
struct Kept {
    repaired: bool,
    /// Something to do again once out of the game.
    waiting: bool,
    /// monitors.conf when we were last done with it: go-to-linux writes it at
    /// login and Windows+P whenever, without the colors.
    screens_file: Option<std::time::SystemTime>,
}

impl Kept {
    fn screens_file() -> Option<std::time::SystemTime> {
        let file = last1_panel_core::paths::user_config_dir().join("hypr/monitors.conf");
        std::fs::metadata(file).and_then(|meta| meta.modified()).ok()
    }

    fn repair(&mut self) {
        match Panel::session().repair_screens() {
            Ok(()) => self.repaired = true,
            Err(error) => eprintln!("last1-panel-cli watch: {error}"),
        }
    }

    fn put_back(&mut self, what: Plugged, tries: u32) {
        let playing = in_game();
        if !playing && !self.repaired {
            self.repair();
        }
        if what == Plugged::Screen {
            // pointer gets reapplied with the rest
            let ready = apply_until_ready(tries, playing);
            // desktop not answering yet the first time
            if ready && !playing && !self.repaired {
                self.repair();
            }
            self.screens_file = Self::screens_file();
        } else if let Err(error) = Panel::session().reapply_pointer(playing) {
            eprintln!("last1-panel-cli watch: {error}");
        }
        self.waiting |= playing;
    }

    /// Every now and then: a change nobody answered (window and guard gone),
    /// what waited for the end of the game, a monitors.conf written elsewhere.
    fn catch_up(&mut self) {
        if last1_panel_core::screen_trial::pending(&last1_panel_core::paths::config_dir()) {
            if let Err(error) = Panel::session().watch_trial(std::time::SystemTime::now()) {
                eprintln!("last1-panel-cli watch: {error}");
            }
            return;
        }
        let rewritten = self.screens_file != Self::screens_file();
        if !(self.waiting || rewritten) || in_game() {
            return;
        }
        if self.waiting {
            self.waiting = false;
            self.put_back(Plugged::Screen, 1);
        } else {
            for problem in Panel::session().restore_colors() {
                eprintln!("last1-panel-cli watch: {problem}");
            }
            self.screens_file = Self::screens_file();
        }
    }
}

fn in_game() -> bool {
    last1_panel_core::games::running::find(std::path::Path::new("/proc")).is_some()
}

/// Between two looks at what waits (`Kept::catch_up`).
const CATCH_UP: Duration = Duration::from_secs(15);

/// Background service (last1-panel-apply.service). NVIDIA vibrance gets lost on
/// reboot and when a screen is replugged, so it's reapplied at login and on
/// every drm event (`udevadm monitor`). A freshly plugged mouse gets its saved
/// accel and sensitivity back (input subsystem). Also runs the tray icon.
fn watch() -> ExitCode {
    if update::enabled() {
        std::thread::spawn(propose_updates);
    }
    // updated since last time: what's new, in three lines
    if let Some(news) = last1_panel_core::release_notes::on_start(
        &last1_panel_core::paths::cache_dir(),
        last1_panel_core::release_notes::EMBEDDED,
        update::RELEASE.unwrap_or(env!("CARGO_PKG_VERSION")),
    ) {
        let lines: Vec<String> = news.notes.iter().take(3).map(|note| format!("• {}", note.text())).collect();
        let more = if news.notes.len() > 3 {
            t("\nLa suite dans Last1 Panel.", "\nMore in Last1 Panel.")
        } else {
            String::new()
        };
        desktop::notify(&format!(
            "{}\n{}{more}",
            t(
                &format!("Last1 Panel est à jour ({}) :", news.version),
                &format!("Last1 Panel is up to date ({}):", news.version)
            ),
            lines.join("\n")
        ));
    }
    std::thread::spawn(keep_hyprland_config);
    std::thread::spawn(restart_fans);
    drop_shadowing_cli();
    std::thread::spawn(forget_shared_reports);
    std::thread::spawn(watch_updates);
    std::thread::spawn(watch_shaders);
    std::thread::spawn(watch_own_update);
    std::thread::spawn(watch_game);
    std::thread::spawn(clips);
    std::thread::spawn(keep_main_screen);
    let tray = last1_panel_core::tray::spawn();
    std::thread::sleep(Duration::from_secs(3));
    // change left on screen by a power cut or a restart of this service
    if let Err(error) = Panel::session().guard_trial() {
        eprintln!("last1-panel-cli watch: {error}");
    }
    let mut kept = Kept::default();
    kept.put_back(Plugged::Screen, 20);

    let child = Command::new("udevadm")
        .args(["monitor", "--kernel", "--subsystem-match=drm", "--subsystem-match=input"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        eprintln!("last1-panel-cli watch: no udevadm, settings applied only once");
        // tray icon stays up
        loop {
            std::thread::sleep(CATCH_UP);
            kept.catch_up();
        }
    };
    let (events, received) = mpsc::channel();
    let stdout = child.stdout.take().expect("stdout is piped");
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            // KERNEL[…] change /devices/…/drm/card1 (drm)
            let event = if line.ends_with("(drm)") && line.contains(" change ") {
                Plugged::Screen
            } else if line.ends_with("(input)") && line.contains(" add ") {
                Plugged::Input
            } else {
                continue;
            };
            if events.send(event).is_err() {
                break;
            }
        }
    });
    loop {
        let mut plugged = match received.recv_timeout(CATCH_UP) {
            Ok(first) => first,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                kept.catch_up();
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // one plug fires a bunch of events, wait until they settle
        while let Ok(event) = received.recv_timeout(Duration::from_secs(2)) {
            if event == Plugged::Screen {
                plugged = event;
            }
        }
        kept.put_back(plugged, 5);
        if plugged == Plugged::Screen {
            tray.screens_changed();
        }
    }
    let _ = child.kill();
    ExitCode::SUCCESS
}

/// Games open on the main screen, once the player picked one: X11's is lost when
/// Xwayland restarts or when that screen is unplugged (Hyprland), KWin has to ask
/// what's a game. Nobody picked one: nothing is even asked.
fn keep_main_screen() {
    loop {
        // not picked yet, or the desktop isn't there yet, or just went away
        let _ = Panel::keep_main_screen();
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// `clip save` (F8) or `clip toggle` (F9), run by the desktop shortcut: the
/// key goes to the session service, which owns the recorder, or F9 to Vice
/// when Vice does the clips.
fn clip_key(word: Option<&str>) -> ExitCode {
    use last1_panel_core::clips;
    let Some(key) = word.and_then(clips::Key::from_word) else {
        eprintln!("{}", t("Utilisation : last1-panel-cli clip save|toggle", "Usage: last1-panel-cli clip save|toggle"));
        return ExitCode::from(2);
    };
    // Vice does the clips: it no longer reads the keyboard itself (go-to-linux
    // masks its udev rule), so its key, F9, goes to it. F8 has no use there.
    if clips::vice_in_use() {
        if key != clips::Key::Record {
            return ExitCode::SUCCESS;
        }
        let mut command = Command::new("vice");
        command.arg("clip").stdin(Stdio::null()).stdout(Stdio::null());
        last1_panel_core::exec::without_appimage_env(&mut command);
        return match command.status() {
            Ok(status) if status.success() => ExitCode::SUCCESS,
            Ok(_) => ExitCode::FAILURE,
            Err(error) => {
                eprintln!("last1-panel-cli clip: vice: {error}");
                ExitCode::FAILURE
            }
        };
    }
    match clips::send(&clips::socket_path(&clips::runtime_dir()), key) {
        Ok(()) => ExitCode::SUCCESS,
        // service not running (or no game): nothing to save
        Err(error) => {
            eprintln!("last1-panel-cli clip: {error}");
            ExitCode::FAILURE
        }
    }
}

/// F8 and F9 as desktop shortcuts (clip_keys.rs). Checked again every call: a Hyprland
/// reload drops runtime binds, the desktop may come up after the service.
fn bind_clip_keys(keys: &[last1_panel_core::clips::Key]) {
    use last1_panel_core::clip_keys::ClipKeys;
    let session = desktop::session_env();
    let lookup = |name: &str| session.get(name).cloned().or_else(|| std::env::var(name).ok());
    let desktop = desktop::Desktop::from_env(lookup);
    let exec = SystemExec { timeout: Duration::from_secs(60), env: session.clone().into_iter().collect() };
    let shortcuts = ClipKeys {
        exec: &exec,
        hypr_dir: last1_panel_core::paths::user_config_dir().join("hypr"),
        applications: last1_panel_core::paths::data_home().join("applications"),
        cli: last1_panel_core::paths::cli(),
    };
    if let Err(error) = shortcuts.ensure(desktop, keys) {
        eprintln!("last1-panel-cli watch: F8/F9: {error}");
    }
}

/// Game clips (clips.rs). gpu-screen-recorder keeps the last minute while a
/// game runs, F8 saves it, F9 starts or stops a recording. Stopped outside
/// games so nothing from the desktop gets kept.
fn clips() {
    use last1_panel_core::clip_recorder::GameClips;
    use last1_panel_core::clips::{self, Key};
    use last1_panel_core::games::{running, screen};
    use std::path::Path;
    use std::time::Instant;
    let (keys, pressed) = mpsc::channel();
    let socket = clips::socket_path(&clips::runtime_dir());
    // the recorder loop below keeps going even if the socket can't be set up
    std::thread::spawn(move || {
        while let Err(error) = clips::listen(&socket, keys.clone()) {
            eprintln!("last1-panel-cli watch: F8/F9: {}: {error}", socket.display());
            std::thread::sleep(Duration::from_secs(30));
        }
    });
    let script = last1_panel_core::paths::cache_dir().join("clip-saved.sh");
    write_clip_script(&script);
    let mut game = GameClips::new(clips::dir(&last1_panel_core::paths::home_dir()), script);
    // screens and their place on the desktop, asked once per game
    let mut outputs = None;
    let started = Instant::now();
    let mut check_at = started;
    let mut vice = false;
    let mut bound: &[Key] = &[];
    loop {
        match pressed.recv_timeout(Duration::from_secs(5)) {
            Ok(Key::Clip) => game.save(),
            Ok(Key::Record) => {
                if let Some(video) = game.video() {
                    desktop::notify(&video.text());
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let enabled = Settings::load().clips != Some(false) && clips::installed();
        let check = Instant::now() >= check_at;
        if check {
            vice = clips::vice_in_use();
        }
        let wanted = if vice && clips::vice_reads_keys(Path::new("/")) {
            &[]
        } else {
            last1_panel_core::clip_keys::wanted(enabled, vice)
        };
        if check || wanted != bound {
            bind_clip_keys(wanted);
            bound = wanted;
            // the desktop comes up in the first moments
            let settling = started.elapsed() < Duration::from_secs(120);
            check_at = Instant::now() + Duration::from_secs(if settling { 15 } else { 60 });
        }
        // Vice does the clips: nothing of ours
        if enabled && !vice && running::find(Path::new("/proc")).is_some() {
            game.follow(desktop::session_env, || {
                if !screen::several(Path::new("/sys")) {
                    return None;
                }
                let panel = Panel::session();
                let outputs = outputs.get_or_insert_with(|| panel.outputs().unwrap_or_default());
                screen::find(panel.exec.as_ref(), panel.desktop, Path::new("/proc"), outputs)
            });
        } else {
            game.stop();
            outputs = None;
        }
    }
}

/// What the recorder runs with each video it saves.
fn write_clip_script(script: &std::path::Path) {
    let cli = std::env::current_exe().unwrap_or_else(|_| "last1-panel-cli".into());
    if let Some(dir) = script.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(script, format!("#!/bin/sh\nexec '{}' clip-saved \"$@\"\n", cli.display()));
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o755));
}

/// A video was just saved: rename it after the game and tell the player.
fn clip_saved(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else { return ExitCode::from(2) };
    let game = last1_panel_core::panel::last_game_name().unwrap_or_default();
    let stamp = Command::new("date")
        .arg("+%Y-%m-%d %H-%M-%S")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    let saved = last1_panel_core::clips::rename_saved(std::path::Path::new(path), &game, &stamp);
    let name = saved.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    desktop::notify(&if args.get(1).is_some_and(|kind| kind == "replay") {
        t(&format!("Clip enregistré : {name}"), &format!("Clip saved: {name}"))
    } else {
        t(&format!("Vidéo enregistrée : {name}"), &format!("Video saved: {name}"))
    });
    ExitCode::SUCCESS
}

/// Waits for the current game to end, so background jobs hitting the disk or
/// network never land mid-game.
fn wait_for_no_game() {
    while in_game() {
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Fans an older version of ours let the player stop for good, handed back to
/// the card. LACT can start after us.
fn restart_fans() {
    use last1_panel_core::tuning::lact::Lact;
    for _ in 0..10 {
        match Lact::connect().and_then(|lact| lact.restart_fans()) {
            Ok(cards) => {
                for card in cards {
                    eprintln!("last1-panel-cli: {card}: fans were stopped, back to automatic");
                }
                return;
            }
            Err(_) => std::thread::sleep(Duration::from_secs(30)),
        }
    }
}

/// Package install (go-to-linux): an old AppImage could leave a copy of the CLI
/// in ~/.local/bin, ahead of /usr/bin in PATH, and Steam launched games with it
/// (`command -v last1-panel-cli`) so no fix ever got through. We remove it, the
/// AppImage window stays.
fn drop_shadowing_cli() {
    if !update::is_package() {
        return;
    }
    let stale = last1_panel_core::paths::home_dir().join(".local/bin/last1-panel-cli");
    let target = std::fs::canonicalize(&stale).ok();
    if stale.symlink_metadata().is_ok() && !target.is_some_and(|t| t.starts_with("/usr/bin")) {
        match std::fs::remove_file(&stale) {
            Ok(()) => eprintln!("last1-panel-cli: removed old copy {} (the package one is used)", stale.display()),
            Err(error) => eprintln!("last1-panel-cli: {}: {error}", stale.display()),
        }
    }
}

/// Keeps the player's config working on Hyprland 0.57, which only reads Lua,
/// whatever updated it (go-to-linux, pacman, anything). Once 0.57 is installed
/// and hyprland.conf has no Lua twin (or Hyprland dropped its example config
/// instead), we convert it, check it with that Hyprland, write it, and reload
/// if that version is running. The Signal desktop is go-to-linux's job.
/// Deprecated settings from an older conversion get cleaned up at startup.
fn keep_hyprland_config() {
    use last1_panel_core::display::{hypr_migrate, hypr_overlay};
    use std::path::Path;
    use std::time::SystemTime;
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return };
    let hypr_dir = home.join(".config/hypr");
    let exec = SystemExec { timeout: Duration::from_secs(60), ..SystemExec::default() };
    let reload = || {
        // only a Hyprland that reads Lua, a 0.56 still running keeps
        // hyprland.conf until next login
        let running = last1_panel_core::display::hypr_health::running_version(&exec);
        let lua = running.is_some_and(|version| last1_panel_core::system::update_check::needs_lua(&version));
        lua && last1_panel_core::exec::Exec::run(&exec, "hyprctl", &["reload".to_string()]).is_ok_and(|o| o.success())
    };
    wait_for_no_game();
    let notes = hypr_migrate::tidy(&exec, &hypr_dir);
    if !notes.is_empty() {
        for note in &notes {
            eprintln!("last1-panel-cli: Hyprland: {note}");
        }
        let _ = reload();
    }
    // if Hyprland rejected the conversion, don't retry for the same version
    // (the window offers a button for that)
    let mut tried: Option<String> = None;
    // Signal desktop: go-to-linux writes its own Lua, we only step in if
    // nothing showed up after 10 minutes
    let mut lost_since: Option<std::time::Instant> = None;
    let failed = last1_panel_core::paths::hypr_restore_failed_file();
    // files the player's Signal changes were last worked out from
    let mut settled = None;
    loop {
        // a desktop reload would stutter in a game
        wait_for_no_game();
        // not during a pacman transaction, go-to-linux's hook sets up the Signal
        // desktop at the end of the one updating Hyprland
        let busy = std::path::Path::new("/var/lib/pacman/db.lck").exists();
        let lost = hypr_migrate::lost(&hypr_dir);
        lost_since = if lost { lost_since.or_else(|| Some(std::time::Instant::now())) } else { None };
        let signal = hypr_dir.join("gtl-machine.conf").exists();
        let waited = lost_since.is_some_and(|t| !signal || t.elapsed() >= Duration::from_secs(600));
        if !busy && lost && waited {
            let version = last1_panel_core::system::packages::installed_version(&exec, "hyprland");
            let lua_era = version.as_deref().is_some_and(last1_panel_core::system::update_check::needs_lua);
            // logged in on the example config, so its startup stuff (bar,
            // wallpaper…) never ran
            let on_example = last1_panel_core::display::hypr_lua::config_lost(&hypr_dir);
            if lua_era && tried != version {
                match hypr_migrate::restore(&exec, &home) {
                    Ok(done) => {
                        let _ = std::fs::remove_file(&failed);
                        eprintln!("last1-panel-cli: Hyprland: config converted to Lua ({})", done.lua.display());
                        for note in &done.notes {
                            eprintln!("last1-panel-cli: Hyprland: {note}");
                        }
                        if reload() && on_example {
                            // Hyprland's welcome app (opened for the example) isn't needed anymore
                            let _ = last1_panel_core::exec::Exec::run(
                                &exec,
                                "pkill",
                                &["-x".to_string(), "hyprland-welcome".to_string()],
                            );
                            for line in &done.start {
                                let _ = last1_panel_core::exec::Exec::run(
                                    &exec,
                                    "hyprctl",
                                    &["eval".to_string(), line.clone()],
                                );
                            }
                        }
                        desktop::notify(&t(
                            "Votre bureau a été repris pour la nouvelle version de Hyprland.",
                            "Your desktop was carried over to the new Hyprland version.",
                        ));
                    }
                    Err(errors) => {
                        eprintln!("last1-panel-cli: Hyprland: conversion rejected: {}", errors.join(" ; "));
                        // told on the Performance page (hypr_health::check)
                        let _ = std::fs::write(&failed, errors.join(" ; "));
                        tried = version;
                    }
                }
            }
        }
        // Signal desktop restored by go-to-linux: put the player's own settings
        // (wallpaper, shortcuts…) back on top, once go-to-linux is done
        let (installed, model) = (Path::new(hypr_overlay::INSTALLED_STOCK), Path::new(hypr_overlay::MODEL));
        let updating = hypr_overlay::updating(installed, Path::new(hypr_overlay::VERSION), SystemTime::now());
        if !busy && !updating && settled != Some(hypr_migrate::overlay_stamp(&home)) {
            match hypr_migrate::personal_overlay(&exec, &home, installed, model) {
                Some(Ok(overlay)) => {
                    for line in &overlay.skipped {
                        eprintln!("last1-panel-cli: Hyprland: personal setting not carried over: {line}");
                    }
                    if reload() && overlay.first {
                        for line in &overlay.start {
                            let _ = last1_panel_core::exec::Exec::run(
                                &exec,
                                "hyprctl",
                                &["eval".to_string(), line.clone()],
                            );
                        }
                    }
                    if overlay.first {
                        desktop::notify(&t(
                            "Vos réglages du bureau (fond d'écran, raccourcis…) sont revenus.",
                            "Your desktop settings (wallpaper, shortcuts…) are back.",
                        ));
                    }
                }
                Some(Err(errors)) => {
                    eprintln!("last1-panel-cli: Hyprland: personal settings rejected: {errors}");
                    let _ = std::fs::write(&failed, format!("réglages perso du bureau Signal : {errors}"));
                }
                None => {}
            }
            settled = Some(hypr_migrate::overlay_stamp(&home));
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// Package updates (system/packages.rs): `checkupdates` five minutes after
/// login, then every 6h, so the diagnostic knows right away about a newer GPU
/// driver.
fn watch_updates() {
    if last1_panel_core::exec::which("checkupdates").is_none() {
        return;
    }
    std::thread::sleep(Duration::from_secs(300));
    let cache = last1_panel_core::paths::cache_dir().join("updates.txt");
    loop {
        wait_for_no_game();
        let exec = SystemExec { timeout: Duration::from_secs(300), ..SystemExec::default() };
        last1_panel_core::system::packages::refresh(&exec, &cache);
        // dry-run desktop updates on this PC right away, outside games
        // (download and test), so the verdict is ready when the player opens
        // Last1 Panel or go-to-linux
        let exec = SystemExec { timeout: Duration::from_secs(600), ..SystemExec::default() };
        let _ = last1_panel_core::system::update_check::check_now(&exec);
        std::thread::sleep(Duration::from_secs(6 * 3600));
    }
}

/// Notices when Last1 Panel got updated by any route (notification, window
/// button, go-to-linux, pacman), meaning our own binary was replaced. Checked
/// every 30s.
fn watch_own_update() {
    use std::os::unix::fs::MetadataExt;
    let Ok(path) = std::fs::read_link("/proc/self/exe") else { return };
    let inode = || std::fs::metadata(&path).map(|meta| meta.ino()).ok();
    let started = inode();
    loop {
        std::thread::sleep(Duration::from_secs(30));
        if inode().is_some() && inode() != started {
            // give the update time to finish writing its files, and the game its
            // time to end: restarting would cut its clips
            std::thread::sleep(Duration::from_secs(5));
            wait_for_no_game();
            restart_after_update();
        }
    }
}

/// After an update: reopen the window on the new version, then exit with an
/// error so systemd restarts the service on the new binary.
fn restart_after_update() -> ! {
    let window = if update::is_package() {
        std::path::PathBuf::from(last1_panel_core::paths::SYSTEM_APP)
    } else {
        last1_panel_core::paths::user_appimage()
    };
    desktop::reopen_window(&window);
    std::process::exit(75);
}

/// What the running game gets from the pc: extra power, first place on the cpu
/// (system/game_power.rs). Making one gives back what a game cut short left.
fn game_power() -> last1_panel_core::system::game_power::GamePower {
    use last1_panel_core::paths;
    last1_panel_core::system::game_power::GamePower::new(
        std::path::Path::new("/"),
        &paths::game_logs_dir(),
        &paths::cache_dir(),
    )
}

/// During games. Every 20s it reads the GPUs' PCIe link (the driver can
/// narrow it at idle, so the diagnostic goes by the widest one seen in game).
/// Once a minute it records what MangoHud can't see around the game
/// (system/game_context.rs), next to its log.
fn watch_game() {
    use last1_panel_core::exec::SystemExec;
    use last1_panel_core::system::diagnostic::link_now;
    use last1_panel_core::system::{game_context, razer};
    let file = last1_panel_core::paths::pcie_in_game_file();
    let logs = last1_panel_core::paths::game_logs_dir();
    let sys = std::path::Path::new("/sys");
    let exec = SystemExec { timeout: Duration::from_secs(10), ..SystemExec::default() };
    let mut power = game_power();
    let gb = |bytes: u64| i18n::gb(format!("{:.1}", bytes as f64 / 1e9));
    use last1_panel_core::system::input_devices;
    let proc_dir = std::path::Path::new("/proc");
    let mut devices = input_devices::detect(proc_dir);
    let mut started = std::time::Instant::now();
    let mut playing = false;
    let mut tick: u32 = 0;
    // logs of finished matches: summed up once the PC has been out of games for a while
    let testers = last1_panel_core::games::framegen::tester(std::path::Path::new("/var/lib/gtl"));
    let (mut idle, mut logs_left) = (0u32, !testers);
    // what's eating the CPU during the game (system/cpu_users.rs)
    use last1_panel_core::system::cpu_users;
    let mut procs = cpu_users::snapshot(proc_dir);
    let mut procs_at = std::time::Instant::now();
    // per program: highest 20s usage and most processes seen
    let mut cpu_peak: std::collections::BTreeMap<String, (f64, usize)> = std::collections::BTreeMap::new();
    let mut steam_shaders = false;
    // current game log, so a new game started right after (Steam never seen
    // idle) starts from scratch
    let mut game_log: Option<std::path::PathBuf> = None;
    let mut memory_peak: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    // per card: widest and fastest link
    let mut best: std::collections::BTreeMap<String, (u32, Option<f64>)> = std::collections::BTreeMap::new();
    // frame generator libraries we can spot in the game
    let framegen_libs =
        last1_panel_core::games::smooth_motion::generator_libraries(&last1_panel_core::paths::data_home());
    loop {
        std::thread::sleep(Duration::from_secs(20));
        if last1_panel_core::games::running::find(proc_dir).is_none() {
            // keep the CPU snapshot fresh so the first in-game one covers 20s
            (procs, procs_at) = (cpu_users::snapshot(proc_dir), std::time::Instant::now());
            playing = false;
            game_log = None;
            power.give_back();
            idle += 1;
            if logs_left && idle > 6 {
                logs_left = last1_panel_core::system::sessions::empty_one_log(&logs);
            }
            continue;
        }
        (idle, logs_left) = (0, !testers);
        power.follow();
        // back-to-back games (ARC Raiders closed, Age of Empires IV started
        // within 20s) must not inherit the previous stats (ARC Raiders'
        // "GameThread 640 %" showed up in AoE IV's)
        let log_now = game_context::current_log(&logs);
        let next_game = matches!((&game_log, &log_now), (Some(was), Some(now)) if was != now);
        if log_now.is_some() {
            game_log = log_now;
        }
        if !playing || next_game {
            playing = true;
            cpu_peak.clear();
            steam_shaders = false;
            power.squeezed.clear();
            memory_peak.clear();
            best.clear();
            tick = 0;
            started = std::time::Instant::now();
            devices = input_devices::detect(proc_dir);
        }
        // mouse, keyboard or gamepad plugged in or out: log it in the run
        // report with the minute
        let now_devices = input_devices::detect(proc_dir);
        let changes = input_devices::changes(&devices, &now_devices);
        devices = now_devices;
        if !changes.is_empty()
            && let Some(log) = game_context::current_log(&logs)
        {
            let minute = (started.elapsed().as_secs_f64() / 6.0).round() / 10.0;
            let mut context = game_context::load(&log).unwrap_or_default();
            for change in changes {
                if context.input_changes.len() < 20 {
                    context.input_changes.push(format!("{minute} {change}"));
                }
            }
            game_context::save(&log, &context);
        }
        let now_procs = cpu_users::snapshot(proc_dir);
        let seconds = procs_at.elapsed().as_secs_f64();
        for (name, percent, count) in cpu_users::usage(&procs, &now_procs, seconds) {
            let peak = cpu_peak.entry(name).or_default();
            *peak = (peak.0.max(percent), peak.1.max(count));
        }
        // steam compiling shaders mid-game, the game goes first
        steam_shaders |= cpu_users::shaders_to_background(proc_dir, &now_procs);
        (procs, procs_at) = (now_procs, std::time::Instant::now());
        tick += 1;
        let gpus = gpu::detect(&SysPaths::default());
        for gpu in gpus.iter().filter(|g| g.discrete()) {
            if let Some((width, speed)) = link_now(sys, gpu) {
                let entry = best.entry(gpu.pci_slot.clone()).or_insert((width, speed));
                entry.0 = entry.0.max(width);
                entry.1 = match (entry.1, speed) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            }
        }
        let text: String = best
            .iter()
            .map(|(slot, (width, speed))| match speed {
                Some(speed) => format!("{slot} {width} {speed}\n"),
                None => format!("{slot} {width}\n"),
            })
            .collect();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&file, text);
        // once a minute: the run report, next to its log
        if tick % 3 == 1
            && let Some(log) = game_context::current_log(&logs)
        {
            let mut context = game_context::load(&log).unwrap_or_default();
            context.add(&game_context::sample(sys, &exec, &gpus));
            let mut users: Vec<(&String, &(f64, usize))> = cpu_peak.iter().collect();
            users.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
            // "xdg-desktop-portal-gtk ×2 48 %" means two processes with that name
            context.cpu_users = users
                .iter()
                .take(5)
                .map(|(name, (percent, count))| match count {
                    0 | 1 => format!("{name} {percent:.0} %"),
                    n => format!("{name} ×{n} {percent:.0} %"),
                })
                .collect();
            context.steam_shaders |= steam_shaders;
            let minute = game_context::minute_in(&log).unwrap_or(started.elapsed().as_secs_f64() / 60.0);
            if let Some(pages) = game_context::swap_ins(&std::fs::read_to_string("/proc/vmstat").unwrap_or_default()) {
                context.add_swap_in(minute, pages);
            }
            if let Some(game) = game_context::game_process(proc_dir, &log) {
                if let Some((rss, swap)) = game_context::game_memory(&game) {
                    context.add_game_memory(minute, rss, swap);
                }
                // frame generation: did the var reach the game, did the layer
                // load (games/smooth_motion.rs)?
                last1_panel_core::games::smooth_motion::observe(&mut context, &game, &framegen_libs);
            }
            let (zram, disk) = game_context::swap_used(&std::fs::read_to_string("/proc/swaps").unwrap_or_default());
            for (name, bytes) in last1_panel_core::system::background_memory::memory_users(proc_dir) {
                let peak = memory_peak.entry(name).or_default();
                *peak = (*peak).max(bytes);
            }
            let mut users: Vec<(&String, &u64)> = memory_peak.iter().collect();
            users.sort_by(|a, b| b.1.cmp(a.1));
            context.memory_users =
                users.iter().take(6).map(|(name, bytes)| format!("{name} {}", gb(**bytes))).collect();
            context.zram_used_max = Some(context.zram_used_max.unwrap_or(0.0).max(zram));
            context.swap_disk_max = Some(context.swap_disk_max.unwrap_or(0.0).max(disk));
            context.background_compressed =
                power.squeezed.iter().map(|(app, bytes)| format!("{app} {}", gb(*bytes))).collect();
            if let Some(laptop) = power.laptop.as_ref().filter(|_| !game_context::on_battery(sys)) {
                context.razer = Some(match (&power.razer_error, razer::state(laptop)) {
                    (Some(e), _) => t(&format!("refusé : {e}"), &format!("refused: {e}")),
                    (None, Ok(state)) => state,
                    (None, Err(e)) => t(&format!("illisible : {e}"), &format!("unreadable: {e}")),
                });
            }
            game_context::save(&log, &context);
        }
    }
}

/// Steam shader compiling (games/shaders.rs). Steam gets every core
/// (steam_dev.cfg), and the player is told when a compile drags on (games
/// stutter meanwhile) and when it stops, done or paused. Checked every 10s.
/// Steam sometimes chains two processes for one game, so it only counts as
/// stopped after 20s without one.
fn watch_shaders() {
    use last1_panel_core::games::{shaders, steam};
    use last1_panel_core::system::desktop::notify;
    struct Tracked {
        game: Option<String>,
        since: std::time::Instant,
        notified: bool,
        /// Last progress read (0 to 1).
        ratio: Option<f64>,
    }
    let name = |game: &Option<String>| game.clone().unwrap_or_else(|| t("un jeu", "a game"));
    let percent = |ratio: f64| (ratio * 100.0).floor() as u32;
    let mut current: Option<Tracked> = None;
    let mut absent = 0;
    let mut given = false;
    loop {
        let root = steam::find_root(&last1_panel_core::paths::home_dir());
        // every core for compiling, from the next Steam start
        if !given && let Some(root) = &root {
            given = true;
            if let Err(error) = shaders::give_cores(root, shaders::cores()) {
                eprintln!("last1-panel-cli watch: steam_dev.cfg: {error}");
            }
        }
        std::thread::sleep(Duration::from_secs(10));
        let precache = shaders::running(std::path::Path::new("/proc"), root.as_deref());
        let stopped = match (&precache, &current) {
            (Some(now), Some(tracked)) if tracked.game == now.game => None,
            (Some(_), Some(_)) => current.take(),
            (None, Some(_)) => {
                absent += 1;
                if absent >= 2 { current.take() } else { None }
            }
            _ => None,
        };
        if let Some(tracked) = stopped.filter(|tracked| tracked.notified) {
            let game = name(&tracked.game);
            notify(&match tracked.ratio {
                Some(ratio) if ratio < 0.95 => t(
                    &format!(
                        "Steam a interrompu la compilation des shaders de {game} ({} %) : il la reprendra plus tard.",
                        percent(ratio)
                    ),
                    &format!(
                        "Steam paused compiling the shaders of {game} ({} %): it will resume later.",
                        percent(ratio)
                    ),
                ),
                Some(_) => t(
                    &format!("Shaders de {game} prêts : Steam a fini, les jeux ne saccadent plus à cause de lui."),
                    &format!("{game} shaders ready: Steam is done, games no longer stutter because of it."),
                ),
                None => t(
                    &format!("Steam ne compile plus les shaders de {game}."),
                    &format!("Steam is no longer compiling the shaders of {game}."),
                ),
            });
        }
        let Some(now) = precache else { continue };
        absent = 0;
        // a new recompile: log it along with what changed since last time
        // (games/shader_runs.rs)
        if current.is_none()
            && let Some((library, app_id)) = shaders::running_game(std::path::Path::new("/proc"), root.as_deref())
        {
            use last1_panel_core::games::shader_runs;
            let gpus = gpu::detect(&SysPaths::default());
            let driver = std::fs::read_to_string("/sys/module/nvidia/version")
                .ok()
                .map(|v| format!("nvidia {}", v.trim()))
                .or_else(|| {
                    gpu::games_gpu(&gpus).and_then(|g| {
                        g.driver_version.as_ref().map(|v| format!("{} {v}", g.driver.clone().unwrap_or_default()))
                    })
                })
                .unwrap_or_default();
            let (proton, build) = shader_runs::game_versions(&library, app_id);
            shader_runs::record(
                &last1_panel_core::paths::cache_dir().join("shader-runs.tsv"),
                &shader_runs::Run {
                    at: update::now().max(0) as u64,
                    game: now.game.clone().unwrap_or_else(|| format!("AppId {app_id}")),
                    driver,
                    proton,
                    build,
                },
            );
        }
        let tracked = current.get_or_insert_with(|| Tracked {
            game: now.game.clone(),
            since: std::time::Instant::now(),
            notified: false,
            ratio: None,
        });
        if let Some((done, total)) = now.done.zip(now.total).filter(|(_, total)| *total > 0) {
            tracked.ratio = Some((f64::from(done) / f64::from(total)).min(1.0));
        }
        if !tracked.notified && tracked.since.elapsed() >= Duration::from_secs(30) {
            tracked.notified = true;
            let progress = tracked.ratio.map(|ratio| format!(" ({} %)", percent(ratio))).unwrap_or_default();
            let game = name(&tracked.game);
            notify(&t(
                &format!(
                    "Steam compile les shaders de {game}{progress} : les jeux peuvent saccader jusqu'à la fin. L'avancement est dans Last1 Panel."
                ),
                &format!(
                    "Steam is compiling the shaders of {game}{progress}: games may stutter until it ends. Progress is in Last1 Panel."
                ),
            ));
        }
    }
}

/// Nothing is sent from this PC any more. If its player had once said yes to
/// sharing performance reports, last1.fun is asked, once and silently, to erase
/// them, then the answer is forgotten. Without internet, tried again at the next
/// login. Leftovers of the old sharing (kept PC id, last send) are removed.
fn forget_shared_reports() {
    use last1_panel_core::system::sharing;
    let forget_local =
        || sharing::forget_local(&last1_panel_core::paths::config_dir(), &last1_panel_core::paths::cache_dir());
    if Settings::load().share_reports != Some(true) {
        forget_local();
        return;
    }
    // network up after login
    std::thread::sleep(Duration::from_secs(60));
    let exec = SystemExec { timeout: Duration::from_secs(60), ..SystemExec::default() };
    if sharing::withdraw(&exec, &sharing::this_pc())
        && Settings::update(&Settings::path(), |s| s.share_reports = None).is_ok()
    {
        forget_local();
    }
}

/// AppImage installs (update.rs). Looks for a newer version five minutes after
/// login, as soon as one gets published (watch_releases), and every 3h as a
/// fallback, like go-to-linux. It's offered through a notification with an
/// Update button. Only a critical fix (broken desktop…) installs without that click,
/// never mid-game. Once updated, the service exits with an error so systemd restarts
/// it on the new binary.
fn propose_updates() {
    let (wakes, received) = mpsc::channel();
    let published = wakes.clone();
    std::thread::spawn(move || watch_releases(&published));
    std::thread::sleep(Duration::from_secs(300));
    let current = update::RELEASE.unwrap_or(env!("CARGO_PKG_VERSION"));

    let check = || {
        let exec = SystemExec { timeout: Duration::from_secs(90), ..SystemExec::default() };
        let found = update::check(&exec, update::now())?.map(|release| release.critical_for(current));
        // the rest is go-to-linux's on its pcs: it updates us by itself and says so
        Ok(found.filter(|critical| *critical || !update::go_to_linux_here()))
    };
    let ask = || {
        // never on top of a game, offer it once the game ends
        wait_for_no_game();
        let message = t(
            "Une mise à jour de Last1 Panel est disponible. « Mettre à jour » installe la dernière version.",
            "A Last1 Panel update is available. \"Update\" installs the latest version.",
        );
        let answers = wakes.clone();
        desktop::ask(&message, &t("Mettre à jour", "Update"), move |yes| {
            let _ = answers.send(Wake::Answer(yes));
        })
    };
    // the click can come days later, so ask for the online version again, never
    // the one we saw back then (could be outdated, or older than what the window
    // installed since)
    let install = |critical: bool| {
        if critical {
            wait_for_no_game();
        }
        let version = update_appimage().inspect_err(|error| {
            eprintln!("last1-panel-cli: update: {error}");
            if !critical {
                desktop::notify(&t(
                    "La mise à jour n'a pas abouti : réessayez avec « Mettre à jour » dans la fenêtre.",
                    "The update did not finish: try again with \"Update\" in the window.",
                ));
            }
        })?;
        let version = version.unwrap_or_else(|| current.to_string());
        desktop::notify(&if critical {
            t(
                &format!("Last1 Panel s'est mis à jour tout seul (version {version}) : correction importante."),
                &format!("Last1 Panel updated itself (version {version}): important fix."),
            )
        } else {
            t(
                &format!("Last1 Panel est à jour (version {version})."),
                &format!("Last1 Panel is up to date (version {version})."),
            )
        });
        Ok(())
    };
    until_updated(&received, check, ask, install);
    // window and service restart on the new AppImage
    wait_for_no_game();
    restart_after_update();
}

/// What can't wait for the next look at the version online.
enum Wake {
    /// A release is out.
    Release,
    /// The bubble was answered: clicked, or closed.
    Answer(bool),
}

/// propose_updates, until a version is installed. `check` tells if a newer one is
/// online, and critical. The bubble can stay up for days: it never holds up a critical
/// version, which takes it down.
fn until_updated(
    received: &mpsc::Receiver<Wake>,
    check: impl Fn() -> CoreResult<Option<bool>>,
    ask: impl Fn() -> desktop::Question,
    install: impl Fn(bool) -> CoreResult<()>,
) {
    use std::time::Instant;
    const BACKUP: Duration = Duration::from_secs(3 * 3600);
    let mut bubble: Option<desktop::Question> = None;
    // woken by a release: the signed list can lag behind the ping, so check
    // again two minutes later if nothing showed up
    let mut woken = false;
    loop {
        let wait = match check() {
            Ok(Some(true)) => {
                if let Some(bubble) = bubble.take() {
                    bubble.close();
                }
                if install(true).is_ok() {
                    return;
                }
                Duration::from_secs(1800)
            }
            Ok(Some(false)) => {
                // one bubble at a time
                bubble = bubble.or_else(|| Some(ask()));
                BACKUP
            }
            Ok(None) if woken => Duration::from_secs(120),
            Ok(None) => BACKUP,
            Err(error) => {
                eprintln!("last1-panel-cli: update: {error}");
                Duration::from_secs(3600)
            }
        };
        let mut next = Instant::now() + wait;
        woken = loop {
            match received.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Wake::Release) => break true,
                // the bubble we took down ourselves
                Ok(Wake::Answer(_)) if bubble.take().is_none() => {}
                Ok(Wake::Answer(true)) if install(false).is_ok() => return,
                // no internet: offered again in an hour
                Ok(Wake::Answer(true)) => next = Instant::now() + Duration::from_secs(3600),
                // closed: offered again next time
                Ok(Wake::Answer(false)) => next = Instant::now() + BACKUP,
                Err(_) => break false,
            }
        };
    }
}

/// Hears about Last1 Panel releases as soon as they land: last1.fun's stream
/// (one connection kept open, update::stream_releases), else long polling (old
/// server, the stream gets retried every hour). The first version is just
/// noted, every change after that wakes propose_updates.
fn watch_releases(published: &mpsc::Sender<Wake>) {
    let mut seen: Option<String> = None;
    let mut stop = false;
    let note = |version: String, seen: &mut Option<String>, stop: &mut bool| {
        if seen.as_deref() != Some(version.as_str()) {
            *stop = seen.is_some() && published.send(Wake::Release).is_err();
            *seen = Some(version);
        }
    };
    loop {
        let started = std::time::Instant::now();
        let end = update::stream_releases(&mut |version| note(version, &mut seen, &mut stop));
        if stop {
            return;
        }
        match end {
            // dropped: reconnect, without hammering a server that closes
            // right away
            update::StreamEnd::Closed if started.elapsed() > Duration::from_secs(60) => {
                std::thread::sleep(Duration::from_secs(5))
            }
            update::StreamEnd::Closed => std::thread::sleep(Duration::from_secs(60)),
            update::StreamEnd::Unavailable => {
                let exec = SystemExec { timeout: Duration::from_secs(110), ..SystemExec::default() };
                let until = std::time::Instant::now() + Duration::from_secs(3600);
                while std::time::Instant::now() < until {
                    match update::wait_for_release(&exec, seen.clone().unwrap_or_default().as_str()) {
                        Ok(Some(version)) if seen.as_deref() != Some(version.as_str()) => {
                            note(version, &mut seen, &mut stop);
                            if stop {
                                return;
                            }
                        }
                        Ok(None) => {}
                        _ => std::thread::sleep(Duration::from_secs(60)),
                    }
                }
            }
        }
    }
}

/// `last1-panel-cli update`: same thing, right now.
fn update_now() -> ExitCode {
    if !update::enabled() {
        eprintln!(
            "{}",
            t(
                "Rien à faire : seule l'installation par l'AppImage se met à jour ainsi (le paquet Arch, par go-to-linux ou pacman).",
                "Nothing to do: only the AppImage install updates this way (the Arch package, through go-to-linux or pacman).",
            )
        );
        return ExitCode::SUCCESS;
    }
    match update_appimage() {
        Ok(Some(version)) => {
            println!("{}", t(&format!("Version {version} installée."), &format!("Version {version} installed.")));
            ExitCode::SUCCESS
        }
        Ok(None) => {
            println!("{}", t("Déjà à jour.", "Already up to date."));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("last1-panel-cli: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Installed version, if there was a newer one.
fn update_appimage() -> CoreResult<Option<String>> {
    let exec = SystemExec { timeout: Duration::from_secs(90), ..SystemExec::default() };
    let Some(release) = update::check(&exec, update::now())? else { return Ok(None) };
    update::install(&release)?;
    Ok(Some(release.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The bubble nobody answers doesn't hold up a critical version, nor does a click on it
    /// get lost.
    #[test]
    fn a_critical_version_does_not_wait_for_the_bubble() {
        let play = |online: &[Option<bool>], wakes: &[Wake], fails: usize| {
            let (send, received) = mpsc::channel();
            let online = RefCell::new(online.iter().rev().copied().collect::<Vec<_>>());
            let done = RefCell::new(Vec::new());
            for wake in wakes {
                send.send(match wake {
                    Wake::Release => Wake::Release,
                    Wake::Answer(yes) => Wake::Answer(*yes),
                })
                .unwrap();
            }
            // nothing more to come: the next look says what's missing, no waiting
            drop(send);
            until_updated(
                &received,
                || Ok(online.borrow_mut().pop().expect("nothing more to look for")),
                || {
                    done.borrow_mut().push("asked");
                    desktop::Question::default()
                },
                |critical| {
                    done.borrow_mut().push(if critical { "critical" } else { "clicked" });
                    let tries = done.borrow().iter().filter(|step| **step != "asked").count();
                    if tries > fails { Ok(()) } else { Err(last1_panel_core::error::CoreError::message("offline")) }
                },
            );
            done.into_inner()
        };
        // offered, no answer, then a critical version comes out
        assert_eq!(play(&[Some(false), Some(true)], &[Wake::Release], 0), ["asked", "critical"]);
        // other versions meanwhile: still one bubble, and its click counts
        let wakes = [Wake::Release, Wake::Release, Wake::Answer(true)];
        assert_eq!(play(&[Some(false), Some(false), Some(false)], &wakes, 0), ["asked", "clicked"]);
        // closed: the next version is offered again
        let wakes = [Wake::Answer(false), Wake::Release, Wake::Answer(true)];
        assert_eq!(play(&[Some(false), Some(false)], &wakes, 0), ["asked", "asked", "clicked"]);
        // critical, no internet: the bubble we closed isn't an answer
        let wakes = [Wake::Release, Wake::Answer(false), Wake::Release];
        assert_eq!(play(&[Some(false), Some(true), Some(true)], &wakes, 1), ["asked", "critical", "critical"]);
        // the click fails: offered again with the next version
        let wakes = [Wake::Answer(true), Wake::Release, Wake::Answer(true)];
        assert_eq!(play(&[Some(false), Some(false)], &wakes, 1), ["asked", "clicked", "asked", "clicked"]);
    }
}
