//! Game launcher: `$(last1-panel-cli run) %command%` in the
//! Steam launch options (games/steam.rs). Reads our settings, sets the vars
//! Proton, DXVK, VKD3D-Proton, dxvk-nvapi, the drivers and MangoHud read,
//! chains performance mode (power-profiles-daemon) and CachyOS's dlss-swapper,
//! then starts the game.
//!
//! Where the vars come from (checked in each project's code, Oct 2026):
//! DXVK 3.1 dxvk.conf and README, vkd3d-proton 3.1 README and swapchain.c,
//! dxvk-nvapi README, NVIDIA 615 driver README, MangoHud README,
//! CachyOS-Settings scripts.
//!
//! A var the user already set (`FOO=1 last1-panel-cli run %command%`) is never
//! replaced. Their DXVK options go after ours, so they win.

use super::profile::{GameProfile, LowLatency, Toggle};
use crate::exec::Exec;
use crate::i18n::t;

/// Sends the game to the gaming GPU when it isn't the one drawing the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offload {
    /// NVIDIA PRIME (like `prime-run`).
    Nvidia,
    /// Mesa (AMD, Intel): DRI_PRIME=pci-0000_03_00_0.
    Mesa(String),
}

/// What the launcher knows about the game and the PC.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// Games launched through Proton (one arg ends with `/proton`).
    pub proton: bool,
    /// Gaming GPU vendor (system/gpu.rs, choose_games).
    pub nvidia: bool,
    pub amd: bool,
    /// Gaming GPU separate from the desktop one (hybrid laptop).
    pub offload: Option<Offload>,
    /// Gaming GPU to measure (MangoHud pci_dev), when there's more than one.
    pub measured_gpu: Option<String>,
    /// Launch aids that work on this PC (see [`working_aids`]): powerprofilesctl,
    /// systemd-inhibit, gamemoderun, dlss-swapper, mangohud.
    pub tools: Vec<String>,
    /// Folder where MangoHud logs each run (fps, load), read by the
    /// performance diagnostic. None: no measuring.
    pub logs: Option<String>,
    /// Skip measuring this time. It slows games on this PC, so only one
    /// run in five (games/measure.rs).
    pub skip_measure: bool,
    /// MangoHud 0.8.5+: logs fine while hidden with no_display.
    pub mangohud_hides_logging: bool,
    /// A screen is in HDR (the games' "Automatic" HDR follows it).
    pub hdr_screen: bool,
    /// The main screen, once the player picked one here.
    pub main_screen: Option<String>,
    /// Smooth Motion picked for this launch (games/smooth_motion.rs): card,
    /// driver, layer and game all checked.
    pub smooth_motion: bool,
}

impl Context {
    pub fn has(&self, tool: &str) -> bool {
        self.tools.iter().any(|t| t == tool)
    }

    /// What the launcher gets from the PC's GPUs, whatever they are: gaming GPU
    /// vendor, offload to it if it's not drawing the desktop, and measure only that one.
    pub fn with_gpus(mut self, gpus: &[crate::system::gpu::Gpu]) -> Self {
        use crate::system::gpu::{self, Vendor};
        let games = gpu::games_gpu(gpus);

        self.nvidia = games.is_some_and(|g| g.vendor == Vendor::Nvidia);
        self.amd = games.is_some_and(|g| g.vendor == Vendor::Amd);
        self.offload = gpu::offload(gpus).map(|g| match g.vendor {
            Vendor::Nvidia => Offload::Nvidia,
            _ => Offload::Mesa(format!("pci-{}", g.pci_slot.replace([':', '.'], "_"))),
        });
        self.measured_gpu = games.filter(|_| gpus.len() > 1).map(|g| g.pci_slot.clone());
        self
    }
}

/// Screen kept on, a gamepad doesn't count as activity. Unlike CachyOS's game-performance we
/// never block shutdown, even if a game is stuck frozen in the background.
fn awake() -> Vec<String> {
    let why = format!("--why={}", t("Jeu en cours", "Game running"));
    ["systemd-inhibit", "--what=idle", "--who=Last1 Panel", &why].map(String::from).to_vec()
}

/// CPU at full speed: power-profiles-daemon's "performance" profile held while the game runs.
fn full_speed() -> Vec<String> {
    let why = t("Last1 Panel : jeu en cours", "Last1 Panel: game running");
    ["powerprofilesctl", "launch", "-p", "performance", "-r", &why, "--"].map(String::from).to_vec()
}

/// power-profiles-daemon has a performance mode on this CPU (same question as go-to-linux).
/// Not all do: older Ryzen, CPPC off in the BIOS.
pub fn performance_profile(exec: &dyn Exec) -> bool {
    exec.run("powerprofilesctl", &["list".into()]).is_ok_and(|output| output.stdout.contains("performance:"))
}

