//! The report read on a PC in English: no French word, unit or spacing left in it.
//! The language is one switch for the whole process, so this runs away from the unit tests.

use last1_panel_core::exec::{FakeExec, Output};
use last1_panel_core::games::{framegen, player_setup, smooth_motion, steam, vdf};
use last1_panel_core::i18n;
use last1_panel_core::settings::Settings;
use last1_panel_core::system::desktop::Desktop;
use last1_panel_core::system::diagnostic::{self, LastLaunch, Sources};
use last1_panel_core::system::game_context::GameContext;
use last1_panel_core::system::gpu::{Gpu, Vendor};
use last1_panel_core::system::sessions::GameSession;
use std::fs;
use std::path::Path;

fn write(path: impl AsRef<Path>, text: &str) {
    fs::create_dir_all(path.as_ref().parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn check(text: &str) {
    let french = |word: &str| {
        word.chars().any(|c| "àâçéèêëîïôûùüœÀÂÇÉÈÊÎÔÛŒ«»\u{202f}".contains(c))
            || ["Go", "Mo", "tr/min", "i/s", ":", ";", "?", "à", "du", "le", "la", "les", "sur", "carte", "jeu"]
                .contains(&word.trim_matches(|c| "(),.".contains(c)))
    };
    for line in text.lines() {
        // a lone `?` is what couldn't be read
        let left: Vec<&str> = line.split(' ').filter(|word| *word != "?" && french(word)).collect();
        assert!(left.is_empty(), "{left:?} in: {line}");
    }
}

#[test]
fn no_french_in_the_english_report() {
    i18n::set_english(true);
    let dir = tempfile::tempdir().unwrap();
    let (sys, dev, proc_dir) = (dir.path().join("sys"), dir.path().join("dev"), dir.path().join("proc"));
    write(proc_dir.join("cpuinfo"), "model name\t: AMD Ryzen 9 7950X3D 16-Core Processor\n");
    write(proc_dir.join("meminfo"), "MemTotal: 15728640 kB\n");
    write(
        proc_dir.join("swaps"),
        "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t2097152\t2097152\t100\n/swapfile file\t16777216\t7340032\t-2\n",
    );
    write(proc_dir.join("sys/vm/swappiness"), "150\n");
    write(
        proc_dir.join("bus/input/devices"),
        "I: Bus=0003 Vendor=046d Product=c547 Version=0111\nN: Name=\"Logitech USB Receiver\"\nH: Handlers=mouse0 event3 \n\n\
         I: Bus=0003 Vendor=1532 Product=0084 Version=0111\nN: Name=\"Razer DeathAdder V2\"\nH: Handlers=mouse1 event4 \n",
    );
    write(sys.join("class/dmi/id/chassis_type"), "3\n");
    write(sys.join("bus/pci/devices/0000:01:00.0/current_link_width"), "4\n");
    write(sys.join("bus/pci/devices/0000:01:00.0/max_link_width"), "16\n");

    // the two cards of a PC: each line then says which one it is about
    let card = |card: &str, slot: &str, vendor, driver: &str, games| Gpu {
        card: card.into(),
        pci_slot: slot.into(),
        vendor,
        vendor_id: 0x10de,
        device_id: 0x2786,
        name: Some(format!("Card in {slot}")),
        driver: Some(driver.into()),
        driver_version: Some("580.95.05".into()),
        boot_vga: games,
        integrated: false,
        games,
        connectors: Vec::new(),
    };
    let gpus = [
        card("card1", "0000:01:00.0", Vendor::Nvidia, "nvidia", true),
        card("card2", "0000:02:00.0", Vendor::Amd, "amdgpu", false),
    ];
    let exec = FakeExec::new().on("powerprofilesctl", "balanced\n").on_args(
        "pacman",
        &["-Q", "nvidia-utils"],
        Output { stdout: "nvidia-utils 600.10-1\n".into(), ..Default::default() },
    );
    let context = GameContext {
        samples: 40,
        on_battery: true,
        platform_profiles: vec!["balanced".into()],
        cpu_preferences: vec!["balance_performance".into()],
        gpu_power_limit: Some(80.0),
        gpu_power_limit_max: Some(125.0),
        gpu_throttle: vec!["power".into(), "thermal".into()],
        gpu_vram_total: Some(8.0),
        cpu_power_limit: Some(35.0),
        cpu_power_limit_short: Some(90.0),
        cpu_thermal_throttles: 12,
        nvidia_powerd: Some(false),
        through_other_gpu: true,
        zram_used_max: Some(9.5),
        swap_disk_max: Some(2.0),
        steam_shaders: true,
        lsfg_settings: smooth_motion::lsfg_settings(|name| {
            ["LSFGVK_MULTIPLIER", "LSFGVK_FLOW_SCALE", "LSFGVK_PERFORMANCE_MODE", "LSFGVK_PACING_MODE"]
                .contains(&name)
                .then(|| "2".into())
        }),
        ..Default::default()
    };
    assert!(context.lsfg_settings.is_some());
    let session = |limit| GameSession {
        program: "PioneerGame.exe".into(),
        started: "2026-10-19 20:00".into(),
        minutes: 40.0,
        limit,
        fps_average: 77.0,
        fps_one_percent_low: 52.0,
        cpu_mhz: 3100.0,
        cpu_power: 35.0,
        cpu_temp_max: 97.0,
        gpu_power: 79.0,
        gpu_temp_max: 86.0,
        vram_max: 7.9,
        ram_max: 14.0,
        swap_max: 9.0,
        spikes_50: 3,
        spike_minutes: vec![1.5],
        frames_25_50: 12,
        context: Some(context.clone()),
        ..Default::default()
    };
    let settings = Settings::default();

    for go_to_linux in [false, true] {
        let report = diagnostic::run(&Sources {
            sys: &sys,
            dev: &dev,
            proc_dir: &proc_dir,
            exec: &exec,
            env: &|_| None,
            next_login_env: &|_| None,
            settings: &settings,
            gpus: &gpus,
            desktop: Desktop::Plasma,
            default_proton: Some("proton-cachyos-slr".into()),
            recent_games: vec!["ARC Raiders (proton_experimental)".into()],
            last_launch: Some(LastLaunch {
                name: "ARC Raiders".into(),
                seconds: 7200,
                measured: true,
                logged: false,
                skipped: false,
                shader_cache_mb: Some(1840),
            }),
            version: "0.1.0.r56".into(),
            go_to_linux_version: None,
            pcie_in_game: Vec::new(),
            gamemode_allowed: false,
            psr_off: false,
            precache: None,
            sessions: ["cpu", "cpu", "cpu", "gpu", "cap", "loading"].map(session).to_vec(),
            mangohud: !go_to_linux,
            wrapped_games: Some((1, 3)),
            go_to_linux,
            can_zram: true,
            pacman: true,
            updates: vec!["nvidia-utils".into(), "linux-cachyos".into()],
            minimal_textures: Vec::new(),
            lowest_settings: Vec::new(),
            lowerable_textures: vec!["PioneerGame.exe".into()],
            textures_lowered: Vec::new(),
        });
        for id in ["driver-update", "driver-restart", "cpu-limited", "vram-full", "measure"] {
            assert!(report.checks.iter().any(|c| c.id == id), "{id} not in {:?}", report.checks);
        }
        assert!(report.text.contains("Memory: 15 GB\n") && report.text.contains(", 40 min: 77 FPS"), "{}", report.text);
        check(&report.text);
    }

    // what the report adds about the player's own settings
    let config = dir.path().join("config");
    write(config.join("lsfg-vk/conf.toml"), "version = 2\n[[profile]]\nmultiplier = 2\n");
    let install_dir = dir.path().join("game");
    write(install_dir.join("OptiScaler.ini"), "[FrameGen]\nFGType=optifg\n[Upscalers]\nDx12Upscaler=fsr31\n");
    let game = steam::Game {
        app_id: 1,
        name: "ARC Raiders".into(),
        install_dir,
        launch_options: "PROTON_ENABLE_NVAPI=1 %command% -dx12 -fullscreen".into(),
        wrapped: false,
    };
    let mut facts = player_setup::facts(dir.path(), &game, "/home/a");
    assert!(facts.len() >= 3, "{facts:?}");
    facts.extend(framegen::player_tools(&config));
    for (name, value) in facts {
        check(&name);
        check(&value);
    }
    let logs = dir.path().join("logs");
    write(logs.join("1-ARC Raiders.log"), "");
    check(&framegen::summary(&logs).unwrap());
    for broken in ["\"a", "{", "\"a\" { } }", "\"a\" {", "\"a\""] {
        check(&vdf::parse(broken).unwrap_err().to_string());
    }
}
