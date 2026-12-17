//! last1-panel-cli: everything that runs without the window.
//!
//!   last1-panel-cli run <game command…>      game launcher (Steam launch option
//!                                            "$(command -v last1-panel-cli
//!                                            && echo run) %command%")
//!   last1-panel-cli apply [--delay S]        reapply settings now
//!                                            (vibrance, color profiles)
//!   last1-panel-cli watch                    background service: reapplies
//!                                            settings at login and whenever a
//!                                            screen is plugged or woken up,
//!                                            tray icon, keeps the AppImage
//!                                            up to date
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
use last1_panel_core::games::smooth_motion;
use last1_panel_core::i18n::{self, t};
use last1_panel_core::panel::Panel;
use last1_panel_core::settings::Settings;
use last1_panel_core::system::desktop;
use last1_panel_core::system::gpu::{self, SysPaths};
use last1_panel_core::update;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;

fn main() -> ExitCode {
    i18n::init_from_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => run(&args[1..]),
        Some("apply") => apply(&args[1..]),
        Some("watch") => watch(),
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
                for reason in reasons {
                    eprintln!("{reason}");
                }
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

/// Starts the game with our settings. The game always starts, if the
/// settings can't be read it just runs as is.
fn run(command: &[String]) -> ExitCode {
    let Some((program, rest)) = command.split_first() else {
        eprintln!("last1-panel-cli run : {}", t("commande du jeu manquante", "missing game command"));
        return ExitCode::from(2);
    };

    let settings = Settings::load();
    let profile = match launch::steam_app_id(|name| std::env::var(name).ok()) {
        Some(id) => settings.games.per_game.get(&id).cloned().unwrap_or_default().merged_over(&settings.games.global),
        None => settings.games.global.clone(),
    };
    let gpus = gpu::detect(&SysPaths::default());
    let proton = launch::is_proton(command);
    let tools: Vec<String> = ["powerprofilesctl", "systemd-inhibit", "gamemoderun", "dlss-swapper", "mangohud"]
        .iter()
        .filter(|tool| last1_panel_core::exec::which(tool).is_some())
        .map(|tool| tool.to_string())
        .collect();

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
            let game = launch::steam_app_id(|name| std::env::var(name).ok()).map_or_else(
                || {
                    std::path::Path::new(program)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                },
                |id| id.to_string(),
            );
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
        ..Context::default()
    }
    .with_gpus(&gpus);
    let mut plan = launch::plan(&profile, &context);

    // game color profile, only in its own window (vkBasalt). If that fails the
    // game just gets the screen's colors
    if let Some(color) = profile.color_profile.as_deref().and_then(|id| settings.color_profile(id)) {
        match last1_panel_core::color::lut::game_environment(&settings, color) {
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
        let decision = framegen::decide(
            &fg_profile,
            framegen::tester(std::path::Path::new("/var/lib/gtl"), &last1_panel_core::paths::config_dir()),
            framegen::installed(&data),
            framegen::lsfg_installed(&data) || smooth_motion::lsfg_env(|name| std::env::var(name).ok()),
            framegen::smooth_motion(&env, |name| std::env::var(name).ok()),
        );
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
            framegen::screen_refresh_hz(&outputs),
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
    use last1_panel_core::games::steam;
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
    if apply_until_ready(10) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Reapplies settings. A screen the desktop hasn't turned on yet (right after
/// login, or on wake) gets retried every 3s.
fn apply_until_ready(tries: u32) -> bool {
    for attempt in 1..=tries {
        let problems = Panel::session().apply_saved();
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

#[derive(PartialEq)]
enum Plugged {
    Screen,
    Input,
}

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
    drop_shadowing_cli();
    std::thread::spawn(share_reports);
    std::thread::spawn(ask_sharing);
    std::thread::spawn(watch_updates);
    std::thread::spawn(watch_shaders);
    std::thread::spawn(watch_own_update);
    std::thread::spawn(watch_game);
    std::thread::spawn(clips);
    let tray = last1_panel_core::tray::spawn();
    std::thread::sleep(Duration::from_secs(3));
    apply_until_ready(20);

    let child = Command::new("udevadm")
        .args(["monitor", "--kernel", "--subsystem-match=drm", "--subsystem-match=input"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        eprintln!("last1-panel-cli watch: no udevadm, settings applied only once");
        // tray icon stays up
        loop {
            std::thread::park();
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
    // one plug fires a bunch of events, wait until they settle
    while let Ok(first) = received.recv() {
        let mut screens = first == Plugged::Screen;
        while let Ok(event) = received.recv_timeout(Duration::from_secs(2)) {
            screens |= event == Plugged::Screen;
        }
        if screens {
            // pointer gets reapplied with the rest
            apply_until_ready(5);
            tray.screens_changed();
        } else if let Err(error) = Panel::session().reapply_pointer() {
            eprintln!("last1-panel-cli watch: {error}");
        }
    }
    let _ = child.kill();
    ExitCode::SUCCESS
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

/// F8 and F9 as desktop shortcuts (clip_keys.rs), once gpu-screen-recorder is
/// there. Checked again every call: a Hyprland reload drops runtime binds, the
/// desktop may come up after the service.
fn bind_clip_keys() {
    use last1_panel_core::clip_keys::ClipKeys;
    if !last1_panel_core::clips::installed() {
        return;
    }
    let session = desktop::session_env();
    let lookup = |name: &str| session.get(name).cloned().or_else(|| std::env::var(name).ok());
    let desktop = desktop::Desktop::from_env(lookup);
    let exec = SystemExec { timeout: Duration::from_secs(60), env: session.clone().into_iter().collect() };
    let keys = ClipKeys {
        exec: &exec,
        hypr_dir: last1_panel_core::paths::user_config_dir().join("hypr"),
        applications: last1_panel_core::paths::data_home().join("applications"),
        cli: last1_panel_core::paths::cli(),
    };
    if let Err(error) = keys.ensure(desktop) {
        eprintln!("last1-panel-cli watch: F8/F9: {error}");
    }
}

/// Game clips (clips.rs). gpu-screen-recorder keeps the last minute while a
/// game runs, F8 saves it, F9 starts or stops a recording. Stopped outside
/// games so nothing from the desktop gets kept.
fn clips() {
    use last1_panel_core::clips::{self, Key};
    let home = last1_panel_core::paths::home_dir();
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
    let mut recorder: Option<std::process::Child> = None;
    let mut recording = false;
    let mut retry_at = std::time::Instant::now();
    let mut bind_at = std::time::Instant::now();
    let signal = |child: &std::process::Child, signal: i32| {
        // SAFETY: kill(2) on a process we spawned ourselves
        unsafe { libc::kill(child.id() as i32, signal) };
    };
    loop {
        match pressed.recv_timeout(Duration::from_secs(2)) {
            Ok(Key::Clip) => {
                if let Some(child) = &recorder {
                    signal(child, libc::SIGUSR1);
                }
            }
            Ok(Key::Record) => {
                if let Some(child) = &recorder {
                    signal(child, libc::SIGRTMIN());
                    recording = !recording;
                    desktop::notify(&if recording {
                        t("Enregistrement lancé (F9 pour l'arrêter).", "Recording started (F9 to stop it).")
                    } else {
                        t(
                            "Enregistrement arrêté : la vidéo arrive dans Clips.",
                            "Recording stopped: the video is coming to Clips.",
                        )
                    });
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if std::time::Instant::now() >= bind_at {
            bind_clip_keys();
            bind_at = std::time::Instant::now() + Duration::from_secs(15);
        }
        if let Some(child) = recorder.as_mut()
            && child.try_wait().ok().flatten().is_some()
        {
            recorder = None;
            recording = false;
            retry_at = std::time::Instant::now() + Duration::from_secs(60);
        }
        let wanted = Settings::load().clips != Some(false)
            && clips::installed()
            && last1_panel_core::games::steam::game_running(std::path::Path::new("/proc"));
        // Vice handles clips: it keeps its keys, we don't start anything
        if wanted && recorder.is_none() && std::time::Instant::now() >= retry_at && clips::vice_in_use() {
            retry_at = std::time::Instant::now() + Duration::from_secs(60);
        } else if wanted && recorder.is_none() && std::time::Instant::now() >= retry_at {
            let dir = clips::dir(&home);
            let _ = std::fs::create_dir_all(&dir);
            let cli = std::env::current_exe().unwrap_or_else(|_| "last1-panel-cli".into());
            let _ = std::fs::write(&script, format!("#!/bin/sh\nexec '{}' clip-saved \"$@\"\n", cli.display()));
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755));
            }
            let args = clips::command(&dir, &script);
            let mut command = Command::new(&args[0]);
            command
                .args(&args[1..])
                .envs(last1_panel_core::system::desktop::session_env())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            last1_panel_core::exec::without_appimage_env(&mut command);
            recorder = command.spawn().ok();
            if recorder.is_none() {
                retry_at = std::time::Instant::now() + Duration::from_secs(60);
            }
        } else if !wanted && let Some(mut child) = recorder.take() {
            // SIGINT so a recording in progress gets finished and kept
            signal(&child, libc::SIGINT);
            let _ = child.wait();
            recording = false;
        }
    }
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
    while last1_panel_core::games::steam::game_running(std::path::Path::new("/proc")) {
        std::thread::sleep(Duration::from_secs(60));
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
    use last1_panel_core::display::hypr_migrate;
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return };
    let hypr_dir = home.join(".config/hypr");
    let exec = SystemExec { timeout: Duration::from_secs(60), ..SystemExec::default() };
    let reload = || {
        // only a Hyprland that reads Lua, a 0.56 still running keeps
        // hyprland.conf until next login
        let running = last1_panel_core::display::hypr_health::read(&exec);
        let lua = running.is_some_and(|h| last1_panel_core::system::update_check::needs_lua(&h.version));
        lua && last1_panel_core::exec::Exec::run(&exec, "hyprctl", &["reload".to_string()]).is_ok_and(|o| o.success())
    };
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
    let failed = last1_panel_core::paths::cache_dir().join("hypr-restore-failed.txt");
    let mut overlay_failed = false;
    loop {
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
                        // attached to reports (hypr_health::desktop)
                        let _ = std::fs::write(&failed, errors.join(" ; "));
                        tried = version;
                    }
                }
            }
        }
        // Signal desktop restored by go-to-linux: put the player's own settings
        // (wallpaper, shortcuts…) back on top, once
        if !busy && !overlay_failed {
            match hypr_migrate::personal_overlay(&exec, &home) {
                Some(Ok((start, skipped))) => {
                    for line in &skipped {
                        eprintln!("last1-panel-cli: Hyprland: personal setting not carried over: {line}");
                    }
                    if reload() {
                        for line in &start {
                            let _ = last1_panel_core::exec::Exec::run(
                                &exec,
                                "hyprctl",
                                &["eval".to_string(), line.clone()],
                            );
                        }
                    }
                    desktop::notify(&t(
                        "Vos réglages du bureau (fond d'écran, raccourcis…) sont revenus.",
                        "Your desktop settings (wallpaper, shortcuts…) are back.",
                    ));
                }
                Some(Err(errors)) => {
                    eprintln!("last1-panel-cli: Hyprland: personal settings rejected: {errors}");
                    let _ = std::fs::write(&failed, format!("réglages perso du bureau Signal : {errors}"));
                    overlay_failed = true;
                }
                None => {}
            }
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
            // give the update time to finish writing its files
            std::thread::sleep(Duration::from_secs(5));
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

/// During Steam games. Every 20s it reads the GPUs' PCIe link (the driver can
/// narrow it at idle, so the diagnostic goes by the widest one seen in game).
/// Once a minute it records what MangoHud can't see around the game
/// (system/game_context.rs), next to its log.
fn watch_game() {
    use last1_panel_core::exec::SystemExec;
    use last1_panel_core::games::steam;
    use last1_panel_core::system::diagnostic::link_now;
    use last1_panel_core::system::game_context;
    let file = last1_panel_core::paths::pcie_in_game_file();
    let logs = last1_panel_core::paths::game_logs_dir();
    let sys = std::path::Path::new("/sys");
    let exec = SystemExec { timeout: Duration::from_secs(10), ..SystemExec::default() };
    use last1_panel_core::system::power_limit;
    let power_state = last1_panel_core::paths::power_limit_file();
    // service stopped mid-game last time? put the old limits back
    power_limit::restore(&power_state);
    use last1_panel_core::system::razer;
    let razer_state = last1_panel_core::paths::razer_mode_file();
    let laptop = razer::find(sys, std::path::Path::new("/dev"));
    // previous mode, in case the service stopped mid-game
    let razer_restore = |laptop: &Option<razer::Laptop>| {
        if let (Some(laptop), Ok(text)) = (laptop, std::fs::read_to_string(&razer_state)) {
            let mode = text.trim().parse().unwrap_or(razer::BALANCED);
            if razer::restore(laptop, mode).is_ok() {
                let _ = std::fs::remove_file(&razer_state);
            }
        }
    };
    razer_restore(&laptop);
    use last1_panel_core::system::input_devices;
    let proc_dir = std::path::Path::new("/proc");
    let mut devices = input_devices::detect(proc_dir);
    let mut started = std::time::Instant::now();
    let mut playing = false;
    let mut lifted = false;
    let mut tick: u32 = 0;
    let mut razer_error: Option<String> = None;
    // what's eating the CPU during the game (system/cpu_users.rs)
    use last1_panel_core::system::cpu_users;
    let mut procs = cpu_users::snapshot(proc_dir);
    let mut procs_at = std::time::Instant::now();
    // per program: highest 20s usage and most processes seen
    let mut cpu_peak: std::collections::BTreeMap<String, (f64, usize)> = std::collections::BTreeMap::new();
    let mut steam_shaders = false;
    // Discord, browser… pushed to compressed memory when RAM fills up
    // (system/background_memory.rs)
    use last1_panel_core::system::background_memory;
    let user_cgroup = background_memory::user_root(
        &std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default(),
        std::path::Path::new("/sys/fs/cgroup"),
    );
    // those apps also get a lower CPU share than the game
    // (system/background_cpu.rs), restored if the service died mid-game
    use last1_panel_core::system::background_cpu;
    let cpu_state = last1_panel_core::paths::background_cpu_file();
    background_cpu::restore(&cpu_state);
    // current game log, so a new game started right after (Steam never seen
    // idle) starts from scratch
    let mut game_log: Option<std::path::PathBuf> = None;
    let mut compressed_at: Option<std::time::Instant> = None;
    let mut compressed: std::collections::BTreeMap<&str, u64> = std::collections::BTreeMap::new();
    let mut memory_peak: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    // per card: widest and fastest link
    let mut best: std::collections::BTreeMap<String, (u32, Option<f64>)> = std::collections::BTreeMap::new();
    // frame generator libraries we can spot in the game
    let framegen_libs =
        last1_panel_core::games::smooth_motion::generator_libraries(&last1_panel_core::paths::data_home());
    loop {
        std::thread::sleep(Duration::from_secs(20));
        if !steam::game_running(std::path::Path::new("/proc")) {
            // keep the CPU snapshot fresh so the first in-game one covers 20s
            (procs, procs_at) = (cpu_users::snapshot(proc_dir), std::time::Instant::now());
            playing = false;
            razer_error = None;
            game_log = None;
            if cpu_state.exists() {
                background_cpu::restore(&cpu_state);
            }
            if lifted {
                power_limit::restore(&power_state);
                razer_restore(&laptop);
                lifted = false;
            }
            continue;
        }
        // full CPU power while gaming on AC (system/power_limit.rs), given back
        // on battery. Razer laptops get CPU Boost, GPU High and max fans, like
        // Synapse does
        let battery = game_context::on_battery(sys);
        if !lifted && !battery {
            // no extra power for a CPU that was already overheating last game,
            // it'd just throttle harder
            let hot = last1_panel_core::system::sessions::recent(&logs, 1)
                .first()
                .and_then(|s| s.context.as_ref())
                .is_some_and(|c| c.cpu_thermal_throttles > 0);
            let cpu = !hot && !power_limit::lift(sys, &power_state).is_empty();
            let fans = laptop.as_ref().filter(|l| razer::writable(l)).is_some_and(|l| {
                let before = razer::mode(l).unwrap_or(razer::BALANCED);
                let _ = std::fs::write(&razer_state, before.to_string());
                match razer::boost(l) {
                    Ok(()) => true,
                    Err(e) => {
                        razer_error = Some(e.to_string());
                        false
                    }
                }
            });
            lifted = cpu || fans;
        } else if lifted && battery {
            power_limit::restore(&power_state);
            razer_restore(&laptop);
            lifted = false;
        }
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
            compressed.clear();
            compressed_at = None;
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
            // RAM filling up: tuck the side apps away early, at most every
            // 10 min
            if let Some(root) = &user_cgroup
                && compressed_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(600))
                && background_memory::memory_tight(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default())
            {
                compressed_at = Some(std::time::Instant::now());
                for (app, bytes) in background_memory::compress(&background_memory::groups(root, proc_dir)) {
                    *compressed.entry(app).or_default() += bytes;
                }
            }
            // the game gets CPU before Discord, the browser…
            if let Some(root) = &user_cgroup
                && let Some(game) = background_cpu::game_group(proc_dir, std::path::Path::new("/sys/fs/cgroup"))
            {
                let apps = background_memory::groups(root, proc_dir);
                background_cpu::yield_to_game(root, &game, &apps, &cpu_state);
            }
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
            for (name, bytes) in background_memory::memory_users(proc_dir) {
                let peak = memory_peak.entry(name).or_default();
                *peak = (*peak).max(bytes);
            }
            let mut users: Vec<(&String, &u64)> = memory_peak.iter().collect();
            users.sort_by(|a, b| b.1.cmp(a.1));
            context.memory_users =
                users.iter().take(6).map(|(name, bytes)| format!("{name} {:.1} Go", **bytes as f64 / 1e9)).collect();
            context.zram_used_max = Some(context.zram_used_max.unwrap_or(0.0).max(zram));
            context.swap_disk_max = Some(context.swap_disk_max.unwrap_or(0.0).max(disk));
            context.background_compressed =
                compressed.iter().map(|(app, bytes)| format!("{app} {:.1} Go", *bytes as f64 / 1e9)).collect();
            if let Some(l) = laptop.as_ref().filter(|_| !battery) {
                context.razer = Some(match (&razer_error, razer::state(l)) {
                    (Some(e), _) => format!("refusé : {e}"),
                    (None, Ok(state)) => state,
                    (None, Err(e)) => format!("illisible : {e}"),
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
            && let Some((library, app_id)) = shaders::running_game(std::path::Path::new("/proc"))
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

/// Asks for report sharing consent with a popup ten minutes after login, no
/// need to open the window (go-to-linux players almost never do). "Answer"
/// opens the window on the question. At most once a day until they answer,
/// never for testers or admins, never during a game.
fn ask_sharing() {
    use last1_panel_core::games::framegen;
    std::thread::sleep(Duration::from_secs(600));
    let tester = framegen::tester(std::path::Path::new("/var/lib/gtl"), &last1_panel_core::paths::config_dir());
    if tester || Settings::load().share_reports.is_some() {
        return;
    }
    let stamp = last1_panel_core::paths::cache_dir().join("sharing-asked");
    let today = update::now() / 86_400;
    let last: i64 = std::fs::read_to_string(&stamp).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(-1);
    if last == today {
        return;
    }
    wait_for_no_game();
    let _ = std::fs::create_dir_all(last1_panel_core::paths::cache_dir());
    let _ = std::fs::write(&stamp, today.to_string());
    let message = t(
        "Aider à améliorer vos jeux ? Last1 Panel vous demande si vous voulez partager vos rapports de performances avec last1.fun.",
        "Help improve your games? Last1 Panel asks whether you want to share your performance reports with last1.fun.",
    );
    if desktop::ask(&message, &t("Répondre", "Answer")) && Settings::load().share_reports.is_none() {
        let window = if update::is_package() {
            std::path::PathBuf::from(last1_panel_core::paths::SYSTEM_APP)
        } else {
            last1_panel_core::paths::user_appimage()
        };
        desktop::open_window(&window);
    }
}

/// Shares performance reports with last1.fun (system/sharing.rs), only with
/// the player's ok and not on go-to-linux PCs (it sends its own). First check
/// ten minutes after login, then every 5 minutes outside games, so a report
/// goes out after each new run.
fn share_reports() {
    use last1_panel_core::system::sharing;
    std::thread::sleep(Duration::from_secs(600));
    let state_path = last1_panel_core::paths::cache_dir().join("sharing.json");
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default().trim().to_string();
    loop {
        // testers and admins without asking, everyone else with their ok.
        // On a go-to-linux PC, go-to-linux does the sending
        let tester = last1_panel_core::games::framegen::tester(
            std::path::Path::new("/var/lib/gtl"),
            &last1_panel_core::paths::config_dir(),
        );
        if (tester || Settings::load().share_reports == Some(true)) && !std::path::Path::new("/var/lib/gtl").exists() {
            wait_for_no_game();
            let report = Panel::system().performance_report();
            let mut state = sharing::State::load(&state_path);
            let now = update::now();
            let hyprland = last1_panel_core::display::hypr_health::read(&SystemExec::default()).map(|h| {
                let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
                last1_panel_core::display::hypr_health::with_desktop(
                    h,
                    &home.join(".config/hypr"),
                    &last1_panel_core::paths::cache_dir().join("hypr-restore-failed.txt"),
                )
            });
            if let Some((sum, occasion)) = sharing::due(&report, hyprland.as_ref(), &state, now) {
                let gpus = gpu::detect(&SysPaths::default());
                let body = sharing::body(
                    &report,
                    occasion,
                    update::RELEASE.unwrap_or(env!("CARGO_PKG_VERSION")),
                    &sharing::this_pc(),
                    &sharing::system(std::path::Path::new("/"), &gpus),
                    &std::env::var("USER").unwrap_or_default(),
                    &read("/proc/sys/kernel/hostname"),
                    hyprland.as_ref(),
                );
                let exec = SystemExec { timeout: Duration::from_secs(60), ..SystemExec::default() };
                if sharing::post(&exec, &body, &state_path.with_extension("pending")) {
                    state = sharing::State { sent_at: now, sum, retry_at: 0 };
                } else {
                    state.retry_at = now + sharing::RETRY;
                }
                state.save(&state_path);
            }
        }
        std::thread::sleep(Duration::from_secs(300));
    }
}

/// AppImage installs (update.rs). Looks for a newer version five minutes after
/// login, as soon as one gets published (watch_releases), and every 3h as a
/// fallback, like go-to-linux. It's offered through a notification with an
/// Update button, nothing installs without that click, and never mid-game.
///
/// Dismissed notification? Offered again next time. While it's on screen there's
/// no duplicate (desktop::ask waits for the answer). On failure (no internet)
/// we retry an hour later. Once updated, the service exits with an error so
/// systemd restarts it on the new binary.
fn propose_updates() {
    let (published, received) = mpsc::channel();
    std::thread::spawn(move || watch_releases(&published));
    std::thread::sleep(Duration::from_secs(300));
    const BACKUP: Duration = Duration::from_secs(3 * 3600);
    // woken by a release: the signed list can lag behind the ping, so check
    // again two minutes later if nothing showed up
    let mut woken = false;
    loop {
        let exec = SystemExec { timeout: Duration::from_secs(90), ..SystemExec::default() };
        let wait = match update::check(&exec, update::now()) {
            // critical fix (broken desktop…): install without waiting for a
            // click, never mid-game
            Ok(Some(release)) if release.critical_for(update::RELEASE.unwrap_or(env!("CARGO_PKG_VERSION"))) => {
                wait_for_no_game();
                match update_appimage() {
                    Ok(version) => {
                        let version = version.unwrap_or_else(|| release.version.clone());
                        desktop::notify(&t(
                            &format!(
                                "Last1 Panel s'est mis à jour tout seul (version {version}) : correction importante."
                            ),
                            &format!("Last1 Panel updated itself (version {version}): important fix."),
                        ));
                        restart_after_update();
                    }
                    Err(error) => {
                        eprintln!("last1-panel-cli: critical update: {error}");
                        Duration::from_secs(1800)
                    }
                }
            }
            Ok(Some(_)) => {
                // never on top of a game, offer it once the game ends
                wait_for_no_game();
                let message = t(
                    "Une mise à jour de Last1 Panel est disponible. « Mettre à jour » installe la dernière version.",
                    "A Last1 Panel update is available. \"Update\" installs the latest version.",
                );
                if !desktop::ask(&message, &t("Mettre à jour", "Update")) {
                    BACKUP
                } else {
                    // the click can come days later, so ask for the online
                    // version again, never the one we saw back then (could be
                    // outdated, or older than what the window or go-to-linux
                    // installed since)
                    match update_appimage() {
                        Ok(version) => {
                            let version = version.unwrap_or_else(|| update::RELEASE.unwrap_or_default().to_string());
                            desktop::notify(&t(
                                &format!("Last1 Panel est à jour (version {version})."),
                                &format!("Last1 Panel is up to date (version {version})."),
                            ));
                            // window and service restart on the new AppImage
                            restart_after_update();
                        }
                        Err(error) => {
                            eprintln!("last1-panel-cli: update: {error}");
                            desktop::notify(&t(
                                "La mise à jour n'a pas abouti : réessayez avec « Mettre à jour » dans la fenêtre.",
                                "The update did not finish: try again with \"Update\" in the window.",
                            ));
                            Duration::from_secs(3600)
                        }
                    }
                }
            }
            Ok(None) if woken => Duration::from_secs(120),
            Ok(None) => BACKUP,
            Err(error) => {
                eprintln!("last1-panel-cli: update: {error}");
                Duration::from_secs(3600)
            }
        };
        // a release wakes us right away, the ones that came in during the
        // notification count once
        woken = received.recv_timeout(wait).is_ok();
        while received.try_recv().is_ok() {}
    }
}

/// Hears about Last1 Panel releases as soon as they land: last1.fun's stream
/// (one connection kept open, update::stream_releases), else long polling (old
/// server, the stream gets retried every hour). The first version is just
/// noted, every change after that wakes propose_updates.
fn watch_releases(published: &mpsc::Sender<()>) {
    let mut seen: Option<String> = None;
    let mut stop = false;
    let note = |version: String, seen: &mut Option<String>, stop: &mut bool| {
        if seen.as_deref() != Some(version.as_str()) {
            *stop = seen.is_some() && published.send(()).is_err();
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