/// Launch aids that can start a program on this PC right now: each one starts `true` first.
/// One that can't would take the game down with it, so it's left out. `powerprofilesctl
/// launch` quits without starting anything on a CPU with no "performance" profile (older
/// Ryzen, CPPC off in the BIOS), and any of them can break halfway through an update.
/// On battery, nothing that speeds up the CPU, same as go-to-linux (perf-jeux.sh).
pub fn working_aids(exec: &dyn Exec, on_battery: bool) -> Vec<String> {
    let mut aids = vec![awake(), vec!["dlss-swapper".into()], vec!["mangohud".into()]];
    if !on_battery {
        aids.push(full_speed());
    }
    let works = |aid: &[String]| {
        let args = [&aid[1..], &["true".into()]].concat();
        exec.which(&aid[0]).is_some() && exec.run(&aid[0], &args).is_ok_and(|output| output.success())
    };
    // all at once, powerprofilesctl alone takes a fifth of a second (Python)
    let mut working: Vec<String> = std::thread::scope(|scope| {
        let tries: Vec<_> = aids.iter().map(|aid| (&aid[0], scope.spawn(|| works(aid)))).collect();
        tries.into_iter().filter_map(|(tool, ok)| ok.join().unwrap_or(false).then(|| tool.clone())).collect()
    });
    // GameMode in its place, not tried: a three-line script that hands over to the game
    // whatever happens, and a try would start and stop GameMode itself
    if !on_battery && !working.iter().any(|tool| tool == "powerprofilesctl") && exec.which("gamemoderun").is_some() {
        working.push("gamemoderun".into());
    }
    working
}

/// Vars to set and commands to put in front of the game.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub env: Vec<(String, String)>,
    /// DXVK options (DXVK_CONFIG, split by ";").
    pub dxvk: Vec<String>,
    /// MangoHud options (MANGOHUD_CONFIG).
    pub mangohud: Vec<String>,
    pub wrappers: Vec<String>,
}

impl Plan {
    fn set(&mut self, name: &str, value: impl Into<String>) {
        self.env.push((name.to_string(), value.into()));
    }

    /// Final vars, user ones kept. `existing` gives a var's current value.
    pub fn environment(&self, existing: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> =
            self.env.iter().filter(|(name, _)| existing(name).is_none()).cloned().collect();

        if !self.dxvk.is_empty() {
            let mut value = self.dxvk.join("; ");
            if let Some(user) = existing("DXVK_CONFIG").filter(|v| !v.trim().is_empty()) {
                value = format!("{value}; {user}");
            }
            out.push(("DXVK_CONFIG".into(), value));
        }

        if !self.mangohud.is_empty() {
            // user config first, our keys after (except the hiding ones: if they
            // have a config, they want to see MangoHud)
            let user = existing("MANGOHUD_CONFIG")
                .filter(|v| !v.trim().is_empty())
                // MangoHud already asked for (inherited MANGOHUD=1 from go-to-linux's
                // fps counter, GOverlay...): use their config file, visible
                .or_else(|| (existing("MANGOHUD").as_deref() == Some("1")).then(|| "read_cfg".to_string()));
            let value = match user {
                Some(user) => {
                    let ours: Vec<String> = self
                        .mangohud
                        .iter()
                        .filter(|o| !HIDDEN.contains(&o.as_str()) && o.as_str() != "read_cfg")
                        .map(|o| escaped(o))
                        .collect();
                    if ours.is_empty() { user } else { format!("{user},{}", ours.join(",")) }
                }
                None => self.mangohud.iter().map(|o| escaped(o)).collect::<Vec<_>>().join(","),
            };
            out.push(("MANGOHUD_CONFIG".into(), value));
        }
        out
    }
}

/// One option in MANGOHUD_CONFIG. MangoHud also splits on ':', ';' and '='
/// (overlay_params.cpp, parse_string), escaped with '\'. Without it
/// pci_dev=0000:03:00.0 turned into three broken options and the gaming GPU
/// wasn't measured. The config file (MANGOHUD_CONFIGFILE) takes values as is.
fn escaped(option: &str) -> String {
    match option.split_once('=') {
        Some((key, value)) => {
            let mut out = format!("{key}=");
            for c in value.chars() {
                if matches!(c, ',' | ':' | ';' | '=') {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        }
        None => option.to_string(),
    }
}

/// MangoHud already on from the player (MANGOHUD=1, often GOverlay) without
/// MANGOHUD_CONFIG: their config file, then our logging keys (last read wins),
/// passed through MANGOHUD_CONFIGFILE. With "read_cfg" in MANGOHUD_CONFIG,
/// GOverlay's file and its per-game files came after our keys, and a tester
/// got zero runs measured. `user`: their file, `env`: their
/// MANGOHUD_CONFIG ("read_cfg,no_display"), `ours`: our options.
///
/// If the player hid MangoHud (no_display), MangoHud up to 0.8.4 never starts
/// logging (update_hud_info), only if shown for a bit (tester, 11/2026).
/// So hide it with transparency instead, which logs on every version.
pub fn merged_mangohud_file(user: &str, env: &str, ours: &[String]) -> String {
    let mut text = String::new();
    let mut hidden = false;

    for line in user.lines().chain(env.split(',')) {
        match line.trim() {
            "read_cfg" | "" => {}
            "no_display" | "no_display=1" => hidden = true,
            _ => {
                text.push_str(line.trim_end());
                text.push('\n');
            }
        }
    }

    text.push_str("# Last1 Panel : mesure des parties (clés lues en dernier)\n");
    for option in ours.iter().filter(|o| !HIDDEN.contains(&o.as_str()) && o.as_str() != "read_cfg") {
        text.push_str(option);
        text.push('\n');
    }
    if hidden {
        text.push_str("alpha=0\nbackground_alpha=0\n");
    }
    text
}

/// Launch plan for this profile (already merged with the global settings).
pub fn plan(profile: &GameProfile, context: &Context) -> Plan {
    let mut plan = Plan::default();
    let overlay = profile.overlay == Some(true) && context.has("mangohud");

    // fps cap: DXVK's limiter (D3D9 to 11, and D3D12 through its DXGI) and
    // VKD3D-Proton's for Proton, MangoHud for native games
    if let Some(fps) = profile.fps_limit.filter(|fps| *fps > 0) {
        // Smooth Motion doubles frames after DXVK's limiter, so cap the game at
        // half and the screen gets the cap we want (NVIDIA's answer on the forum
        // thread "Smooth motion with 40 series has really bad input lag").
        // Otherwise the extra frames overshoot the screen and get dropped.
        let fps = if context.smooth_motion && context.nvidia && context.proton { (fps / 2).max(1) } else { fps };
        if context.proton {
            plan.dxvk.push(format!("dxgi.maxFrameRate = {fps}"));
            plan.dxvk.push(format!("d3d9.maxFrameRate = {fps}"));
            plan.set("VKD3D_FRAME_RATE", fps.to_string());
        } else if context.has("mangohud") {
            plan.mangohud.push(format!("fps_limit={fps}"));
        }
    }

    match profile.vsync {
        Toggle::App => {}
        Toggle::On | Toggle::Off => {
            let on = profile.vsync == Toggle::On;
            plan.dxvk.push(format!("dxgi.syncInterval = {}", u8::from(on)));
            plan.dxvk.push(format!("d3d9.presentInterval = {}", u8::from(on)));
            plan.set("VKD3D_SWAPCHAIN_PRESENT_MODE", if on { "FIFO" } else { "IMMEDIATE" });
            if context.nvidia {
                plan.set("__GL_SYNC_TO_VBLANK", if on { "1" } else { "0" });
            } else {
                plan.set("vblank_mode", if on { "3" } else { "0" });
                plan.set("MESA_VK_WSI_PRESENT_MODE", if on { "fifo" } else { "immediate" });
            }
        }
    }

    // Xalia (gamepad nav in launchers, Proton starts it next to the game) ate up
    // to half a core and 0.5 GB the whole run (seen on a tester's PC in
    // ARC Raiders). Never start it.
    plan.set("PROTON_USE_XALIA", "0");

    // low latency: only one frame queued ahead (D3D9, D3D11, D3D12)
    if profile.low_latency != LowLatency::App {
        plan.dxvk.push("dxgi.maxFrameLatency = 1".into());
        plan.dxvk.push("d3d9.maxFrameLatency = 1".into());
        plan.set("VKD3D_SWAPCHAIN_LATENCY_FRAMES", "1");
        // Ultra: NVIDIA Reflex for native Vulkan games too (dxvk-nvapi layer, off
        // by default). D3D11 games with Reflex already get it through dxvk-nvapi,
        // which Proton turns on anyway.
        if profile.low_latency == LowLatency::Ultra && context.nvidia {
            plan.set("DXVK_NVAPI_VKREFLEX", "1");
        }
    }

    if let Some(level) = profile.anisotropic.filter(|level| *level > 0) {
        let level = level.min(16);
        plan.dxvk.push(format!("d3d11.samplerAnisotropy = {level}"));
        plan.dxvk.push(format!("d3d9.samplerAnisotropy = {level}"));
        if context.nvidia {
            // NVIDIA OpenGL wants a power of two (4 = 16x)
            plan.set("__GL_LOG_MAX_ANISO", (31 - level.leading_zeros()).to_string());
        } else if context.amd {
            // RADV: every Vulkan game, D3D12 included
            plan.set("RADV_TEX_ANISO", level.to_string());
        }
    }

    if context.nvidia {
        if profile.dlss_latest == Some(true) {
            if context.has("dlss-swapper") {
                plan.wrappers.push("dlss-swapper".into());
            } else {
                // same vars as CachyOS's dlss-swapper script
                plan.set("PROTON_ENABLE_NGX_UPDATER", "1");
                for kind in ["RR", "SR", "FG"] {
                    plan.set(&format!("DXVK_NVAPI_DRS_NGX_DLSS_{kind}_OVERRIDE"), "on");
                }
                for kind in ["RR", "SR"] {
                    plan.set(
                        &format!("DXVK_NVAPI_DRS_NGX_DLSS_{kind}_OVERRIDE_RENDER_PRESET_SELECTION"),
                        "render_preset_latest",
                    );
                }
            }
        }
        // DLSS indicator (Proton CachyOS), Proton drops it when unset
        if profile.dlss_indicator == Some(true) {
            plan.set("PROTON_DLSS_INDICATOR", "1");
        }
        // Smooth Motion: the launcher decides, only where it works
        // (games/smooth_motion.rs). Its layer presents from an async compute
        // queue that messes with overlays (driver README: MangoHud, which we
        // chain for measuring, and the Steam overlay), so present from the
        // graphics queue instead.
        if context.smooth_motion {
            plan.set(super::smooth_motion::ENABLE, "1");
            plan.set(super::smooth_motion::QUEUE_FAMILY, "1");
        }
    }

    // HDR: Proton (10+, Proton CachyOS, GE-Proton) passes it to the desktop
    // through Wine's Wayland driver. PROTON_ENABLE_HDR needs PROTON_ENABLE_WAYLAND
    // (without it the game goes through XWayland, no HDR). DXVK_HDR lets DirectX
    // games see the HDR screen. "Automatic": HDR if a screen is in HDR.
    if profile.hdr == Some(true) || context.hdr_screen {
        plan.set("PROTON_ENABLE_WAYLAND", "1");
        plan.set("PROTON_ENABLE_HDR", "1");
        plan.set("DXVK_HDR", "1");
    }
    // Wine's Wayland driver has no main screen to ask for: it takes the one at
    // the top left, or guesses (Proton CachyOS, GE-Proton), unless it's told
    if let Some(screen) = context.main_screen.as_ref().filter(|_| context.proton) {
        plan.set("WAYLANDDRV_PRIMARY_MONITOR", screen.clone());
    }

    // gaming GPU isn't drawing the desktop: send the game to it (Vulkan and
    // OpenGL), like `prime-run`
    match &context.offload {
        Some(Offload::Nvidia) => {
            plan.set("__NV_PRIME_RENDER_OFFLOAD", "1");
            plan.set("__GLX_VENDOR_LIBRARY_NAME", "nvidia");
            plan.set("__VK_LAYER_NV_optimus", "NVIDIA_only");
        }
        Some(Offload::Mesa(device)) => plan.set("DRI_PRIME", device.clone()),
        None => {}
    }

    // CPU at full speed for every game, no setting needed: power-profiles-daemon (like
    // CachyOS's game-performance), else GameMode. Screen doesn't sleep mid game
    if context.has("powerprofilesctl") {
        plan.wrappers.splice(0..0, full_speed());
    } else if context.has("gamemoderun") {
        plan.wrappers.insert(0, "gamemoderun".into());
    }
    if context.has("systemd-inhibit") {
        plan.wrappers.splice(0..0, awake());
    }

    // MangoHud logs the run, hidden if not shown: one file per run in
    // `logs` (system/sessions.rs). A path with a comma would break
    // MANGOHUD_CONFIG, so no logging then. Session skipped this time
    // (games/measure.rs): no MangoHud at all, unless shown or used as fps cap.
    if let Some(dir) =
        context.logs.as_deref().filter(|dir| context.has("mangohud") && !dir.contains(',') && !context.skip_measure)
    {
        plan.mangohud.extend([
            "autostart_log=1".to_string(),
            "log_interval=0".to_string(),
            format!("output_folder={dir}"),
        ]);
        // several GPUs: load and clocks of the gaming one
        if let Some(slot) = &context.measured_gpu {
            plan.mangohud.push(format!("pci_dev={slot}"));
        }
    }

    // MangoHud: shown, or hidden but capping fps for a native game, or logging
    let measured = plan.mangohud.iter().any(|key| key == "autostart_log=1");
    if overlay || !plan.mangohud.is_empty() {
        plan.wrappers.push("mangohud".into());
        if overlay && !plan.mangohud.is_empty() {
            // keep the user's config (GOverlay...)
            plan.mangohud.insert(0, "read_cfg".into());
        } else if !overlay && measured && !context.mangohud_hides_logging {
            // hidden but running: up to 0.8.4, with no_display MangoHud stops
            // updating its metrics and autostart_log never kicks in (overlay.cpp,
            // update_hud_info). So run it normally, just transparent. Since 0.8.5
            // update_hud_info keeps going while autostart_log waits and while
            // logging, so no_display is fine there
            plan.mangohud.extend(["alpha=0".to_string(), "background_alpha=0".to_string()]);
        } else if !overlay {
            plan.mangohud.push("no_display".into());
        }
    }

    plan
}

/// Keys that hide MangoHud. Never added on top of a user config (if they have
/// one, they want to see it).
const HIDDEN: [&str; 3] = ["no_display", "alpha=0", "background_alpha=0"];

/// Game launched through Proton: one arg of the Steam command is the
/// `.../proton` script.
pub fn is_proton(args: &[String]) -> bool {
    args.iter().any(|arg| arg.ends_with("/proton"))
}

/// Steam app id of the running game. Steam sets these, first one wins.
pub fn steam_app_id(var: impl Fn(&str) -> Option<String>) -> Option<u32> {
    ["SteamAppId", "STEAM_COMPAT_APP_ID", "SteamGameId"]
        .iter()
        .find_map(|name| var(name).and_then(|value| value.parse().ok()).filter(|id| *id > 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(proton: bool, nvidia: bool, tools: &[&str]) -> Context {
        Context {
            proton,
            nvidia,
            amd: !nvidia,
            tools: tools.iter().map(|t| t.to_string()).collect(),
            ..Context::default()
        }
    }

    fn env(plan: &Plan) -> Vec<(String, String)> {
        plan.environment(|_| None)
    }

    fn get(vars: &[(String, String)], name: &str) -> Option<String> {
        vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }

    #[test]
    fn default_profile_changes_nothing() {
        // no powerprofilesctl: no performance mode through it
        let plan = plan(&GameProfile::default(), &ctx(true, true, &["mangohud", "dlss-swapper"]));
        assert_eq!(plan, Plan { env: vec![("PROTON_USE_XALIA".into(), "0".into())], ..Default::default() });
    }

    #[test]
    fn games_go_to_the_games_gpu() {
        use crate::system::gpu::{Gpu, Vendor, choose_games};
        let card = |vendor, slot: &str, boot_vga, integrated| Gpu {
            card: "card".into(),
            pci_slot: slot.into(),
            vendor,
            vendor_id: 0,
            device_id: 0,
            name: None,
            driver: None,
            driver_version: None,
            boot_vga,
            integrated,
            games: false,
            connectors: vec![],
        };
        // Ryzen + GTX 1650 laptop: game on the NVIDIA, and that's the one measured
        let mut gpus =
            vec![card(Vendor::Amd, "0000:05:00.0", true, true), card(Vendor::Nvidia, "0000:01:00.0", false, false)];
        choose_games(&mut gpus);
        let mut context = ctx(true, false, &["mangohud"]).with_gpus(&gpus);
        assert!(context.nvidia && !context.amd);
        context.logs = Some("/home/j/.local/share/last1-panel/parties".into());
        let vars = env(&plan(&GameProfile::default(), &context));
        assert_eq!(get(&vars, "__NV_PRIME_RENDER_OFFLOAD").as_deref(), Some("1"));
        assert_eq!(get(&vars, "__VK_LAYER_NV_optimus").as_deref(), Some("NVIDIA_only"));
        // ':' escaped since MangoHud splits options on ':' too
        assert!(get(&vars, "MANGOHUD_CONFIG").unwrap().contains(",pci_dev=0000\\:01\\:00.0,"));
        // Ryzen + Radeon laptop: Mesa, by card address
        let mut gpus =
            vec![card(Vendor::Amd, "0000:06:00.0", true, true), card(Vendor::Amd, "0000:03:00.0", false, false)];
        choose_games(&mut gpus);
        let context = ctx(true, false, &[]).with_gpus(&gpus);
        assert!(context.amd);
        assert_eq!(
            get(&env(&plan(&GameProfile::default(), &context)), "DRI_PRIME").as_deref(),
            Some("pci-0000_03_00_0")
        );
        // only one gpu: nothing more
        let mut gpus = vec![card(Vendor::Nvidia, "0000:01:00.0", true, false)];
        choose_games(&mut gpus);
        let context = ctx(true, false, &[]).with_gpus(&gpus);
        assert_eq!((context.offload, context.measured_gpu), (None, None));
    }

    #[test]
    fn only_aids_that_start_a_program_go_in_front_of_the_game() {
        use crate::exec::{FakeExec, Output};
        let refused = |why: &str| Output { status: 1, stdout: String::new(), stderr: why.into() };
        let all = ["systemd-inhibit", "dlss-swapper", "mangohud", "powerprofilesctl"];
        assert_eq!(working_aids(&FakeExec::new(), false), all);

        // CPU without the "performance" profile: powerprofilesctl would quit before the game.
        // GameMode takes over, never tried (it would start and stop for nothing)
        let old_cpu = || {
            FakeExec::new()
                .on_output("powerprofilesctl", refused("Cannot hold profile 'performance' as it is not available"))
        };
        let exec = old_cpu();
        assert_eq!(working_aids(&exec, false), [&all[..3], &["gamemoderun"]].concat());
        assert!(!exec.calls().iter().any(|(tool, _)| tool == "gamemoderun"));
        assert_eq!(working_aids(&old_cpu().without("gamemoderun"), false), all[..3]);

        // broken by an update, or refused by the session
        let broken =
            FakeExec::new().on_output("mangohud", refused("")).on_output("systemd-inhibit", refused("Access denied"));
        assert_eq!(working_aids(&broken, false), ["dlss-swapper", "powerprofilesctl"]);

        // on battery: performance mode isn't even tried
        let battery = FakeExec::new();
        assert_eq!(working_aids(&battery, true), all[..3]);
        assert!(!battery.calls().iter().any(|(tool, _)| tool == "powerprofilesctl"));
    }

    #[test]
    fn screen_stays_on_whatever_speeds_up_the_cpu() {
        let awake = ["systemd-inhibit", "--what=idle", "--who=Last1 Panel", "--why=Jeu en cours"];
        let wrappers = |tools: &[&str]| plan(&GameProfile::default(), &ctx(true, true, tools)).wrappers;
        assert_eq!(wrappers(&["systemd-inhibit"]), awake);
        assert_eq!(wrappers(&["systemd-inhibit", "gamemoderun"]), [&awake[..], &["gamemoderun"]].concat());
    }

    #[test]
    fn every_game_gets_the_cpu_at_full_speed() {
        let both = ["powerprofilesctl", "systemd-inhibit", "gamemoderun"];
        let ppd = plan(&GameProfile::default(), &ctx(true, true, &both)).wrappers;
        assert_eq!(
            ppd,
            [
                "systemd-inhibit",
                "--what=idle",
                "--who=Last1 Panel",
                "--why=Jeu en cours",
                "powerprofilesctl",
                "launch",
                "-p",
                "performance",
                "-r",
                "Last1 Panel : jeu en cours",
                "--"
            ]
        );
        // never game-performance's shutdown lock
        assert!(!ppd.iter().any(|arg| arg.contains("shutdown")));
        assert_eq!(plan(&GameProfile::default(), &ctx(true, true, &both[2..])).wrappers, ["gamemoderun"]);
    }

    #[test]
    fn proton_game_with_nvidia_like_settings() {
        let profile = GameProfile {
            fps_limit: Some(141),
            vsync: Toggle::Off,
            low_latency: LowLatency::Ultra,
            anisotropic: Some(16),
            dlss_latest: Some(true),
            smooth_motion: Some(true),
            ..Default::default()
        };
        let plan = plan(&profile, &ctx(true, true, &["dlss-swapper", "powerprofilesctl", "mangohud"]));
        let vars = env(&plan);
        assert_eq!(
            get(&vars, "DXVK_CONFIG").unwrap(),
            "dxgi.maxFrameRate = 141; d3d9.maxFrameRate = 141; dxgi.syncInterval = 0; d3d9.presentInterval = 0; \
             dxgi.maxFrameLatency = 1; d3d9.maxFrameLatency = 1; d3d11.samplerAnisotropy = 16; d3d9.samplerAnisotropy = 16"
        );
        assert_eq!(get(&vars, "VKD3D_FRAME_RATE").as_deref(), Some("141"));
        assert_eq!(get(&vars, "VKD3D_SWAPCHAIN_PRESENT_MODE").as_deref(), Some("IMMEDIATE"));
        assert_eq!(get(&vars, "VKD3D_SWAPCHAIN_LATENCY_FRAMES").as_deref(), Some("1"));
        assert_eq!(get(&vars, "DXVK_NVAPI_VKREFLEX").as_deref(), Some("1"));
        assert_eq!(get(&vars, "PROTON_USE_XALIA").as_deref(), Some("0"));
        assert_eq!(get(&vars, "__GL_SYNC_TO_VBLANK").as_deref(), Some("0"));
        assert_eq!(get(&vars, "__GL_LOG_MAX_ANISO").as_deref(), Some("4"));
        // Smooth Motion wanted but the launcher didn't pick it: nothing
        assert!(get(&vars, "NVPRESENT_ENABLE_SMOOTH_MOTION").is_none());
        // Proton: DXVK limiter, not MangoHud
        assert_eq!(
            plan.wrappers[..7],
            ["powerprofilesctl", "launch", "-p", "performance", "-r", "Last1 Panel : jeu en cours", "--"]
        );
        assert_eq!(plan.wrappers[7..], ["dlss-swapper"]);
        assert!(get(&vars, "MANGOHUD_CONFIG").is_none());
    }

    #[test]
    fn smooth_motion_decided_halves_the_game_and_presents_from_the_graphics_queue() {
        let profile = GameProfile { fps_limit: Some(141), smooth_motion: Some(true), ..Default::default() };
        let context = Context { smooth_motion: true, ..ctx(true, true, &["mangohud"]) };
        let vars = env(&plan(&profile, &context));
        assert_eq!(get(&vars, "NVPRESENT_ENABLE_SMOOTH_MOTION").as_deref(), Some("1"));
        assert_eq!(get(&vars, "NVPRESENT_QUEUE_FAMILY").as_deref(), Some("1"));
        // game at half before frame gen: 141 fps on screen
        assert!(get(&vars, "DXVK_CONFIG").unwrap().starts_with("dxgi.maxFrameRate = 70; d3d9.maxFrameRate = 70"));
        assert_eq!(get(&vars, "VKD3D_FRAME_RATE").as_deref(), Some("70"));
        // player's var wins
        let player =
            plan(&profile, &context).environment(|n| (n == "NVPRESENT_ENABLE_SMOOTH_MOTION").then(|| "0".into()));
        assert!(get(&player, "NVPRESENT_ENABLE_SMOOTH_MOTION").is_none());
        // never on AMD
        let amd = Context { smooth_motion: true, ..ctx(true, false, &[]) };
        assert!(get(&env(&plan(&profile, &amd)), "NVPRESENT_ENABLE_SMOOTH_MOTION").is_none());
    }

    #[test]
    fn dlss_without_cachyos_script_sets_its_variables() {
        let profile = GameProfile { dlss_latest: Some(true), ..Default::default() };
        let vars = env(&plan(&profile, &ctx(true, true, &[])));
        assert_eq!(get(&vars, "PROTON_ENABLE_NGX_UPDATER").as_deref(), Some("1"));
        assert_eq!(get(&vars, "DXVK_NVAPI_DRS_NGX_DLSS_SR_OVERRIDE").as_deref(), Some("on"));
        assert_eq!(
            get(&vars, "DXVK_NVAPI_DRS_NGX_DLSS_SR_OVERRIDE_RENDER_PRESET_SELECTION").as_deref(),
            Some("render_preset_latest")
        );
        // nothing NVIDIA on an AMD card
        assert_eq!(
            env(&plan(&profile, &ctx(true, false, &[]))),
            vec![("PROTON_USE_XALIA".to_string(), "0".to_string())]
        );
    }

    #[test]
    fn native_game_uses_mangohud_hidden_as_limiter() {
        let profile =
            GameProfile { fps_limit: Some(60), vsync: Toggle::On, anisotropic: Some(8), ..Default::default() };
        let plan = plan(&profile, &ctx(false, false, &["mangohud", "gamemoderun"]));
        let vars = env(&plan);
        assert_eq!(get(&vars, "MANGOHUD_CONFIG").as_deref(), Some("fps_limit=60,no_display"));
        // no power-profiles-daemon: GameMode for full speed
        assert_eq!(plan.wrappers, ["gamemoderun", "mangohud"]);
        assert_eq!(get(&vars, "vblank_mode").as_deref(), Some("3"));
        assert_eq!(get(&vars, "MESA_VK_WSI_PRESENT_MODE").as_deref(), Some("fifo"));
        assert_eq!(get(&vars, "RADV_TEX_ANISO").as_deref(), Some("8"));
    }

    #[test]
    fn overlay_keeps_the_user_mangohud_config() {
        let shown = GameProfile { overlay: Some(true), ..Default::default() };
        let plan_shown = plan(&shown, &ctx(true, true, &["mangohud"]));
        assert_eq!(plan_shown.wrappers, ["mangohud"]);
        assert!(get(&env(&plan_shown), "MANGOHUD_CONFIG").is_none(), "MangoHud file used as is");

        let limited = GameProfile { overlay: Some(true), fps_limit: Some(90), ..Default::default() };
        let vars = env(&plan(&limited, &ctx(false, true, &["mangohud"])));
        assert_eq!(get(&vars, "MANGOHUD_CONFIG").as_deref(), Some("read_cfg,fps_limit=90"));

        // no MangoHud: no overlay, nothing breaks
        assert!(plan(&shown, &ctx(true, true, &[])).wrappers.is_empty());
    }

    #[test]
    fn every_game_is_measured_by_hidden_mangohud() {
        let mut context = ctx(true, true, &["mangohud"]);
        context.logs = Some("/home/j/.local/share/last1-panel/parties".into());
        let plan = plan(&GameProfile::default(), &context);
        assert_eq!(plan.wrappers, ["mangohud"]);
        assert_eq!(
            get(&env(&plan), "MANGOHUD_CONFIG").as_deref(),
            Some(
                "autostart_log=1,log_interval=0,output_folder=/home/j/.local/share/last1-panel/parties,alpha=0,background_alpha=0"
            )
        );
        // never no_display while logging, MangoHud wouldn't start the log
        assert!(!get(&env(&plan), "MANGOHUD_CONFIG").unwrap().contains("no_display"));
        // user's MANGOHUD_CONFIG: they want to see it, nothing hidden
        let vars = plan.environment(|name| (name == "MANGOHUD_CONFIG").then(|| "fps,gpu_stats".to_string()));
        let config = get(&vars, "MANGOHUD_CONFIG").unwrap();
        assert!(config.starts_with("fps,gpu_stats,autostart_log=1") && !config.contains("alpha=0"), "{config}");
        // inherited MANGOHUD=1 (go-to-linux fps counter, GOverlay): their config
        // file, visible, and the run still measured
        let vars = plan.environment(|name| (name == "MANGOHUD").then(|| "1".to_string()));
        let config = get(&vars, "MANGOHUD_CONFIG").unwrap();
        assert!(config.starts_with("read_cfg,autostart_log=1"), "{config}");
        assert!(!config.contains("alpha=0") && !config.contains("no_display"), "{config}");
        // shown: user config plus logging
        let shown = GameProfile { overlay: Some(true), ..Default::default() };
        let vars = env(&super::plan(&shown, &context));
        assert!(get(&vars, "MANGOHUD_CONFIG").unwrap().starts_with("read_cfg,autostart_log=1"));
        assert!(!get(&vars, "MANGOHUD_CONFIG").unwrap().contains("alpha=0"));
        // no MangoHud: nothing
        context.tools.clear();
        assert_eq!(
            super::plan(&GameProfile::default(), &context),
            Plan { env: vec![("PROTON_USE_XALIA".into(), "0".into())], ..Default::default() }
        );
    }

    #[test]
    fn game_not_measured_this_time_runs_without_mangohud() {
        // NVIDIA card and MangoHud 0.8.4: four runs out of five without it
        let mut context = ctx(true, true, &["mangohud"]);
        context.logs = Some("/home/j/.local/share/last1-panel/parties".into());
        context.skip_measure = true;
        assert_eq!(
            plan(&GameProfile::default(), &context),
            Plan { env: vec![("PROTON_USE_XALIA".into(), "0".into())], ..Default::default() }
        );
        // shown by the player: their choice stays, no logging
        let shown = GameProfile { overlay: Some(true), ..Default::default() };
        let shown_plan = plan(&shown, &context);
        assert_eq!(shown_plan.wrappers, ["mangohud"]);
        assert!(get(&env(&shown_plan), "MANGOHUD_CONFIG").is_none(), "MangoHud file as is");
        // native game fps cap: kept, no logging
        let limited = GameProfile { fps_limit: Some(60), ..Default::default() };
        let native = plan(&limited, &Context { proton: false, ..context.clone() });
        assert_eq!(native.wrappers, ["mangohud"]);
        assert_eq!(get(&env(&native), "MANGOHUD_CONFIG").as_deref(), Some("fps_limit=60,no_display"));
        // measured run: same as before
        context.skip_measure = false;
        let measured = plan(&GameProfile::default(), &context);
        assert!(get(&env(&measured), "MANGOHUD_CONFIG").unwrap().ends_with(",alpha=0,background_alpha=0"));
    }

    #[test]
    fn mangohud_0_8_5_measures_hidden_by_no_display() {
        let mut context = ctx(true, true, &["mangohud"]);
        context.logs = Some("/home/j/.local/share/last1-panel/parties".into());
        context.mangohud_hides_logging = true;
        let plan = plan(&GameProfile::default(), &context);
        assert_eq!(plan.wrappers, ["mangohud"]);
        assert_eq!(
            get(&env(&plan), "MANGOHUD_CONFIG").as_deref(),
            Some("autostart_log=1,log_interval=0,output_folder=/home/j/.local/share/last1-panel/parties,no_display")
        );
        // user's MANGOHUD_CONFIG: they want to see it, nothing hidden
        let vars = plan.environment(|name| (name == "MANGOHUD_CONFIG").then(|| "fps".to_string()));
        let config = get(&vars, "MANGOHUD_CONFIG").unwrap();
        assert!(config.starts_with("fps,autostart_log=1") && !config.contains("no_display"), "{config}");
        // shown: nothing hidden either
        let shown = GameProfile { overlay: Some(true), ..Default::default() };
        let config = get(&env(&super::plan(&shown, &context)), "MANGOHUD_CONFIG").unwrap();
        assert!(config.starts_with("read_cfg,autostart_log=1") && !config.contains("no_display"), "{config}");
    }

    #[test]
    fn user_variables_win() {
        let profile = GameProfile { vsync: Toggle::Off, hdr: Some(true), ..Default::default() };
        let plan = plan(&profile, &ctx(true, true, &[]));
        let vars = plan.environment(|name| match name {
            "DXVK_CONFIG" => Some("dxgi.syncInterval = 1".into()),
            "PROTON_ENABLE_WAYLAND" => Some("0".into()),
            _ => None,
        });
        assert_eq!(
            get(&vars, "DXVK_CONFIG").as_deref(),
            Some("dxgi.syncInterval = 0; d3d9.presentInterval = 0; dxgi.syncInterval = 1")
        );
        assert!(get(&vars, "PROTON_ENABLE_WAYLAND").is_none(), "already set by the user");
        assert_eq!(get(&vars, "DXVK_HDR").as_deref(), Some("1"));
        assert_eq!(get(&vars, "PROTON_ENABLE_HDR").as_deref(), Some("1"));
    }

    #[test]
    fn automatic_hdr_follows_the_screen() {
        let auto = GameProfile::default();
        let mut context = ctx(true, false, &[]);
        assert!(get(&env(&plan(&auto, &context)), "PROTON_ENABLE_HDR").is_none());
        // screen in HDR: game too, through Wine's Wayland driver
        context.hdr_screen = true;
        let vars = env(&plan(&auto, &context));
        for name in ["PROTON_ENABLE_WAYLAND", "PROTON_ENABLE_HDR", "DXVK_HDR"] {
            assert_eq!(get(&vars, name).as_deref(), Some("1"), "{name}");
        }
        // "Automatic" picked for one game, over "On" for all of them: the same
        let global = GameProfile { hdr: Some(true), ..Default::default() };
        let game = GameProfile { hdr: Some(false), ..Default::default() }.merged_over(&global);
        assert_eq!(get(&env(&plan(&game, &context)), "PROTON_ENABLE_HDR").as_deref(), Some("1"));
        context.hdr_screen = false;
        assert!(get(&env(&plan(&game, &context)), "PROTON_ENABLE_HDR").is_none());
        assert_eq!(get(&env(&plan(&global, &context)), "PROTON_ENABLE_HDR").as_deref(), Some("1"));
    }

    #[test]
    fn games_are_told_the_main_screen_the_player_picked() {
        let mut context = ctx(true, false, &[]);
        let told = |context: &Context| get(&env(&plan(&GameProfile::default(), context)), "WAYLANDDRV_PRIMARY_MONITOR");
        assert_eq!(told(&context), None);
        context.main_screen = Some("DP-2".into());
        assert_eq!(told(&context).as_deref(), Some("DP-2"));
        context.proton = false;
        assert_eq!(told(&context), None);
    }

    #[test]
    fn user_mangohud_config_keeps_our_limiter() {
        let limited = GameProfile { fps_limit: Some(60), ..Default::default() };
        let plan = plan(&limited, &ctx(false, true, &["mangohud"]));
        let vars = plan.environment(|name| (name == "MANGOHUD_CONFIG").then(|| "fps,frametime".to_string()));
        assert_eq!(get(&vars, "MANGOHUD_CONFIG").as_deref(), Some("fps,frametime,fps_limit=60"));
    }

    #[test]
    fn recognises_proton_and_app_ids() {
        let args: Vec<String> = [
            "/home/j/.local/share/Steam/ubuntu12_32/reaper",
            "SteamLaunch",
            "AppId=1091500",
            "--",
            "/usr/share/steam/compatibilitytools.d/proton-cachyos/proton",
            "waitforexitandrun",
            "/games/Cyberpunk2077.exe",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(is_proton(&args));
        assert!(!is_proton(&["/games/factorio/bin/x64/factorio".to_string()]));
        assert_eq!(steam_app_id(|name| (name == "SteamAppId").then(|| "1091500".to_string())), Some(1091500));
        assert_eq!(steam_app_id(|name| (name == "SteamAppId").then(|| "0".to_string())), None);
        assert_eq!(steam_app_id(|_| None), None);
    }

    #[test]
    fn goverlay_config_then_our_measurement_keys() {
        let ours = vec![
            "read_cfg".to_string(),
            "no_display".into(),
            "autostart_log=1".into(),
            "output_folder=/home/a/p".into(),
            "pci_dev=0000:03:00.0".into(),
        ];
        let file = merged_mangohud_file("fps\nautostart_log=0\n", "", &ours);
        // in the file, no '\\' on the card: MangoHud reads it as is
        assert_eq!(
            file,
            "fps\nautostart_log=0\n# Last1 Panel : mesure des parties (clés lues en dernier)\nautostart_log=1\noutput_folder=/home/a/p\npci_dev=0000:03:00.0\n"
        );
        // player hid MangoHud (MANGOHUD_CONFIG=read_cfg,no_display): go transparent
        // instead, no_display blocks the log
        let file = merged_mangohud_file("fps\nbackground_alpha=0.6\n", "read_cfg,no_display", &ours);
        assert_eq!(
            file,
            "fps\nbackground_alpha=0.6\n# Last1 Panel : mesure des parties (clés lues en dernier)\nautostart_log=1\noutput_folder=/home/a/p\npci_dev=0000:03:00.0\nalpha=0\nbackground_alpha=0\n"
        );
    }
}
