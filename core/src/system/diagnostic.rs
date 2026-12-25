//! In-game performance diagnostic: what on this PC costs fps compared to Windows. It reads
//! the system as is (sysfs, /proc, /dev, session env, Last1 Panel settings) and never
//! changes anything by itself. go-to-linux ("Games and performance") sets the system tweaks
//! at install. Elsewhere, or if one is missing, each fixable check gets its button (Fix,
//! system/repair.rs).

use crate::exec::Exec;
use crate::games::profile::LowLatency;
use crate::i18n::{colon, gb, semicolon, t};
use crate::settings::Settings;
use crate::system::desktop::Desktop;
use crate::system::game_context::GameContext;
use crate::system::gpu::{Gpu, Vendor};
use crate::system::packages;
use crate::system::sessions::GameSession;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Problem,
    Warning,
    Info,
    Ok,
}

/// What Last1 Panel fixes in one click: its own settings and system ones (password asked
/// once).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fix {
    /// Low latency back on for games (game setting), everywhere.
    LowLatency,
    /// Install MangoHud (password) to measure matches.
    InstallMangoHud,
    /// Last1 Panel launch option on every Steam game (Steam closed while writing it, then
    /// reopened).
    WrapGames,
    /// System settings the way go-to-linux sets them (system/repair.rs): performance mode,
    /// ntsync module, 12 GB shader cache, split locks not slowed down, games on the 3D
    /// V-Cache, kernel scheduler.
    Performance,
    Ntsync,
    ShaderCache,
    SplitLock,
    X3dCache,
    Scheduler,
    /// Compressed memory (zram-generator, like CachyOS).
    Zram,
    /// Reboot (shader cache set for next login, new driver installed).
    Restart,
    /// Install Vulkan drivers (64 and 32 bit).
    VulkanDriver,
    /// Update the system, gpu driver included (`pacman -Syu`).
    SystemUpdate,
    /// Move the Hyprland desktop to Lua (Hyprland 0.57+): config and scripts converted and
    /// checked, old one kept (display/hypr_migrate.rs).
    HyprlandLua,
    /// GameMode ready to put the cpu in performance while gaming: installed (pacman) and the
    /// user in its `gamemode` group.
    GameMode,
    /// Panel Self Refresh off (laptop screen on an Intel or AMD chip), from next boot.
    PanelSelfRefresh,
    /// CPU power limits (RAPL) handed to the player's account so the service can raise them
    /// while gaming (power_limit.rs).
    CpuPowerLimit,
    /// Games gpu at max power, held by LACT (installed and started if needed).
    GpuPowerMax,
    /// Razer laptop controller opened to the player's account: Boost mode and max fans while
    /// gaming (razer.rs).
    RazerCooling,
    /// Texture quality down one notch in the game whose match filled vram (Unreal Engine games
    /// under Proton, steam::lower_textures).
    GameTextures,
}

/// Last match (3 min at least, not loading) that filled vram, and how much vram (GB).
pub fn vram_full(sessions: &[GameSession]) -> Option<(&GameSession, f64)> {
    sessions
        .iter()
        .filter(|s| s.limit != "loading" && s.minutes >= 3.0)
        .take(5)
        .find_map(|s| s.context.as_ref()?.gpu_vram_total.filter(|total| s.vram_max >= total * 0.95).map(|t| (s, t)))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub level: Level,
    pub title: String,
    pub detail: String,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Worst first.
    pub checks: Vec<Check>,
    /// What was read (cpu, gpu, driver, kernel...).
    pub facts: Vec<(String, String)>,
    /// Last matches measured by MangoHud (fps, limit).
    pub sessions: Vec<GameSession>,
    /// All of it as text, to copy for support.
    pub text: String,
    /// PC installed by go-to-linux, which sets the tweaks itself. Otherwise each check says
    /// how to fix it.
    pub go_to_linux: bool,
}

/// What the diagnostic reads: the real system, or a fake one for tests.
pub struct Sources<'a> {
    pub sys: &'a Path,
    pub dev: &'a Path,
    pub proc_dir: &'a Path,
    pub exec: &'a dyn Exec,
    /// Session env (what Steam and its games inherit).
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// Env for the next login (/etc/environment).
    pub next_login_env: &'a dyn Fn(&str) -> Option<String>,
    pub settings: &'a Settings,
    pub gpus: &'a [Gpu],
    pub desktop: Desktop,
    /// Steam's default compat tool (`proton-cachyos...`).
    pub default_proton: Option<String>,
    /// Last games launched and their Proton (`ARC Raiders (proton_experimental)`).
    pub recent_games: Vec<String>,
    /// Last game launched through Last1 Panel (paths::last_launch_file).
    pub last_launch: Option<LastLaunch>,
    /// Last1 Panel version (update::installed_version).
    pub version: String,
    /// go-to-linux version (/usr/local/lib/gtl/VERSION).
    pub go_to_linux_version: Option<String>,
    /// Widest PCIe link seen during the last match, per card (PCI slot). At idle the driver
    /// can narrow it.
    pub pcie_in_game: Vec<GameLink>,
    /// The user can use GameMode (gamemode_allowed).
    pub gamemode_allowed: bool,
    /// Panel Self Refresh already off (psr_off).
    pub psr_off: bool,
    /// Shaders Steam is compiling right now (games/shaders.rs).
    pub precache: Option<crate::games::shaders::Precache>,
    /// Last measured matches (MangoHud logs, system/sessions.rs).
    pub sessions: Vec<GameSession>,
    /// MangoHud installed (match measuring).
    pub mangohud: bool,
    /// Installed Steam games: how many go through Last1 Panel, out of how many.
    pub wrapped_games: Option<(usize, usize)>,
    /// PC installed by go-to-linux (/var/lib/gtl).
    pub go_to_linux: bool,
    /// zram-generator installed, or installable (pacman).
    pub can_zram: bool,
    /// pacman (Arch, CachyOS): drivers checked against the repos.
    pub pacman: bool,
    /// Packages with a newer version out (system/packages.rs).
    pub updates: Vec<String>,
    /// Match programs whose textures are already at the lowest (steam::texture_quality).
    pub minimal_textures: Vec<String>,
    /// Match programs with every graphics setting at the lowest (steam::unreal_settings).
    pub lowest_settings: Vec<String>,
    /// Match programs whose texture quality can go down a notch (steam::texture_quality
    /// above 0).
    pub lowerable_textures: Vec<String>,
    /// Programs Last1 Panel already lowered textures for after their last match (the next one
    /// tells if it was enough).
    pub textures_lowered: Vec<String>,
}

/// Var set for every session in /etc/environment (pam_env). Steam inherits it even when this
/// process comes from a system service (go-to-linux) that doesn't have it.
pub fn etc_environment(name: &str) -> Option<String> {
    environment_value(&fs::read_to_string("/etc/environment").ok()?, name)
}

/// A var the way games get it: from Steam's env if it's running (games inherit it), else
/// the desktop's (Hyprland, KWin, GNOME Shell), else ours. Only this user's processes are
/// readable, other users' get skipped.
pub fn game_env(proc_dir: &Path, name: &str) -> Option<String> {
    for comm in ["steam", "Hyprland", "kwin_wayland", "gnome-shell"] {
        let Ok(entries) = fs::read_dir(proc_dir) else { break };
        let environ = entries.flatten().find_map(|entry| {
            let numeric = entry.file_name().to_str().is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
            (numeric && read(&entry.path().join("comm")).as_deref() == Some(comm))
                .then(|| fs::read(entry.path().join("environ")).ok())
                .flatten()
        });
        if let Some(environ) = environ {
            let prefix = format!("{name}=");
            return environ
                .split(|&b| b == 0)
                .find_map(|var| var.strip_prefix(prefix.as_bytes()))
                .map(|value| String::from_utf8_lossy(value).into_owned())
                .filter(|value| !value.is_empty());
        }
    }
    std::env::var(name).ok()
}

pub(crate) fn environment_value(text: &str, name: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let (key, value) = line.trim().strip_prefix("export ").unwrap_or(line.trim()).split_once('=')?;
        (key.trim() == name).then(|| value.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty())
    })
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Panel Self Refresh off: on the kernel cmdline, or in modprobe.d (by Last1 Panel or by
/// hand) for next boot. `limine`: CachyOS with Limine, where older versions left our file
/// without managing to put it in the boot image, so it only counts if it says that was done.
pub fn psr_off(cmdline: &Path, modprobe_d: &Path, limine: bool) -> bool {
    let off = |text: &str| {
        text.split_whitespace().any(|word| {
            word.ends_with("enable_psr=0")
                || word.strip_prefix("amdgpu.dcdebugmask=").or_else(|| word.strip_prefix("dcdebugmask=")).is_some_and(
                    |mask| u32::from_str_radix(mask.trim_start_matches("0x"), 16).is_ok_and(|mask| mask & 0x10 != 0),
                )
        })
    };
    read(cmdline).is_some_and(|text| off(&text))
        || fs::read_dir(modprobe_d).into_iter().flatten().flatten().any(|entry| {
            let without_effect = |text: &str| {
                limine
                    && entry.file_name() == crate::system::repair::PSR_FILE
                    && !text.contains(crate::system::repair::PSR_DONE)
            };
            fs::read_to_string(entry.path()).is_ok_and(|text| {
                !without_effect(&text) && text.lines().any(|line| !line.starts_with('#') && off(line))
            })
        })
}

/// Driver of the laptop screen (eDP) if it's lit on an Intel or AMD chip.
fn psr_panel<'a>(sys: &Path, gpus: &'a [Gpu]) -> Option<&'a str> {
    gpus.iter().find_map(|gpu| {
        let driver = gpu.driver.as_deref().filter(|driver| ["i915", "xe", "amdgpu"].contains(driver))?;
        let connected = fs::read_dir(sys.join("class/drm")).ok()?.flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(&format!("{}-eDP-", gpu.card))
                && read(&entry.path().join("status")).as_deref() == Some("connected")
        });
        connected.then_some(driver)
    })
}

/// PCIe link between a gpu and the motherboard.
#[derive(Debug, PartialEq)]
struct SlotLink {
    /// Current width (lanes).
    current: u32,
    /// What the card supports.
    card: u32,
    /// What the slot supports (cpu or chipset port).
    slot: Option<u32>,
    /// Current speed in GT/s (16 is PCIe 4.0).
    speed: Option<f64>,
}

/// Widest (and fastest) link seen during the last match for one card
/// (paths::pcie_in_game_file).
#[derive(Debug, Clone, PartialEq)]
pub struct GameLink {
    /// PCI slot of the card (`0000:01:00.0`).
    pub slot: String,
    pub width: u32,
    /// GT/s.
    pub speed: Option<f64>,
}

/// `x8 at PCIe 4.0` (16 GT/s), or just `x8` without the speed.
fn link_text(width: u32, speed: Option<f64>) -> String {
    let generation = speed.and_then(|gts| {
        [(2.5, "1.0"), (5.0, "2.0"), (8.0, "3.0"), (16.0, "4.0"), (32.0, "5.0"), (64.0, "6.0")]
            .iter()
            .find(|(value, _)| (gts - value).abs() < 0.1)
            .map(|(_, name)| *name)
    });
    match generation {
        Some(generation) => t(&format!("x{width} en PCIe {generation}"), &format!("x{width} at PCIe {generation}")),
        None => format!("x{width}"),
    }
}

/// Lanes the card really has: these models only wire 8 (or 4) even when the chip says 16
/// (RTX 5060 Ti shows as x16 to the kernel). At x8 in an x16 slot they're working as intended.
fn design_lanes(name: Option<&str>) -> u32 {
    const X8: [&str; 11] = [
        "RTX 5060", "RTX 5050", "RTX 4060", "RTX 3050", "RX 7600", "RX 6600", "RX 6650", "Arc A380", "Arc A310",
        "Arc B570", "Arc B580",
    ];
    const X4: [&str; 2] = ["RX 6500", "RX 6400"];
    let name = name.unwrap_or_default();
    if X4.iter().any(|model| name.contains(model)) {
        4
    } else if X8.iter().any(|model| name.contains(model)) {
        8
    } else {
        32
    }
}

/// AMD and Intel cards have their own PCIe switch, so the slot link is at the top of that
/// switch (same vendor as the chip), not the chip's own link which stays inside the card.
fn slot_link(device: &Path, vendor_id: u32) -> Option<SlotLink> {
    // card asleep (laptop, igpu driving the screen): its link is down, reading it would
    // give nonsense
    if read(&device.join("power/runtime_status")).as_deref() == Some("suspended") {
        return None;
    }

    let is_pci = |path: &Path| {
        path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
            name.len() == 12 && name.as_bytes()[4] == b':' && name.as_bytes()[7] == b':' && name.as_bytes()[10] == b'.'
        })
    };
    let vendor =
        |path: &Path| read(&path.join("vendor")).and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok());
    // valid PCIe widths. A card that's off answers 63
    let width = |path: &Path, name: &str| {
        read(&path.join(name)).and_then(|v| v.parse::<u32>().ok()).filter(|w| [1, 2, 4, 8, 12, 16, 32].contains(w))
    };
    let mut top = fs::canonicalize(device).unwrap_or_else(|_| device.to_path_buf());
    while let Some(parent) = top.parent().filter(|p| is_pci(p) && vendor(p) == Some(vendor_id)) {
        top = parent.to_path_buf();
    }
    Some(SlotLink {
        current: width(&top, "current_link_width")?,
        card: width(&top, "max_link_width")?,
        slot: top.parent().filter(|p| is_pci(p)).and_then(|p| width(p, "max_link_width")),
        // `16.0 GT/s PCIe`, or `Unknown` when the kernel doesn't know
        speed: read(&top.join("current_link_speed"))
            .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
            .filter(|gts| *gts > 0.0),
    })
}

/// Current width and speed of a card's link to the motherboard (sampled during matches by
/// the session service).
pub fn link_now(sys: &Path, gpu: &Gpu) -> Option<(u32, Option<f64>)> {
    slot_link(&sys.join("bus/pci/devices").join(&gpu.pci_slot), gpu.vendor_id).map(|link| (link.current, link.speed))
}

/// AMD driver: the link follows the load (pp_dpm_pcie, current level marked `*`). Narrow at
/// idle, it widens in game.
fn amd_idle_link(device: &Path) -> bool {
    let Some(levels) = read(&device.join("pp_dpm_pcie")) else { return false };
    let levels: Vec<(u32, bool)> = levels
        .lines()
        .filter_map(|line| {
            let width =
                line.split_whitespace().find_map(|word| word.trim_end_matches(',').strip_prefix('x')?.parse().ok())?;
            Some((width, line.trim_end().ends_with('*')))
        })
        .collect();
    let widest = levels.iter().map(|(width, _)| *width).max();
    levels.iter().any(|(width, current)| *current && Some(*width) < widest)
}

/// Can the user use GameMode? Its polkit rule only lets `gamemode` group members change the
/// cpu mode. No group (no GameMode, other distro): nothing to say.
pub fn gamemode_allowed(group_file: &Path, user: &str) -> bool {
    let Ok(text) = fs::read_to_string(group_file) else { return true };
    text.lines()
        .find(|line| line.starts_with("gamemode:"))
        .is_none_or(|line| line.rsplit(':').next().unwrap_or_default().split(',').any(|member| member.trim() == user))
}

/// Last game launched through Last1 Panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastLaunch {
    pub name: String,
    /// How many seconds ago.
    pub seconds: u64,
    /// MangoHud was supposed to measure it (`autostart_log=1` in MANGOHUD_CONFIG).
    pub measured: bool,
    /// A MangoHud log got written since (it writes during the match).
    pub logged: bool,
    /// Skipped on purpose: one match in five where measuring slows the game
    /// (games/measure.rs).
    pub skipped: bool,
    /// This game's Steam shader cache (shadercache/<appid>: Fossilize, DXVK, VKD3D-Proton,
    /// driver), in MB.
    pub shader_cache_mb: Option<u64>,
}

/// "5 min ago".
fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => t("à l'instant", "just now"),
        60..3600 => t(&format!("il y a {} min", seconds / 60), &format!("{} min ago", seconds / 60)),
        3600..86400 => t(&format!("il y a {} h", seconds / 3600), &format!("{} h ago", seconds / 3600)),
        _ => t(&format!("il y a {} j", seconds / 86400), &format!("{} days ago", seconds / 86400)),
    }
}

fn check(id: &'static str, level: Level, title: String, detail: String) -> Check {
    Check { id, level, title, detail, fix: None }
}

pub fn run(src: &Sources) -> Report {
    let mut facts: Vec<(String, String)> = Vec::new();
    // at the top of the report, so you see right away if the PC is up to date
    facts.push(("Last1 Panel".to_string(), src.version.clone()));
    if let Some(version) = &src.go_to_linux_version {
        facts.push(("go-to-linux".to_string(), version.clone()));
    }
    let mut checks = Vec::new();
    let unknown = || "?".to_string();

    // cpu
    let cpu = read(&src.proc_dir.join("cpuinfo")).and_then(|text| {
        text.lines()
            .find_map(|l| l.strip_prefix("model name").map(|v| v.trim_start_matches([' ', '\t', ':']).to_string()))
    });
    facts.push((t("Processeur", "CPU"), cpu.unwrap_or_else(unknown)));

    let cpufreq = src.sys.join("devices/system/cpu/cpu0/cpufreq");
    let governor = read(&cpufreq.join("scaling_governor"));
    facts.push((
        t("Fréquence du processeur", "CPU frequency"),
        format!(
            "{} / {} / {}",
            read(&cpufreq.join("scaling_driver")).unwrap_or_else(unknown),
            governor.clone().unwrap_or_else(unknown),
            read(&cpufreq.join("energy_performance_preference")).unwrap_or_else(|| "-".into())
        ),
    ));

    let power_profile = src
        .exec
        .run("powerprofilesctl", &["get".into()])
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty());
    facts.push((
        t("Profil d'énergie", "Power profile"),
        power_profile.clone().unwrap_or_else(|| {
            // without power-profiles-daemon the governor (above) decides alone. Nothing's
            // missing, ppd is just a mode picker
            if src.exec.which("powerprofilesctl").is_none() {
                if governor.as_deref() == Some("performance") {
                    t(
                        "inutile : processeur réglé directement en performance",
                        "not needed: CPU set straight to performance",
                    )
                } else {
                    t("aucun : le gouverneur décide", "none: the governor decides")
                }
            } else {
                unknown()
            }
        }),
    ));

    let scheduler = (read(&src.sys.join("kernel/sched_ext/state")).as_deref() == Some("enabled"))
        .then(|| read(&src.sys.join("kernel/sched_ext/root/ops")))
        .flatten();
    facts.push((
        t("Ordonnanceur", "Scheduler"),
        scheduler.clone().unwrap_or_else(|| t("celui du noyau", "the kernel's")),
    ));

    let osrelease = read(&src.proc_dir.join("sys/kernel/osrelease"));
    // `7.2.7-arch1-1` gives (7, 2)
    let kernel = osrelease.as_deref().and_then(|release| {
        let mut numbers = release.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().ok());
        Some((numbers.next()??, numbers.next()??))
    });
    facts.push((t("Noyau", "Kernel"), osrelease.unwrap_or_else(unknown)));
    facts.push((t("Bureau", "Desktop"), format!("{:?}", src.desktop)));

    for gpu in src.gpus {
        // its role, when there's more than one card
        let role = match (src.gpus.len() > 1, gpu.games, gpu.integrated) {
            (true, true, _) => t(" — carte des jeux", " — games card"),
            (true, false, true) => t(" — puce intégrée", " — integrated chip"),
            _ => String::new(),
        };
        facts.push((
            format!("{} {}", t("Carte", "Card"), gpu.card),
            format!(
                "{} ({}{}){role}",
                gpu.name.clone().unwrap_or_else(|| format!("{:04x}:{:04x}", gpu.vendor_id, gpu.device_id)),
                gpu.driver.clone().unwrap_or_else(unknown),
                gpu.driver_version.as_ref().map(|v| format!(" {v}")).unwrap_or_default()
            ),
        ));
    }

    if let Some(proton) = &src.default_proton {
        facts.push((t("Proton par défaut (Steam)", "Default Proton (Steam)"), proton.clone()));
    }
    if !src.recent_games.is_empty() {
        facts.push((t("Derniers jeux lancés", "Last games played"), src.recent_games.join(", ")));
    }
    if src.wrapped_games.is_some() || src.last_launch.is_some() {
        facts.push((
            t("Dernier jeu lancé par Last1 Panel", "Last game launched by Last1 Panel"),
            src.last_launch
                .as_ref()
                .map(|last| format!("{}, {}", last.name, ago(last.seconds)))
                .unwrap_or_else(|| t("aucun pour l'instant", "none yet")),
        ));
    }
    if let Some(mb) = src.last_launch.as_ref().and_then(|last| last.shader_cache_mb) {
        facts.push((
            t("Cache des shaders du dernier jeu", "Last game's shader cache"),
            t(&format!("{mb} Mo"), &format!("{mb} MB")),
        ));
    }

    // Power mode: `performance` all the time (desktop installed by go-to-linux) or just while
    // gaming (gtl-perf, game-performance). The power profile wins if it has a performance
    // mode (amd-pstate and intel_pstate keep the `powersave` governor even then), else the
    // governor. Nothing read, nothing to say.
    let ppd = crate::games::launch::performance_profile(src.exec);
    let power_profile = power_profile.filter(|_| ppd);
    let saving = match (&power_profile, &governor) {
        (Some(profile), _) => profile != "performance",
        (None, Some(governor)) => governor != "performance",
        (None, None) => false,
    };

    // go-to-linux goes to performance while gaming (plugged-in laptop)
    let during_games = src
        .exec
        .run("systemctl", &["is-active".into(), "gtl-perf.service".into()])
        .is_ok_and(|o| o.stdout.trim() == "active");
    // laptop: no permanent performance mode without power-profiles-daemon (which lets you
    // switch back from the desktop)
    let battery = fs::read_dir(src.sys.join("class/power_supply"))
        .into_iter()
        .flatten()
        .flatten()
        // not a wireless gamepad or mouse battery (`Device`), only the one powering the PC
        .any(|entry| {
            read(&entry.path().join("type")).as_deref() == Some("Battery")
                && read(&entry.path().join("scope")).as_deref() != Some("Device")
        });

    // Last1 Panel too, for games going through it (games/launch.rs): power-profiles-daemon
    // (performance held during the game), else GameMode, which only changes the cpu mode for
    // users in its group (polkit rule)
    let wrapped = src.wrapped_games.is_some_and(|(wrapped, _)| wrapped > 0);
    let gamemode = src.exec.which("gamemoderun").is_some();
    let gamemode_ready = gamemode && src.gamemode_allowed;
    facts.push((
        t("Pleine vitesse pendant les jeux", "Full speed while playing"),
        if during_games {
            "go-to-linux (gtl-perf)".to_string()
        } else if ppd {
            "Last1 Panel (power-profiles-daemon)".to_string()
        } else if gamemode_ready {
            "GameMode".to_string()
        } else if gamemode {
            t("GameMode, compte hors de son groupe « gamemode »", "GameMode, account outside its “gamemode” group")
        } else {
            t(
                "aucun outil (ni power-profiles-daemon ni GameMode)",
                "no tool (neither power-profiles-daemon nor GameMode)",
            )
        },
    ));

    // a laptop with no game yet: the first one will go through it
    let by_panel = (ppd || gamemode_ready) && (wrapped || (battery && src.wrapped_games.is_none()));
    let full_speed_set = !saving || during_games || by_panel;
    // the button that gives games full speed, when there's one to press
    let mut full_speed = None;
    if saving && full_speed_set {
        checks.push(check(
            "power",
            Level::Ok,
            t("Mode performance pendant les jeux", "Performance mode while playing"),
            if during_games {
                t(
                    "go-to-linux passe le processeur en mode performance le temps de chaque jeu.",
                    "go-to-linux switches the CPU to performance mode for each game.",
                )
            } else {
                t(
                    "Last1 Panel passe le processeur en mode performance le temps de chaque jeu.",
                    "Last1 Panel switches the CPU to performance mode for each game.",
                )
            },
        ));
    } else if saving {
        let current = power_profile.as_deref().or(governor.as_deref()).unwrap_or("?");
        // what's missing for full speed, and the button that sets it
        let (reason, fix) = if gamemode && !src.gamemode_allowed && !ppd {
            (
                t(
                    "GameMode est installé, mais votre compte n'est pas dans son groupe « gamemode » : sans lui, GameMode n'a pas le droit de passer le processeur en performance pendant les jeux.",
                    "GameMode is installed, but your account is not in its “gamemode” group: without it, GameMode may not switch the CPU to performance while playing.",
                ),
                Some(Fix::GameMode),
            )
        } else if !battery {
            (
                t(
                    "Sur un PC fixe, le mode performance tient le processeur à pleine vitesse, comme « Performances élevées » sous Windows.",
                    "On a desktop PC, performance mode keeps the CPU at full speed, like Windows' “High performance”.",
                ),
                Some(Fix::Performance),
            )
        } else if ppd || gamemode {
            // never for good on a laptop: only during games
            (
                t(
                    "Last1 Panel le met à pleine vitesse pendant les jeux, chargeur branché, mais aucun jeu ne passe encore par lui.",
                    "Last1 Panel sets it to full speed during games, charger plugged in, but no game goes through it yet.",
                ),
                Some(Fix::WrapGames),
            )
        } else {
            (
                t(
                    "Rien ne le met à pleine vitesse pendant les jeux : GameMode le ferait le temps de chaque jeu, sans vider la batterie le reste du temps.",
                    "Nothing sets it to full speed during games: GameMode would do it for each game, without draining the battery the rest of the time.",
                ),
                src.pacman.then_some(Fix::GameMode),
            )
        };
        full_speed = fix;
        checks.push(Check {
            fix,
            ..check(
                "power",
                Level::Warning,
                t("Processeur en mode économie", "CPU in power-saving mode"),
                t(&format!("Mode « {current} ». {reason}"), &format!("“{current}” mode. {reason}")),
            )
        });
    } else if power_profile.is_some() || governor.is_some() {
        checks.push(check(
            "power",
            Level::Ok,
            t("Mode performance", "Performance mode"),
            t("Processeur à pleine vitesse.", "CPU at full speed."),
        ));
    }

    // GameMode without its group can't put the game first (cpu, disk), even when
    // performance mode comes from somewhere else. Last1 Panel only starts it for games when
    // power-profiles-daemon can't do the job
    if gamemode && !ppd && !src.gamemode_allowed && full_speed != Some(Fix::GameMode) {
        checks.push(Check {
            fix: Some(Fix::GameMode),
            ..check(
                "gamemode",
                Level::Warning,
                t("GameMode ne peut pas faire passer le jeu en premier", "GameMode can't put the game first"),
                t(
                    "Votre compte n'est pas dans son groupe « gamemode » : le jeu ne passe pas avant le reste pour le processeur et le disque. Un clic l'y ajoute.",
                    "Your account is not in its “gamemode” group: the game doesn't go before the rest for the CPU and the disk. One click adds it.",
                ),
            )
        });
    }

    // dual-CCD X3D cpu: games should be on the one with the 3D V-Cache
    if let Some(mode) = fs::read_dir(src.sys.join("bus/platform/drivers/amd_x3d_vcache"))
        .into_iter()
        .flatten()
        .flatten()
        .find_map(|entry| read(&entry.path().join("amd_x3d_mode")))
    {
        checks.push(if mode == "cache" {
            check("x3d", Level::Ok, t("Jeux sur la 3D V-Cache", "Games on the 3D V-Cache"), t("Mode « cache ».", "“cache” mode."))
        } else {
            Check {
                fix: Some(Fix::X3dCache),
                ..check(
                    "x3d",
                    Level::Problem,
                    t("Les jeux tournent sans la 3D V-Cache", "Games run without the 3D V-Cache"),
                    t(
                        &format!("Processeur X3D en mode « {mode} » : les jeux partent sur le bloc sans 3D V-Cache, beaucoup d'images en moins quand le processeur limite."),
                        &format!("X3D CPU in “{mode}” mode: games land on the die without 3D V-Cache, many fewer frames when the CPU is the limit."),
                    ),
                )
            }
        });
    }

    // the kernel puts games doing split locks to sleep
    if read(&src.proc_dir.join("sys/kernel/split_lock_mitigate")).is_some_and(|v| v != "0") {
        checks.push(Check {
            fix: Some(Fix::SplitLock),
            ..check(
                "split-lock",
                Level::Warning,
                t("Le noyau ralentit certains jeux exprès", "The kernel slows some games down on purpose"),
                t(
                    "Les jeux Windows qui font des « split locks » sont endormis à chaque fois (kernel.split_lock_mitigate = 1). SteamOS le désactive.",
                    "Windows games that do “split locks” are put to sleep each time (kernel.split_lock_mitigate = 1). SteamOS turns it off.",
                ),
            )
        });
    }

    // sched_ext scheduler: no proven gain, drops reported. The service that started it (its
    // process cgroup) goes in the report, since that's what the button stops
    let launcher = scheduler.as_ref().and_then(|_| scheduler_unit(src.proc_dir));
    if let Some(unit) = &launcher {
        facts.push((t("Ordonnanceur lancé par", "Scheduler started by"), unit.clone()));
    }

    if let Some(name) = &scheduler {
        checks.push(Check {
            fix: Some(Fix::Scheduler),
            ..check(
                "scheduler",
                Level::Info,
                t(&format!("Ordonnanceur {name} actif"), &format!("{name} scheduler active")),
                t(
                    "Conçu pour le Steam Deck : aucun gain d'images par seconde prouvé, et des chutes rapportées. go-to-linux garde celui du noyau.",
                    "Designed for the Steam Deck: no proven frame rate gain, and drops reported. go-to-linux keeps the kernel's.",
                ),
            )
        });
    }

    // NTSync: Windows sync primitives done by the kernel
    let ntsync = src.dev.join("ntsync");
    checks.push(if !ntsync.exists()
        && src.exec.run("modinfo", &["-n".into(), "ntsync".into()]).is_ok_and(|output| !output.success())
    {
        // kernel without it (or updated since the PC started): no button can load it
        check(
            "ntsync",
            Level::Info,
            t("NTSync absent", "NTSync missing"),
            t(
                "Le noyau en cours ne l'a pas : il arrive avec une mise à jour du système, puis un redémarrage. En attendant, Proton s'en passe.",
                "The running kernel doesn't have it: it comes with a system update, then a restart. Until then, Proton does without it.",
            ),
        )
    } else if !ntsync.exists() {
        let mut detail = t(
            "Proton synchronise alors les fils des jeux sans l'aide du noyau : plus de travail pour le processeur.",
            "Proton then syncs game threads without the kernel's help: more CPU work.",
        );

        // already set for every boot (button) but not loaded this time: find out why from
        // modprobe.d and the boot journal
        if Path::new("/etc/modules-load.d/last1-panel-ntsync.conf").exists() {
            let blocked = ntsync_blocker(
                &["/etc/modprobe.d", "/usr/lib/modprobe.d", "/run/modprobe.d"].map(Path::new),
                &read(&src.proc_dir.join("cmdline")).unwrap_or_default(),
            );
            let journal = src
                .exec
                .run(
                    "journalctl",
                    &["-b", "-u", "systemd-modules-load", "--no-pager", "-q", "-o", "cat"].map(String::from),
                )
                .map(|o| o.stdout.lines().filter(|l| l.contains("ntsync")).collect::<Vec<_>>().join(" ; "))
                .unwrap_or_default();
            detail = format!(
                "{detail} {}",
                if let Some(blocker) = &blocked {
                    t(
                        &format!("Bloqué au démarrage par {blocker} : le bouton pose un service de démarrage qui le charge quand même."),
                        &format!("Blocked at boot by {blocker}: the button sets a boot service that loads it anyway."),
                    )
                } else if journal.is_empty() {
                    t(
                        "Réglé pour chaque démarrage, mais pas chargé à celui-ci.",
                        "Set for every boot, but not loaded at this one.",
                    )
                } else {
                    t(
                        &format!("Réglé pour chaque démarrage, mais pas chargé à celui-ci : {journal}"),
                        &format!("Set for every boot, but not loaded at this one: {journal}"),
                    )
                }
            );
        }
        Check {
            fix: Some(Fix::Ntsync),
            ..check("ntsync", Level::Warning, t("NTSync absent", "NTSync missing"), detail)
        }
    } else if fs::OpenOptions::new().read(true).write(true).open(&ntsync).is_err() {
        Check {
            fix: Some(Fix::Ntsync),
            ..check(
                "ntsync",
                Level::Warning,
                t("NTSync inaccessible", "NTSync not accessible"),
                t(
                    "/dev/ntsync existe mais votre compte ne peut pas l'ouvrir : Proton ne s'en sert pas.",
                    "/dev/ntsync exists but your account can't open it: Proton doesn't use it.",
                ),
            )
        }
    } else {
        check("ntsync", Level::Ok, "NTSync".into(), t("Disponible pour Proton.", "Available to Proton."))
    });

    // shader cache: 1 GB by default, too small for a big game. Set in /etc/environment but
    // not in the session yet means it kicks in at next login
    let nvidia = src.gpus.iter().any(|g| g.vendor == Vendor::Nvidia);
    let cache_var = if nvidia { "__GL_SHADER_DISK_CACHE_SIZE" } else { "MESA_SHADER_CACHE_MAX_SIZE" };
    // NVIDIA wipes the oldest shaders from its cache by itself, so a game you rarely play has
    // to rebuild them. Not with SKIP_CLEANUP
    let cleanup = "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP";
    let cleaned = nvidia && (src.env)(cleanup).is_none() && (src.next_login_env)(cleanup).is_none();
    checks.push(match ((src.env)(cache_var), (src.next_login_env)(cache_var)) {
        (Some(_), _) if cleaned => Check {
            fix: Some(Fix::ShaderCache),
            ..check(
                "shader-cache",
                Level::Warning,
                t("Le pilote efface des shaders déjà faits", "The driver deletes shaders already built"),
                t(
                    "Le pilote NVIDIA vide les plus anciens de son cache : ceux des jeux moins joués sont à refaire au lancement suivant. Un clic l'en empêche.",
                    "The NVIDIA driver empties the oldest ones from its cache: those of less played games must be rebuilt at the next launch. One click stops it.",
                ),
            )
        },
        (Some(value), _) => check(
            "shader-cache",
            Level::Ok,
            t("Cache des shaders agrandi", "Larger shader cache"),
            format!("{cache_var}={value}"),
        ),
        (None, Some(_)) => Check {
            fix: Some(Fix::Restart),
            ..check(
                "shader-cache",
                Level::Info,
                t("Cache des shaders agrandi à la prochaine connexion", "Larger shader cache from the next login"),
                t(
                    "C'est fait : Steam et ses jeux le prendront après un redémarrage du PC (ou une déconnexion-reconnexion).",
                    "Done: Steam and its games will use it after the PC restarts (or after logging out and back in).",
                ),
            )
        },
        (None, None) => Check {
            fix: Some(Fix::ShaderCache),
            ..check(
                "shader-cache",
                Level::Warning,
                t("Cache des shaders limité à 1 Go", "Shader cache limited to 1 GB"),
                t(
                    "Les shaders d'un gros jeu (Unreal Engine 5) n'y tiennent pas et se recompilent à chaque partie : saccades, chutes d'images par seconde.",
                    "A big game's shaders (Unreal Engine 5) don't fit and are recompiled every session: stutter, frame rate drops.",
                ),
            )
        },
    });

    // discrete cards: PCIe link, Resizable BAR, driver. Not igpus, they have no slot or
    // memory of their own
    let several = src.gpus.iter().filter(|g| g.discrete()).count() > 1;
    let laptop_pc = battery || crate::system::gpu::laptop(src.sys);
    for gpu in src.gpus.iter().filter(|g| g.discrete()) {
        let first = checks.len();
        let device = src.sys.join("bus/pci/devices").join(&gpu.pci_slot);

        // laptop: the card is soldered, often wired x8. Nothing to move or reseat, the link
        // is just a fact
        let laptop = laptop_pc || gpu.made_for_laptops();
        if let Some(mut link) = slot_link(&device, gpu.vendor_id) {
            // card built for fewer lanes than it claims
            link.card = link.card.min(design_lanes(gpu.name.as_deref()));

            // at idle the driver can narrow the link to save power, so judge on the one
            // measured during a match
            let measured = src.pcie_in_game.iter().find(|game| game.slot == gpu.pci_slot);
            let in_game = measured.map(|game| game.width);
            let current = in_game.unwrap_or(link.current);
            let sides = format!(
                "{} x{}, {} {}",
                t("carte", "card"),
                link.card,
                t("emplacement", "slot"),
                link.slot.map_or_else(|| "?".to_string(), |slot| format!("x{slot}"))
            );
            facts.push((
                format!("{} ({})", t("Liaison PCI Express", "PCI Express link"), gpu.card),
                match measured {
                    Some(game) if game.width != link.current => t(
                        &format!("x{} au repos, {} en jeu ({sides})", link.current, link_text(game.width, game.speed)),
                        &format!("x{} at rest, {} in game ({sides})", link.current, link_text(game.width, game.speed)),
                    ),
                    Some(game) => t(
                        &format!("{}, même en jeu ({sides})", link_text(game.width, game.speed)),
                        &format!("{}, even in game ({sides})", link_text(game.width, game.speed)),
                    ),
                    None => t(
                        &format!("x{} ({sides} ; pas encore mesurée en jeu)", link.current),
                        &format!("x{} ({sides}; not measured in game yet)", link.current),
                    ),
                },
            ));

            let possible = link.slot.map_or(link.card, |slot| slot.min(link.card));
            if laptop {
                // soldered card: nothing to fix, but the player gets told, with what it costs
                // (speed measured in game)
                if let Some(game) = measured.filter(|game| game.width < possible) {
                    let cost = match game.speed {
                        Some(gts) if gts >= 15.9 => t(
                            " D'après les tests publiés, l'écart est faible en PCIe 4.0 : de l'ordre de 1 %.",
                            " According to published tests, the gap is small at PCIe 4.0: around 1 %.",
                        ),
                        Some(gts) if gts >= 7.9 => t(
                            " D'après les tests publiés, l'écart est de quelques % en PCIe 3.0 (environ 4 %).",
                            " According to published tests, the gap is a few % at PCIe 3.0 (around 4 %).",
                        ),
                        _ => String::new(),
                    };
                    checks.push(check(
                        "pcie",
                        Level::Info,
                        t(
                            &format!("Carte graphique en x{} : câblage du portable", game.width),
                            &format!("Graphics card at x{}: the laptop's wiring", game.width),
                        ),
                        t(
                            &format!(
                                "Même en jeu, la liaison reste {} : le fabricant du portable n'a relié la carte que par {} voies (souvent pour garder des voies à un second SSD). Rien ne se règle, ni depuis le PC ni dans le BIOS.{cost}",
                                link_text(game.width, game.speed),
                                game.width
                            ),
                            &format!(
                                "Even in game, the link stays {}: the laptop maker wired the card with only {} lanes (often to keep lanes for a second SSD). Nothing can be set, neither from the PC nor in the BIOS.{cost}",
                                link_text(game.width, game.speed),
                                game.width
                            ),
                        ),
                    ));
                }
            } else if current < possible && in_game.is_none() {
                // link narrowed at idle by the AMD driver: not a fault
                if !amd_idle_link(&device) {
                    checks.push(check(
                        "pcie",
                        Level::Info,
                        t(
                            &format!("Carte graphique en x{current} au repos"),
                            &format!("Graphics card at x{current} at rest"),
                        ),
                        t(
                            &format!(
                                "La carte et son emplacement savent faire x{possible}. Au repos, le pilote réduit parfois la liaison pour économiser l'énergie : Last1 Panel la mesurera pendant votre prochaine partie. Si elle reste en x{current}, ce sera un problème de branchement."
                            ),
                            &format!(
                                "The card and its slot can do x{possible}. At rest, the driver sometimes narrows the link to save power: Last1 Panel will measure it during your next game. If it stays at x{current}, it will be a connection problem."
                            ),
                        ),
                    ));
                }
            } else if current < possible {
                // x4 or less: games clearly feel it
                let level = if current * 4 <= possible { Level::Problem } else { Level::Warning };
                checks.push(check(
                    "pcie",
                    level,
                    t(
                        &format!("Carte graphique branchée en x{current} au lieu de x{possible}"),
                        &format!("Graphics card linked at x{current} instead of x{possible}"),
                    ),
                    t(
                        &format!(
                            "La carte et son emplacement savent faire x{possible}, mais en jeu la liaison reste en x{current} : elle reçoit ses données moins vite. Rien ne se règle depuis le PC, c'est le branchement : carte pas tout à fait enfoncée, rallonge (riser), ou emplacement qui partage ses voies avec un SSD M.2 (voir le manuel de la carte mère). PC éteint, renfoncez la carte jusqu'au clic, sans rallonge."
                        ),
                        &format!(
                            "The card and its slot can do x{possible}, but in game the link stays at x{current}: it receives its data more slowly. Nothing can be set from the PC, it's the connection: card not fully seated, riser, or a slot sharing its lanes with an M.2 SSD (see the motherboard manual). With the PC off, push the card back in until it clicks, without a riser."
                        ),
                    ),
                ));
            } else if link.slot.is_some_and(|slot| slot < link.card) {
                // desktop: slot wired narrower than the card
                let slot = link.slot.unwrap_or_default();
                checks.push(check(
                    "pcie",
                    Level::Warning,
                    t(
                        &format!("Carte graphique dans un emplacement x{slot}"),
                        &format!("Graphics card in an x{slot} slot"),
                    ),
                    t(
                        &format!(
                            "La carte sait faire x{}, mais son emplacement est câblé en x{slot} : elle reçoit ses données moins vite. PC éteint, mettez-la dans l'emplacement du haut (le plus proche du processeur), câblé en x16.",
                            link.card
                        ),
                        &format!(
                            "The card can do x{}, but its slot is wired x{slot}: it receives its data more slowly. With the PC off, move it to the top slot (closest to the CPU), wired x16.",
                            link.card
                        ),
                    ),
                ));
            }
        }

        if let Some((bar, largest)) = largest_prefetchable_bar(&device.join("resource")) {
            let mib = largest / (1024 * 1024);
            // sizes the card accepts for this window (bit n = 2^n MB, world-readable since
            // kernel 6.1). No file means it can't resize (GeForce RTX 20 and older), nothing to
            // set. Older kernel: we can't tell, so the warning stays
            let resizable = match read(&device.join(format!("resource{bar}_resize"))) {
                Some(hex) => u64::from_str_radix(hex.trim_start_matches("0x"), 16)
                    .ok()
                    .filter(|sizes| *sizes != 0)
                    .map(|sizes| 1u64 << (63 - sizes.leading_zeros()))
                    .is_some_and(|max_mib| max_mib > mib),
                None => kernel.is_some_and(|version| version < (6, 1)),
            };
            checks.push(if mib <= 256 && !resizable {
                check(
                    "rebar",
                    Level::Ok,
                    t("Resizable BAR : rien à régler", "Resizable BAR: nothing to set"),
                    t("Cette carte graphique ne le prend pas en charge.", "This graphics card doesn't support it."),
                )
            } else if mib <= 256 {
                check(
                    "rebar",
                    Level::Warning,
                    t("Resizable BAR désactivé", "Resizable BAR disabled"),
                    t(
                        "Le processeur ne voit la mémoire de la carte que par une fenêtre de 256 Mo, ce qui freine les jeux DirectX 12 (VKD3D-Proton). À activer dans le BIOS : Resizable BAR et Above 4G Decoding.",
                        "The CPU only sees the card's memory through a 256 MB window, which slows DirectX 12 games (VKD3D-Proton). Turn on in the BIOS: Resizable BAR and Above 4G Decoding.",
                    ),
                )
            } else {
                check("rebar", Level::Ok, "Resizable BAR".into(), t(&format!("Actif ({mib} Mo)."), &format!("On ({mib} MB).")))
            });
        }

        // without pacman we can't see the repos, so flag a GeForce RTX under the 590 branch
        // (GTX 10 and older normally stay on 580)
        if gpu.vendor == Vendor::Nvidia
            && !src.pacman
            && gpu.name.as_deref().is_some_and(|name| name.contains("RTX"))
            && let Some(version) = &gpu.driver_version
            && version.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|major| major < 590)
        {
            checks.push(check(
                "driver",
                Level::Warning,
                t(&format!("Pilote NVIDIA {version} ancien"), &format!("Old NVIDIA driver {version}")),
                t(
                    "Les pilotes 590 et plus récents améliorent les jeux DirectX 12 sous Proton : mettez le système à jour.",
                    "Drivers 590 and newer improve DirectX 12 games under Proton: update the system.",
                ),
            ));
        }

        // several cards: each line says which one
        if several {
            let name = gpu.name.clone().unwrap_or_else(|| gpu.card.clone());
            for check in &mut checks[first..] {
                check.title = format!("{name}{}{}", colon(), check.title);
            }
        }
    }

    // drivers, from pacman: Vulkan ones (without them Proton games don't start, or not in
    // 32 bit), a newer version in the repos, and an NVIDIA driver installed but not loaded yet
    if src.pacman {
        let vulkan = packages::vulkan_packages(src.gpus);
        let missing = packages::missing(src.exec, &vulkan);
        if missing.is_empty() && !vulkan.is_empty() {
            checks.push(check(
                "vulkan",
                Level::Ok,
                t("Pilotes Vulkan installés", "Vulkan drivers installed"),
                t(
                    &format!("En 64 et 32 bits, pour les jeux Proton ({}).", vulkan.join(", ")),
                    &format!("In 64 and 32 bits, for Proton games ({}).", vulkan.join(", ")),
                ),
            ));
        }

        if !missing.is_empty() {
            let only_32 = missing.iter().all(|name| name.starts_with("lib32-"));
            checks.push(Check {
                fix: Some(Fix::VulkanDriver),
                ..check(
                    "vulkan",
                    if only_32 { Level::Warning } else { Level::Problem },
                    if only_32 {
                        t("Pilote Vulkan 32 bits absent", "32-bit Vulkan driver missing")
                    } else {
                        t("Pilote Vulkan absent", "Vulkan driver missing")
                    },
                    if only_32 {
                        t(
                            &format!(
                                "Les jeux 32 bits (et une partie de Steam) ne démarrent pas sans lui ({}).",
                                missing.join(", ")
                            ),
                            &format!(
                                "32-bit games (and part of Steam) don't start without it ({}).",
                                missing.join(", ")
                            ),
                        )
                    } else {
                        t(
                            &format!(
                                "Proton traduit DirectX en Vulkan : sans lui, les jeux Windows ne démarrent pas ({}).",
                                missing.join(", ")
                            ),
                            &format!(
                                "Proton translates DirectX to Vulkan: without it, Windows games don't start ({}).",
                                missing.join(", ")
                            ),
                        )
                    },
                )
            });
        }

        // NVIDIA games gpu: mesa (igpu, Radeon) isn't its driver
        let nvidia = crate::system::gpu::games_gpu(src.gpus).is_some_and(|g| g.vendor == Vendor::Nvidia);
        let driver_updates: Vec<&str> = src
            .updates
            .iter()
            .map(String::as_str)
            .filter(|name| packages::is_driver(name) && (!nvidia || name.contains("nvidia")))
            .collect();
        if driver_updates.is_empty() && !vulkan.is_empty() {
            // the games gpu's one
            let driver = crate::system::gpu::games_gpu(src.gpus)
                .map(|g| match (&g.driver, &g.driver_version) {
                    (Some(name), Some(version)) => format!("{name} {version}"),
                    (Some(name), None) => name.clone(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            checks.push(check(
                "driver-update",
                Level::Ok,
                t("Pilote graphique à jour", "Graphics driver up to date"),
                if src.exec.which("checkupdates").is_some() {
                    t(
                        &format!("{driver} : la version la plus récente des dépôts."),
                        &format!("{driver}: the newest version in the repositories."),
                    )
                } else {
                    t(
                        &format!("{driver} : le plus récent d'après la dernière recherche de mises à jour du PC."),
                        &format!("{driver}: the newest according to the PC's last update search."),
                    )
                },
            ));
        }

        if !driver_updates.is_empty() {
            checks.push(Check {
                fix: (!src.go_to_linux).then_some(Fix::SystemUpdate),
                ..check(
                    "driver-update",
                    if src.go_to_linux { Level::Info } else { Level::Warning },
                    t("Pilote graphique pas à jour", "Graphics driver not up to date"),
                    if src.go_to_linux {
                        // go-to-linux installs drivers as soon as they're out (update.sh --auto),
                        // the player has nothing to do
                        t(
                            &format!("Une version plus récente est sortie ({}) : go-to-linux l'installe tout seul, hors des jeux.", driver_updates.join(", ")),
                            &format!("A newer version is out ({}): go-to-linux installs it by itself, outside games.", driver_updates.join(", ")),
                        )
                    } else {
                        {
                            // whole system like Arch wants, and we say so upfront
                            let count = src.updates.len();
                            let sensitive: Vec<&str> = src
                                .updates
                                .iter()
                                .map(String::as_str)
                                .filter(|name| packages::is_sensitive(name))
                                .collect();
                            let among = if sensitive.is_empty() { String::new() } else { format!(", dont {}", sensitive.join(", ")) };
                            let among_en =
                                if sensitive.is_empty() { String::new() } else { format!(", including {}", sensitive.join(", ")) };
                            t(
                                &format!("Une version plus récente est dans les dépôts ({}). Sous Arch, elle s'installe avec tout le système (jamais à moitié) : {count} paquets{among}.", driver_updates.join(", ")),
                                &format!("A newer version is in the repositories ({}). On Arch, it installs with the whole system (never halfway): {count} packages{among_en}.", driver_updates.join(", ")),
                            )
                        }
                    },
                )
            });
        }

        if let Some(running) =
            src.gpus.iter().find(|g| g.vendor == Vendor::Nvidia).and_then(|g| g.driver_version.clone())
            && let Some(installed) = packages::installed_version(src.exec, "nvidia-utils")
            && installed != running
        {
            // on go-to-linux, its bubble offers the restart
            checks.push(Check {
                fix: (!src.go_to_linux).then_some(Fix::Restart),
                ..check(
                    "driver-restart",
                    Level::Info,
                    t(&format!("Pilote NVIDIA {installed} installé"), &format!("NVIDIA driver {installed} installed")),
                    t(
                        &format!("Le PC utilise encore le {running} : il prendra le nouveau à son prochain démarrage."),
                        &format!("The PC still uses {running}: it will load the new one the next time it starts."),
                    ),
                )
            });
        }
    }

    // match measuring: MangoHud in games launched through Last1 Panel, one match in five
    // where measuring slows the game (games/measure.rs)
    let sampled = src.mangohud && {
        use crate::games::measure;
        measure::costly(src.gpus, measure::installed_version(src.exec))
    };
    checks.push(match src.wrapped_games {
        _ if !src.mangohud => Check {
            id: "measure",
            level: Level::Warning,
            title: t("Parties non mesurées : MangoHud absent", "Games not measured: MangoHud missing"),
            detail: t(
                "MangoHud mesure les images par seconde de chaque partie, sans rien afficher : il dit si le jeu est limité par le processeur ou par la carte.",
                "MangoHud measures each game's frame rate, without showing anything: it tells whether the game is limited by the CPU or the graphics card.",
            ),
            fix: Some(Fix::InstallMangoHud),
        },
        Some((wrapped, total)) if wrapped < total => Check {
            id: "measure",
            level: if wrapped == 0 { Level::Warning } else { Level::Info },
            title: t(
                &format!("{} jeux sur {total} passent par Last1 Panel", wrapped),
                &format!("{wrapped} of {total} games go through Last1 Panel"),
            ),
            detail: t(
                "Les autres ne sont ni réglés ni mesurés : son option de lancement Steam leur manque.",
                "The others are neither set nor measured: they lack its Steam launch option.",
            ),
            fix: Some(Fix::WrapGames),
        },
        // MangoHud writes its log from the first frames, so no log two minutes after launch
        // means measuring didn't kick in
        _ if let Some(last) = src.last_launch.as_ref().filter(|l| l.measured && !l.logged && l.seconds >= 120) => check(
            "measure",
            Level::Info,
            t("Dernière partie non mesurée", "Last game not measured"),
            t(
                &format!(
                    "{} est passé par Last1 Panel ({}), mais MangoHud n'a rien enregistré : il ne mesure que les jeux qui affichent par Vulkan ou OpenGL (un lanceur seul n'en fait pas partie).",
                    last.name,
                    ago(last.seconds)
                ),
                &format!(
                    "{} went through Last1 Panel ({}), but MangoHud recorded nothing: it only measures games that draw with Vulkan or OpenGL (a launcher alone does not).",
                    last.name,
                    ago(last.seconds)
                ),
            ),
        ),
        // all set, but only "measured" once a match actually was
        _ if src.sessions.is_empty() => check(
            "measure",
            Level::Info,
            t("Aucune partie mesurée pour l'instant", "No game measured yet"),
            match &src.last_launch {
                // skipped on purpose: nothing will show up for it
                Some(last) if last.skipped => t(
                    &format!(
                        "{} est passé par Last1 Panel ({}) : sur ce PC, MangoHud ne mesure qu'une partie sur cinq, la première de chaque jeu comprise. La prochaine partie mesurée apparaîtra ici.",
                        last.name,
                        ago(last.seconds)
                    ),
                    &format!(
                        "{} went through Last1 Panel ({}): on this PC, MangoHud measures one game in five, each game's first one included. The next measured game will appear here.",
                        last.name,
                        ago(last.seconds)
                    ),
                ),
                Some(last) => t(
                    &format!(
                        "{} est passé par Last1 Panel ({}) : MangoHud l'enregistre sans rien afficher, sa partie apparaîtra ici après une minute de jeu.",
                        last.name,
                        ago(last.seconds)
                    ),
                    &format!(
                        "{} went through Last1 Panel ({}): MangoHud records it without showing anything, the game will appear here after one minute of play.",
                        last.name,
                        ago(last.seconds)
                    ),
                ),
                None => t(
                    "Aucun jeu n'est encore passé par Last1 Panel. MangoHud enregistrera le prochain (une minute au moins), sans rien afficher : il apparaîtra ici.",
                    "No game has gone through Last1 Panel yet. MangoHud will record the next one (one minute at least), without showing anything: it will appear here.",
                ),
            },
        ),
        _ => check(
            "measure",
            Level::Ok,
            t("Parties mesurées", "Games measured"),
            if sampled {
                t(
                    "MangoHud enregistre une partie sur cinq lancées par Last1 Panel, sans rien afficher. Sa version installée interroge la carte NVIDIA sans arrêt et prendrait du processeur au jeu à chaque partie ; une version plus récente les mesurera toutes.",
                    "MangoHud records one in five games launched by Last1 Panel, without showing anything. Its installed version polls the NVIDIA card nonstop and would take CPU time from every game; a newer version will measure them all.",
                )
            } else {
                t("MangoHud enregistre chaque partie lancée par Last1 Panel, sans rien afficher.", "MangoHud records each game launched by Last1 Panel, without showing anything.")
            },
        ),
    });

    // low latency forced by Last1 Panel: only one frame queued ahead
    let games = &src.settings.games;
    if games.global.low_latency != LowLatency::App || games.per_game.values().any(|g| g.low_latency != LowLatency::App)
    {
        checks.push(Check {
            id: "low-latency",
            level: Level::Warning,
            title: t("Mode de faible latence forcé (Last1 Panel)", "Low latency mode forced (Last1 Panel)"),
            detail: t(
                "Une seule image préparée d'avance : quand le processeur et la carte prennent chacun autant de temps (jeux Unreal Engine 5), ils s'attendent l'un l'autre et les images par seconde chutent. Les jeux avec NVIDIA Reflex règlent eux-mêmes leur latence.",
                "Only one frame prepared ahead: when the CPU and the GPU take about as long each (Unreal Engine 5 games), they wait for each other and the frame rate drops. Games with NVIDIA Reflex manage their own latency.",
            ),
            fix: Some(Fix::LowLatency),
        });
    }

    // memory
    if let Some(meminfo) = read(&src.proc_dir.join("meminfo")) {
        let kib = |key: &str| {
            meminfo.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok())
        };
        if let Some(total) = kib("MemTotal:") {
            facts.push((t("Mémoire", "Memory"), gb((total + 524_288) / 1_048_576)));
        }
    }

    // mice, keyboards, gamepads: model, USB id, connection
    facts.extend(crate::system::input_devices::facts(&crate::system::input_devices::detect(src.proc_dir)));

    // swap: zram (compressed, in RAM, CachyOS parks cold pages there on purpose to leave RAM
    // to the game) or disk. /proc/swaps in KiB: name, type, size, used, priority
    let (mut zram_kib, mut disk_kib, mut zram_on, mut zram_size) = (0u64, 0u64, false, 0u64);
    // priorities: lowest zram one, highest disk one
    let (mut zram_priority, mut disk_priority) = (i64::MAX, i64::MIN);
    let mut swaps: Vec<String> = Vec::new();
    for line in read(&src.proc_dir.join("swaps")).unwrap_or_default().lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let used = fields.get(3).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let size = fields.get(2).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let priority = fields.get(4).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let name = fields.first().copied().unwrap_or_default();
        let gib = |kib: u64| (kib + 524_288) / 1_048_576;
        let in_use = if used >= 524_288 { format!(", {}", gb(gib(used))) } else { String::new() };
        if name.starts_with("/dev/zram") {
            zram_on = true;
            zram_kib += used;
            zram_size += size;
            zram_priority = zram_priority.min(priority);
            swaps.push(t(
                &format!("zram {} Go (priorité {priority}{in_use})", gib(size)),
                &format!("zram {} GB (priority {priority}{in_use})", gib(size)),
            ));
        } else {
            disk_kib += used;
            disk_priority = disk_priority.max(priority);
            swaps.push(t(
                &format!("{name} {} Go (disque, priorité {priority}{in_use})", gib(size)),
                &format!("{name} {} GB (disk, priority {priority}{in_use})", gib(size)),
            ));
        }
    }

    // disk used before zram, or pages left on disk: every time the game or desktop touches
    // them, the frame waits on the disk
    let disk_first = zram_on && disk_priority >= zram_priority;
    // above 10 the kernel pushes game memory into zram instead of dropping file cache. Every
    // page coming back gets decompressed by the cpu the game is already short on (seen at
    // 150: 4.8 GB of ARC Raiders in zram, 5.5 GB of cache kept)
    let swappiness_high = read(&src.proc_dir.join("sys/vm/swappiness"))
        .and_then(|v| v.trim().parse::<u32>().ok())
        .is_some_and(|v| v > 10);

    if !swaps.is_empty() {
        let swappiness = read(&src.proc_dir.join("sys/vm/swappiness")).unwrap_or_else(|| "?".into());
        swaps.push(format!("vm.swappiness {swappiness}"));
        facts.push((t("Échange", "Swap"), swaps.join(semicolon())));
    }
    let mem_total = read(&src.proc_dir.join("meminfo")).and_then(|m| {
        m.lines().find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok())
    });
    let gib = |kib: u64| (kib + 524_288) / 1_048_576;
    if zram_kib >= 1_048_576 {
        facts.push((t("Mémoire compressée (zram)", "Compressed memory (zram)"), gb(gib(zram_kib))));
    }

    // with zram on, disk only gets used once it's full (or keeps what was there before),
    // nothing to do, just a fact. zram under half the memory overflows to disk, hence the
    // hitches (match samples show swap way bigger than zram)
    let game_swap = src.sessions.iter().map(|s| s.swap_max).fold(0.0_f64, f64::max);
    // target size: twice the memory up to 16 GB (zstd does about 3:1 and games fill it),
    // same as memory above that
    let zram_target = mem_total.map(|total| if total <= 17_000_000 { total * 2 } else { total });
    let small_zram = zram_on
        && zram_target.is_some_and(|target| zram_size < target * 9 / 10)
        && (disk_kib > 1_048_576 || game_swap * 1_048_576.0 > zram_size as f64 * 0.9);
    if small_zram {
        checks.push(Check {
            fix: src.can_zram.then_some(Fix::Zram),
            ..check(
                "swap",
                Level::Warning,
                t("La mémoire compressée est trop petite", "Compressed memory is too small"),
                t(
                    &format!("Elle ne fait que {} Go : pendant les jeux, elle se remplit et le reste part sur le disque, d'où des à-coups. Un clic l'agrandit à {} Go.", gib(zram_size), gib(zram_target.unwrap_or(zram_size))),
                    &format!("It's only {} GB: during games, it fills up and the rest goes to the disk, hence hitches. One click enlarges it to {} GB.", gib(zram_size), gib(zram_target.unwrap_or(zram_size))),
                ),
            )
        });
    } else if zram_on && (disk_first || disk_kib > 1_048_576) {
        let used = gib(disk_kib);
        checks.push(Check {
            fix: src.can_zram.then_some(Fix::Zram),
            ..check(
                "swap",
                Level::Warning,
                t("De la mémoire est encore sur le disque", "Some memory is still on the disk"),
                if disk_first {
                    t(
                        "Le PC range la mémoire en trop sur le disque avant la mémoire compressée : chaque fois que le jeu en a besoin, l'image attend le disque. Un clic met le disque en dernier recours et remet en mémoire ce qui y est.",
                        "The PC puts extra memory on the disk before compressed memory: every time the game needs it, the picture waits for the disk. One click makes the disk a last resort and brings back what is on it.",
                    )
                } else {
                    t(
                        &format!("{used} Go sont restés sur le disque : chaque fois que le jeu ou le bureau en a besoin, l'image attend le disque. Un clic les remet en mémoire, compressés."),
                        &format!("{used} GB stayed on the disk: every time the game or the desktop needs them, the picture waits for the disk. One click brings them back to memory, compressed."),
                    )
                },
            )
        });
    } else if zram_on && swappiness_high && game_swap >= 1.0 {
        let gb = game_swap.round();
        checks.push(Check {
            fix: src.can_zram.then_some(Fix::Zram),
            ..check(
                "swap",
                Level::Warning,
                t("La mémoire du jeu part dans la mémoire compressée", "The game's memory goes to compressed memory"),
                t(
                    &format!("Pendant les parties, jusqu'à {gb} Go du jeu sont compressés alors que le PC garde des fichiers en mémoire : le processeur les décompresse à chaque fois, et le jeu perd des images. Un clic fait passer le jeu en premier."),
                    &format!("While playing, up to {gb} GB of the game gets compressed while the PC keeps files in memory: the CPU decompresses them every time, and the game loses frames. One click puts the game first."),
                ),
            )
        });
    } else if disk_kib > 1_048_576 {
        let used = gib(disk_kib);
        checks.push(Check {
            fix: src.can_zram.then_some(Fix::Zram),
            ..check(
                "swap",
                Level::Info,
                t("Conseil : mémoire bien remplie pendant les parties", "Tip: memory is quite full while playing"),
                t(
                    &format!("{used} Go de programmes en arrière-plan sont sur le disque pour laisser la mémoire au jeu. La mémoire compressée (zram, comme CachyOS) les garderait en mémoire, bien plus vite à reprendre."),
                    &format!("{used} GB of background programs are on the disk to leave memory to the game. Compressed memory (zram, like CachyOS) would keep them in memory, much faster to bring back."),
                ),
            )
        });
    }

    // vram full during a match: textures that don't fit go through system memory, hence
    // hitches
    if let Some((s, total)) = vram_full(&src.sessions) {
        let game = s.program.strip_suffix(".exe").unwrap_or(&s.program);
        let upscaler = if s.gpu_name.as_deref().is_some_and(|n| n.contains("RTX")) { "DLSS" } else { "FSR" };
        checks.push(if src.minimal_textures.contains(&s.program) {
            // nothing left to lower: no blame, just what's left to try
            check(
                "vram-full",
                Level::Info,
                t("La carte graphique est à sa limite dans ce jeu", "The graphics card is at its limit in this game"),
                t(
                    &format!("{game} remplit les {total} Go de la carte, textures déjà au plus bas : rien de plus à régler de ce côté. Ce qui reste : {upscaler} en mode Performance dans les options graphiques du jeu, qui allège la carte."),
                    &format!("{game} fills the card's {total} GB, textures already at the lowest: nothing more to set there. What's left: {upscaler} in Performance mode in the game's graphics options, which lightens the card."),
                ),
            )
        } else if src.textures_lowered.contains(&s.program) {
            check(
                "vram-full",
                Level::Info,
                t("Textures baissées d'un cran", "Textures lowered one step"),
                t(
                    &format!("{game} remplissait les {total} Go de la carte : ses textures sont baissées d'un cran. La prochaine partie dira si ça suffit."),
                    &format!("{game} filled the card's {total} GB: its textures are one step lower. The next game will tell whether that is enough."),
                ),
            )
        } else if src.lowerable_textures.contains(&s.program) {
            // Last1 Panel lowers the textures a notch itself
            Check {
                fix: Some(Fix::GameTextures),
                ..check(
                    "vram-full",
                    Level::Warning,
                    t("La mémoire de la carte graphique est pleine", "The graphics card memory is full"),
                    t(
                        &format!("{game} remplit les {total} Go de la carte, d'où des à-coups. Textures baissées d'un cran : les images restent presque les mêmes, les à-coups partent."),
                        &format!("{game} fills the card's {total} GB, hence hitches. Textures one step lower: images stay almost the same, the hitches go away."),
                    ),
                )
            }
        } else {
            check(
                "vram-full",
                Level::Warning,
                t("La mémoire de la carte graphique est pleine", "The graphics card memory is full"),
                t(
                    &format!("{game} remplit les {total} Go de la carte, d'où des à-coups. Dans le jeu, baissez la qualité des textures d'un cran : les images restent presque les mêmes, les à-coups partent."),
                    &format!("{game} fills the card's {total} GB, hence hitches. In the game, lower texture quality by one step: images stay almost the same, the hitches go away."),
                ),
            )
        });
    }

    // cpu-bound games: the card waits. What the service sampled during those matches tells
    // why, or the next match will. Never say "nothing's holding it back" when matches say
    // otherwise
    let real: Vec<&GameSession> =
        src.sessions.iter().filter(|s| s.limit != "loading" && s.minutes >= 3.0).take(5).collect();
    let cpu_bound: Vec<&&GameSession> = real.iter().filter(|s| s.limit == "cpu").collect();
    if !real.is_empty() && cpu_bound.len() * 2 > real.len() {
        let contexts: Vec<&GameContext> = cpu_bound.iter().filter_map(|s| s.context.as_ref()).collect();

        // what fixes each brake, button first
        let mut remedies: Vec<String> = Vec::new();
        let mut fix = None;

        // throttled by heat: more power would just make it hotter
        let hot = contexts.iter().any(|c| c.cpu_thermal_throttles > 0);
        let held = cpu_bound.iter().filter(|_| !hot).find_map(|s| {
            let c = s.context.as_ref()?;
            let limit = c.cpu_power_limit?;
            (s.cpu_power > 0.0 && s.cpu_power >= limit * 0.9).then_some((limit, c.cpu_power_limit_short))
        });
        if let Some((limit, short)) = held {
            let to = short.filter(|short| *short > limit).map(|w| format!(" ({limit} W → {w} W)")).unwrap_or_default();
            if crate::system::power_limit::writable(src.sys) {
                remedies.push(t(
                    &format!(
                        "C'est réglé : Last1 Panel libère le processeur{to} pendant les jeux, dès la prochaine partie."
                    ),
                    &format!("Done: Last1 Panel unlocks the CPU{to} during games, from the next game."),
                ));
            } else {
                fix = Some(Fix::CpuPowerLimit);
                remedies.push(t(
                    &format!("Il est bridé par le PC{to}. Un clic le libère pendant les jeux, chargeur branché, comme l'appli du fabricant sous Windows."),
                    &format!("It's capped by the PC{to}. One click unlocks it during games, charger plugged in, like the maker's app on Windows."),
                ));
            }
        }

        // a match never seen in performance on the charger (the first sample can land before
        // the mode switches). Those matches keep saying so once it's set
        if let Some(preference) = contexts
            .iter()
            .filter(|c| !c.on_battery)
            .filter(|c| !c.cpu_preferences.is_empty() && !c.cpu_preferences.iter().any(|p| p == "performance"))
            .find_map(|c| c.cpu_preferences.first())
        {
            if full_speed_set {
                remedies.push(t(
                    &format!(
                        "Il tournait au ralenti pendant ces parties ({preference}) : c'est réglé pour les prochaines."
                    ),
                    &format!("It ran slowed down during those games ({preference}): that's set for the next ones."),
                ));
            } else {
                fix = fix.or(full_speed);
                let click = match full_speed {
                    Some(_) => (" Un clic le met à pleine vitesse.", " One click sets it to full speed."),
                    None => ("", ""),
                };
                remedies.push(t(
                    &format!("Il tourne au ralenti pendant les jeux ({preference}).{}", click.0),
                    &format!("It runs slowed down during games ({preference}).{}", click.1),
                ));
            }
        }

        if contexts.iter().any(|c| c.on_battery) {
            remedies.push(t(
                "Jouez chargeur branché : sur batterie, le portable le ralentit.",
                "Play with the charger plugged in: on battery, the laptop slows it down.",
            ));
        }

        let throttles: u64 = contexts.iter().map(|c| c.cpu_thermal_throttles).sum();
        let razer = crate::system::razer::find(src.sys, src.dev);
        if throttles > 0
            && let Some(laptop) = &razer
        {
            // only say it's set if the match sample shows it
            let states: Vec<&str> = contexts.iter().filter_map(|c| c.razer.as_deref()).collect();
            if !crate::system::razer::writable(laptop) {
                fix = Some(Fix::RazerCooling);
                remedies.push(t(
                    "Il chauffe trop et ralentit : sous Linux, le Razer garde ses ventilateurs au calme. Un clic le règle pendant les jeux comme Synapse sous Windows : processeur Boost, ventilateurs à fond.",
                    "It runs too hot and slows down: on Linux, the Razer keeps its fans quiet. One click sets it during games like Synapse on Windows: CPU Boost, fans at full speed.",
                ));
            } else if states.iter().any(|s| crate::system::razer::applied(s)) {
                remedies.push(t(
                    "Le Razer est déjà réglé comme Synapse pendant les jeux (processeur Boost, ventilateurs à fond) et chauffe encore : surélevez l'arrière du portable, dégagez ses aérations ; s'il n'a jamais été nettoyé, la poussière et la pâte thermique sèche le brident.",
                    "The Razer is already set like Synapse during games (CPU Boost, fans at full speed) and still runs hot: raise the back of the laptop, clear its vents; if it was never cleaned, dust and dry thermal paste hold it back.",
                ));
            } else if let Some(state) = states.first() {
                remedies.push(t(
                    &format!("Il chauffe trop et ralentit : le Razer n'a pas pris le réglage de jeu ({state}). Last1 Panel le réessaie à chaque partie."),
                    &format!("It runs too hot and slows down: the Razer didn't take the game setting ({state}). Last1 Panel retries it every game."),
                ));
            } else {
                remedies.push(t(
                    "Il chauffe trop et ralentit : dès la prochaine partie, Last1 Panel règle le Razer comme Synapse sous Windows (processeur Boost, ventilateurs à fond) et vérifie qu'il l'a pris.",
                    "It runs too hot and slows down: from the next game, Last1 Panel sets the Razer like Synapse on Windows (CPU Boost, fans at full speed) and checks it took it.",
                ));
            }
        } else if throttles > 0 && crate::system::gpu::laptop(src.sys) {
            remedies.push(t(
                "Il chauffe trop et ralentit : surélevez l'arrière du portable et dégagez ses aérations.",
                "It runs too hot and slows down: raise the back of the laptop and clear its vents.",
            ));
        } else if throttles > 0 {
            remedies.push(t(
                "Il chauffe trop et ralentit : enlevez la poussière du PC et de son ventilateur, et laissez de l'air autour.",
                "It runs too hot and slows down: clear the dust from the PC and its fan, and leave some air around it.",
            ));
        }

        // memory spilling to disk: the game waits on the disk, which looks like a slow cpu
        let swapped = cpu_bound.iter().map(|s| s.swap_max).fold(0.0_f64, f64::max);
        if swapped >= 1.5 {
            let gb = swapped.round();
            if (small_zram || (zram_on && (disk_first || disk_kib > 1_048_576))) && src.can_zram {
                fix = fix.or(Some(Fix::Zram));
                remedies.push(t(
                    &format!("Pendant ces parties, jusqu'à {gb} Go de mémoire partent sur le disque : le jeu attend le disque, et c'est le processeur qui semble lent. Un clic garde tout en mémoire, compressé, comme CachyOS."),
                    &format!("During these games, up to {gb} GB of memory goes to the disk: the game waits for the disk, and the CPU looks slow. One click keeps everything in memory, compressed, like CachyOS."),
                ));
            }
            // otherwise the memory set aside goes to zram, and that's on purpose (the service
            // parks Discord and the browser there while gaming)
        }

        if contexts.iter().any(|c| c.steam_shaders) {
            remedies.push(t(
                "Steam compilait des shaders pendant ces parties, sur le processeur du jeu : Last1 Panel les fait maintenant passer après le jeu.",
                "Steam was compiling shaders during these games, on the game's CPU: Last1 Panel now makes them wait behind the game.",
            ));
        }

        let lowest = cpu_bound.iter().find(|s| src.lowest_settings.contains(&s.program));
        // samples taken and nothing to fix: it's giving everything, no warning
        let at_best = remedies.is_empty() && !contexts.is_empty();
        let why = if !remedies.is_empty() {
            remedies.join(" ")
        } else if contexts.is_empty() {
            t(
                "Last1 Panel regarde ce qui le ralentit pendant votre prochaine partie, puis le corrige ou dit ici quoi faire.",
                "Last1 Panel checks what slows it down during your next game, then fixes it or says here what to do.",
            )
        } else if let Some(s) = lowest {
            let game = s.program.strip_suffix(".exe").unwrap_or(&s.program);
            t(
                &format!(
                    "{game} est déjà au plus bas et le processeur est à pleine vitesse : rien ne le bride. Last1 Panel relève à chaque partie ce qui le charge, pour trouver ce qui peut encore être gagné."
                ),
                &format!(
                    "{game} is already at the lowest and the CPU is at full speed: nothing holds it back. Last1 Panel records what loads it every game, to find what can still be gained."
                ),
            )
        } else {
            t(
                "Il est à pleine vitesse, mais ces jeux lui en demandent plus. Dans le jeu, baissez la distance d'affichage, la foule et les ombres.",
                "It's at full speed, but these games ask for more. In the game, lower view distance, crowds and shadows.",
            )
        };

        checks.push(Check {
            fix,
            ..if at_best {
                check(
                    "cpu-limited",
                    Level::Ok,
                    t("Votre processeur donne tout dans vos jeux", "Your CPU gives its all in your games"),
                    why,
                )
            } else {
                check(
                    "cpu-limited",
                    Level::Warning,
                    t("Votre processeur ralentit vos jeux", "Your CPU slows your games down"),
                    why,
                )
            }
        });
    }

    // gpu-bound games: what gets it more frames
    let gpu_bound: Vec<&&GameSession> = real.iter().filter(|s| s.limit == "gpu").collect();
    if !real.is_empty() && gpu_bound.len() * 2 > real.len() {
        let mut remedies: Vec<String> = Vec::new();
        let mut fix = None;

        // power limit under the card's max: the highest of right now (the button may have
        // raised it since) and of the matches. Not on an NVIDIA laptop, which moves it by
        // itself: the driver takes none from us
        let ours = crate::system::gpu::games_gpu(src.gpus).is_none_or(|gpu| !gpu.power_set_by_laptop(laptop_pc));
        let now = crate::system::game_context::sample(src.sys, src.exec, src.gpus);
        let below = std::iter::once(now.gpu_power_limit.zip(now.gpu_power_limit_max))
            .chain(
                gpu_bound.iter().map(|s| s.context.as_ref().and_then(|c| c.gpu_power_limit.zip(c.gpu_power_limit_max))),
            )
            .flatten()
            .reduce(|(limit, max), (l, m)| (limit.max(l), max.max(m)))
            .filter(|(limit, max)| ours && *max > limit * 1.05);
        if let Some((limit, max)) = below {
            fix = Some(Fix::GpuPowerMax);
            remedies.push(t(
                &format!(
                    "Elle est bridée à {limit} W alors qu'elle peut aller à {max} W. Un clic la libère, pour de bon."
                ),
                &format!("It's capped at {limit} W while it can go up to {max} W. One click unlocks it, for good."),
            ));
        }

        let games = src.gpus.iter().find(|g| g.games);
        let rtx = games.and_then(|g| g.name.as_deref()).is_some_and(|name| name.contains("RTX"));
        // button first, the in-game tip only comes when there's nothing to unlock
        if fix.is_none() {
            remedies.push(if rtx {
                t(
                    "Pour encore plus d'images : DLSS en Qualité dans le jeu.",
                    "For even more frames: DLSS on Quality in the game.",
                )
            } else {
                t(
                    "Pour encore plus d'images : FSR (ou XeSS) en Qualité dans le jeu.",
                    "For even more frames: FSR (or XeSS) on Quality in the game.",
                )
            });
        }

        // card maxed with nothing holding it back: the PC gives all it has, that's the right
        // balance. DLSS or FSR to go further
        let (level, title) = if fix.is_some() {
            (Level::Warning, t("Votre carte graphique peut aller plus vite", "Your graphics card can go faster"))
        } else {
            (
                Level::Ok,
                t("Votre carte graphique donne tout dans les jeux", "Your graphics card gives its all in games"),
            )
        };

        checks.push(Check {
            fix,
            ..check(
                "gpu-limited",
                level,
                title,
                if fix.is_some() {
                    remedies.join(" ")
                } else {
                    t(
                        &format!("Rien ne la retient. {}", remedies.join(" ")),
                        &format!("Nothing holds it back. {}", remedies.join(" ")),
                    )
                },
            )
        });
    }

    // laptop screen: Panel Self Refresh (screen holds the last frame and the chip stops
    // sending when nothing moves) leaves a faint grid or a frozen frame on lots of laptops,
    // gone at the first move. Waking up from it also delays the first frame
    if !src.psr_off
        && let Some(driver) = psr_panel(src.sys, src.gpus)
    {
        checks.push(Check {
            fix: Some(Fix::PanelSelfRefresh),
            ..check(
                "panel-self-refresh",
                Level::Info,
                t(
                    "Écran du portable : Panel Self Refresh actif",
                    "Laptop screen: Panel Self Refresh on",
                ),
                t(
                    &format!(
                        "Quand l'image ne bouge plus, l'écran la garde et la puce graphique ({driver}) cesse de l'envoyer. Sur bien des portables, ça laisse un fin quadrillage ou une image figée qui part au premier mouvement, et la reprise retarde l'image suivante. Le couper supprime ces défauts (un peu plus de batterie à l'arrêt) ; il vaut après un redémarrage."
                    ),
                    &format!(
                        "When the image stops moving, the screen keeps it and the graphics chip ({driver}) stops sending it. On many laptops, this leaves a fine grid or a frozen image that goes away at the first move, and waking up delays the next frame. Turning it off removes these flaws (a bit more battery at idle); it applies after a restart."
                    ),
                ),
            )
        });
    }

    // Steam compiling shaders in the background
    if let Some(precache) = &src.precache {
        let percent = precache
            .done
            .zip(precache.total)
            .filter(|(_, total)| *total > 0)
            .map(|(done, total)| format!(" ({} %)", u64::from(done) * 100 / u64::from(total)))
            .unwrap_or_default();

        let threads = precache.threads.map(|threads| {
            (
                format!(" Steam lui donne {threads} cœur(s) sur {}.", precache.cores),
                format!(" Steam gives it {threads} core(s) out of {}.", precache.cores),
            )
        });
        let (threads_fr, threads_en) = threads.unwrap_or_default();
        checks.push(check(
            "shader-precache",
            Level::Warning,
            match &precache.game {
                Some(game) => t(
                    &format!("Steam compile les shaders de {game}{percent}"),
                    &format!("Steam is compiling the shaders of {game}{percent}"),
                ),
                None => t(
                    &format!("Steam compile des shaders{percent}"),
                    &format!("Steam is compiling shaders{percent}"),
                ),
            },
            t(
                &format!(
                    "C'est Steam (« Traitement des shaders Vulkan »), après une mise à jour d'un jeu ou du pilote : il occupe le processeur, les jeux peuvent saccader jusqu'à la fin. Ensuite, ils tournent mieux.{threads_fr}{}",
                    if precache.readable { "" } else { " (Avancement illisible par Last1 Panel.)" }
                ),
                &format!(
                    "It's Steam (“Vulkan shader processing”), after a game or driver update: it keeps the CPU busy, games may stutter until it ends. Afterwards, they run better.{threads_en}{}",
                    if precache.readable { "" } else { " (Progress unreadable by Last1 Panel.)" }
                ),
            ),
        ));
    }

    checks.sort_by_key(|check| check.level);

    let sessions: Vec<GameSession> =
        src.sessions.iter().map(|s| GameSession { details: session_details(s), ..s.clone() }).collect();
    let text = text(&facts, &checks, &sessions);
    Report { checks, facts, sessions, text, go_to_linux: src.go_to_linux }
}

pub(crate) fn text(facts: &[(String, String)], checks: &[Check], sessions: &[GameSession]) -> String {
    let mut text = t("Last1 Panel — diagnostic des performances\n\n", "Last1 Panel — performance diagnostic\n\n");
    for (name, value) in facts {
        text.push_str(&format!("{name}{}{value}\n", colon()));
    }
    text.push('\n');
    for check in checks {
        let mark = match check.level {
            Level::Problem => "[!!]",
            Level::Warning => "[! ]",
            Level::Info => "[i ]",
            Level::Ok => "[ok]",
        };
        text.push_str(&format!("{mark} {} — {}\n", check.title, check.detail));
    }
    if !sessions.is_empty() {
        text.push_str(&t("\nDernières parties (MangoHud)\n", "\nLast games (MangoHud)\n"));
        for s in sessions {
            let limit = match s.limit {
                "gpu" => t("limité par la carte graphique", "limited by the graphics card"),
                "cpu" => t("limité par le processeur", "limited by the CPU"),
                "cap" => t("tenu au plafond d'images (synchro ou limite)", "held at the frame cap (sync or limit)"),
                "loading" => t(
                    "pas une vraie partie (chargement, shaders, jeu en arrière-plan ou en pause), non mesurée",
                    "not a real game (loading, shaders, game in the background or paused), not measured",
                ),
                _ => "?".into(),
            };
            // frame gen on top of the measurement: average unknown
            let average = if s.generated_frames { "?".to_string() } else { s.fps_average.to_string() };
            let GameSession { program, started, minutes, fps_one_percent_low: low, .. } = s;
            let (cpu, gpu, clock) = (s.cpu_load, s.gpu_load, s.gpu_clock);
            text.push_str(&t(
                &format!("{program} — {started}, {minutes} min : {average} i/s (1 % : {low}), processeur {cpu} %, carte {gpu} % à {clock} MHz → {limit}\n"),
                &format!("{program} — {started}, {minutes} min: {average} FPS (1 %: {low}), CPU {cpu} %, GPU {gpu} % at {clock} MHz → {limit}\n"),
            ));
            let details = session_details(s);
            if !details.is_empty() {
                text.push_str(&format!("    {}\n", details.join(semicolon())));
            }
        }
    }
    text
}

/// What explains a match beyond fps: the card that drew it, power and temps (MangoHud), and
/// what the service sampled around it (power source, modes, gpu brakes...).
fn session_details(s: &GameSession) -> Vec<String> {
    let mut details = Vec::new();
    if let Some(gpu) = &s.gpu_name {
        details.push(t(&format!("dessinée par {gpu}"), &format!("drawn by {gpu}")));
    }
    if s.generated_frames {
        details.push(t(
            "images inventées (Lossless Scaling)\u{202f}: moyenne inconnue, 1 % des vraies images",
            "generated frames (Lossless Scaling): average unknown, 1 % of real frames",
        ));
    }
    if s.gpu_power > 0.0 {
        details.push(t(
            &format!("carte {} W (au plus {} W)", s.gpu_power, s.gpu_power_max),
            &format!("card {} W (at most {} W)", s.gpu_power, s.gpu_power_max),
        ));
    }
    if s.gpu_temp_max > 0.0 {
        details.push(t(&format!("carte jusqu'à {} °C", s.gpu_temp_max), &format!("card up to {} °C", s.gpu_temp_max)));
    }
    if s.cpu_temp_max > 0.0 || s.cpu_mhz > 0.0 {
        details.push(t(
            &format!("processeur jusqu'à {} °C, {} MHz en moyenne", s.cpu_temp_max, s.cpu_mhz),
            &format!("CPU up to {} °C, {} MHz on average", s.cpu_temp_max, s.cpu_mhz),
        ));
    }
    if s.cpu_power > 0.0 {
        details.push(t(&format!("processeur {} W", s.cpu_power), &format!("CPU {} W", s.cpu_power)));
    }
    if s.frames_25_50 > 0 {
        details.push(t(
            &format!("{} relevés entre 25 et 50 ms ; 0,1 % : {} i/s", s.frames_25_50, s.fps_point_one_low),
            &format!("{} samples between 25 and 50 ms; 0.1 %: {} FPS", s.frames_25_50, s.fps_point_one_low),
        ));
    }
    if s.spikes_50 > 0 {
        let at: Vec<String> = s.spike_minutes.iter().take(6).map(|m| m.to_string()).collect();
        let at = if at.is_empty() { String::new() } else { format!(" ({} min)", at.join(", ")) };
        details.push(t(
            &format!("{} à-coups de plus de 50 ms, {} de plus de 100 ms{at}", s.spikes_50, s.spikes_100),
            &format!("{} hitches over 50 ms, {} over 100 ms{at}", s.spikes_50, s.spikes_100),
        ));
    }
    let vram_total = s.context.as_ref().and_then(|c| c.gpu_vram_total);
    if s.vram_max > 0.0 {
        let of = vram_total.map(|total| format!(" sur {total}")).unwrap_or_default();
        let of_en = vram_total.map(|total| format!(" of {total}")).unwrap_or_default();
        details.push(t(
            &format!("mémoire de la carte jusqu'à {} Go{of}", s.vram_max),
            &format!("card memory up to {} GB{of_en}", s.vram_max),
        ));
    }
    if s.ram_max > 0.0 {
        details.push(t(
            &format!("mémoire vive jusqu'à {} Go, échange {} Go", s.ram_max, s.swap_max),
            &format!("RAM up to {} GB, swap {} GB", s.ram_max, s.swap_max),
        ));
    }
    let Some(c) = &s.context else { return details };
    if c.on_battery {
        details.push(t("sur batterie", "on battery"));
    }
    if !c.platform_profiles.is_empty() {
        details.push(t(
            &format!("mode du PC {}", c.platform_profiles.join("/")),
            &format!("PC mode {}", c.platform_profiles.join("/")),
        ));
    }
    if !c.cpu_preferences.is_empty() {
        details.push(t(
            &format!("processeur en {}", c.cpu_preferences.join("/")),
            &format!("CPU at {}", c.cpu_preferences.join("/")),
        ));
    }
    if let (Some(limit), Some(max)) = (c.gpu_power_limit, c.gpu_power_limit_max) {
        details.push(t(
            &format!("limite de la carte {limit} W sur {max} W possibles"),
            &format!("card limit {limit} W of {max} W possible"),
        ));
    }
    if !c.gpu_throttle.is_empty() {
        let names: Vec<String> = c
            .gpu_throttle
            .iter()
            .map(|reason| match reason.as_str() {
                "power" => t("limite de puissance", "power limit"),
                "thermal" => t("chaleur", "heat"),
                "power-brake" => t("frein du chargeur", "charger brake"),
                "hw-slowdown" => t("ralentissement matériel", "hardware slowdown"),
                other => other.to_string(),
            })
            .collect();
        details.push(t(
            &format!("carte freinée : {}", names.join(", ")),
            &format!("card held back: {}", names.join(", ")),
        ));
    }
    if let Some(limit) = c.cpu_power_limit {
        let short = c.cpu_power_limit_short.map(|w| format!(", {w} W en pointe")).unwrap_or_default();
        let short_en = c.cpu_power_limit_short.map(|w| format!(", {w} W peak")).unwrap_or_default();
        details
            .push(t(&format!("processeur limité à {limit} W{short}"), &format!("CPU limited to {limit} W{short_en}")));
    }

    // the count sums every core at every tick, so millions that just mean "yes"
    if c.cpu_thermal_throttles > 0 {
        details.push(t("processeur bridé par la chaleur", "CPU throttled by heat"));
    }
    if let Some(razer) = &c.razer {
        details.push(format!("Razer {razer}"));
    }
    if !c.cpu_users.is_empty() {
        details.push(t(
            &format!("processeur pris par {}", c.cpu_users.join(", ")),
            &format!("CPU used by {}", c.cpu_users.join(", ")),
        ));
    }
    // frame generation: did it actually kick in?
    if let Some((fr, en)) = crate::games::smooth_motion::summary(c) {
        details.push(t(&fr, &en));
    }
    if c.steam_shaders {
        details.push(t("Steam compilait des shaders", "Steam was compiling shaders"));
    }
    if let (Some(zram), Some(disk)) = (c.zram_used_max, c.swap_disk_max) {
        details.push(t(
            &format!("échange jusqu'à {zram} Go en mémoire compressée, {disk} Go sur le disque"),
            &format!("swap up to {zram} GB in compressed memory, {disk} GB on disk"),
        ));
    }
    if !c.memory_users.is_empty() {
        details.push(t(
            &format!("mémoire prise par {}", c.memory_users.join(", ")),
            &format!("memory used by {}", c.memory_users.join(", ")),
        ));
    }
    if !c.background_compressed.is_empty() {
        details.push(t(
            &format!("rangé en mémoire compressée : {}", c.background_compressed.join(", ")),
            &format!("moved to compressed memory: {}", c.background_compressed.join(", ")),
        ));
    }
    for change in &c.input_changes {
        details.push(t(&format!("à {change}"), &format!("at {change}")));
    }
    if c.nvidia_powerd == Some(false) {
        details.push(t("Dynamic Boost (nvidia-powerd) arrêté", "Dynamic Boost (nvidia-powerd) stopped"));
    }
    if c.through_other_gpu {
        details.push(t(
            "image affichée par une autre puce (portable hybride)",
            "image shown through another chip (hybrid laptop)",
        ));
    }
    details
}

/// Biggest prefetchable BAR of the card (its VRAM as the CPU sees it), as (index, size).
/// Reads sysfs `resource`, one "start end flags" line per BAR.
fn largest_prefetchable_bar(path: &Path) -> Option<(usize, u64)> {
    const PREFETCH: u64 = 0x2000;
    let hex = |s: &str| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok();
    read(path)?
        .lines()
        .take(6)
        .enumerate()
        .filter_map(|(bar, line)| {
            let mut parts = line.split_whitespace();
            let (start, end, flags) = (hex(parts.next()?)?, hex(parts.next()?)?, hex(parts.next()?)?);
            (end > start && flags & PREFETCH != 0).then(|| (bar, end - start + 1))
        })
        .max_by_key(|(_, size)| *size)
}

/// What keeps ntsync from loading at boot: a modprobe.d file (`blacklist ntsync`,
/// `install ntsync ...`) or the kernel cmdline (module_blacklist=, modprobe.blacklist=).
fn ntsync_blocker(dirs: &[&Path], cmdline: &str) -> Option<String> {
    for dir in dirs {
        let mut files: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        for file in files {
            let text = fs::read_to_string(&file).unwrap_or_default();
            let blocks = text.lines().any(|line| {
                let words: Vec<&str> = line.split_whitespace().collect();
                matches!(words.as_slice(), ["blacklist", "ntsync", ..] | ["install", "ntsync", ..])
            });
            if blocks {
                return Some(file.display().to_string());
            }
        }
    }
    cmdline
        .split_whitespace()
        .filter_map(|arg| arg.strip_prefix("module_blacklist=").or_else(|| arg.strip_prefix("modprobe.blacklist=")))
        .any(|list| list.split(',').any(|name| name == "ntsync"))
        .then(|| t("la ligne de commande du noyau", "the kernel command line"))
}

/// Unit running the sched_ext scheduler (a `scx_*` process), from its cgroup: e.g.
/// `scx_loader.service`, or the full path when it's not a system service.
fn scheduler_unit(proc_dir: &Path) -> Option<String> {
    fs::read_dir(proc_dir).into_iter().flatten().flatten().find_map(|entry| {
        let numeric = entry.file_name().to_str().is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
        let comm = read(&entry.path().join("comm"))?;
        if !numeric || !comm.starts_with("scx_") || comm == "scx_loader" {
            return None;
        }
        let cgroup = read(&entry.path().join("cgroup"))?;
        let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?.to_string();
        Some(match path.strip_prefix("/system.slice/").and_then(|rest| rest.split('/').next()) {
            Some(unit) if unit.ends_with(".service") => unit.to_string(),
            _ => format!("{comm} ({path})"),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::FakeExec;
    use std::path::PathBuf;

    fn gpu(version: &str) -> Gpu {
        Gpu {
            card: "card1".into(),
            pci_slot: "0000:01:00.0".into(),
            vendor: Vendor::Nvidia,
            vendor_id: 0x10de,
            device_id: 0x2786,
            name: Some("GeForce RTX 4070".into()),
            driver: Some("nvidia".into()),
            driver_version: Some(version.into()),
            boot_vga: true,
            integrated: false,
            games: true,
            connectors: vec![],
        }
    }

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    struct Pc {
        _dir: tempfile::TempDir,
        sys: PathBuf,
        dev: PathBuf,
        proc_dir: PathBuf,
    }

    fn pc() -> Pc {
        let dir = tempfile::tempdir().unwrap();
        let (sys, dev, proc_dir) = (dir.path().join("sys"), dir.path().join("dev"), dir.path().join("proc"));
        fs::create_dir_all(&dev).unwrap();
        write(proc_dir.join("cpuinfo"), "processor : 0\nmodel name\t: AMD Ryzen 9 7950X3D 16-Core Processor\n");
        Pc { _dir: dir, sys, dev, proc_dir }
    }

    /// powerprofilesctl on a CPU with a performance mode, now in `current`.
    fn profiles(current: &str) -> FakeExec {
        let list = "  performance:\n    CpuDriver:\tamd_pstate\n    Degraded:   no\n\n* balanced:\n\n  power-saver:\n";
        FakeExec::new().on("powerprofilesctl", &format!("{current}\n")).on_args(
            "powerprofilesctl",
            &["list"],
            crate::exec::Output { stdout: list.into(), ..Default::default() },
        )
    }

    /// PC with nothing special: Plasma, pacman, every game through Last1 Panel, no match.
    fn plain<'a>(pc: &'a Pc, exec: &'a FakeExec, settings: &'a Settings) -> Sources<'a> {
        Sources {
            sys: &pc.sys,
            dev: &pc.dev,
            proc_dir: &pc.proc_dir,
            exec,
            env: &|_| None,
            next_login_env: &|_| None,
            settings,
            gpus: &[],
            desktop: Desktop::Plasma,
            default_proton: None,
            recent_games: Vec::new(),
            last_launch: None,
            version: "0.1.0.r56".into(),
            go_to_linux_version: None,
            pcie_in_game: Vec::new(),
            gamemode_allowed: true,
            psr_off: false,
            precache: None,
            sessions: Vec::new(),
            mangohud: true,
            wrapped_games: Some((3, 3)),
            go_to_linux: false,
            can_zram: true,
            pacman: true,
            updates: Vec::new(),
            minimal_textures: Vec::new(),
            lowest_settings: Vec::new(),
            lowerable_textures: Vec::new(),
            textures_lowered: Vec::new(),
        }
    }

    /// Level and button of one check of the report.
    fn found(src: &Sources, id: &str) -> Option<(Level, Option<Fix>)> {
        run(src).checks.into_iter().find(|c| c.id == id).map(|c| (c.level, c.fix))
    }

    #[test]
    fn finds_what_costs_frames() {
        let pc = pc();
        write(pc.proc_dir.join("meminfo"), "MemTotal: 32768000 kB\n");
        // disk swap only, 3 GB used: tip, plus one-click zram
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/swap/swapfile                          file\t8388604\t3145728\t-2\n",
        );
        write(pc.proc_dir.join("sys/kernel/split_lock_mitigate"), "1\n");
        write(pc.sys.join("kernel/sched_ext/state"), "enabled\n");
        write(pc.sys.join("kernel/sched_ext/root/ops"), "lavd\n");
        write(pc.sys.join("bus/platform/drivers/amd_x3d_vcache/AMDI0101:00/amd_x3d_mode"), "frequency\n");
        let device = pc.sys.join("bus/pci/devices/0000:01:00.0");
        write(device.join("current_link_width"), "4\n");
        write(device.join("max_link_width"), "16\n");
        // BAR0 (registers), BAR1 is 256 MB prefetchable but could go to 16 GB:
        // Resizable BAR is off in the BIOS
        write(
            device.join("resource"),
            "0x00000000fb000000 0x00000000fbffffff 0x0000000000040200\n0x000000e000000000 0x000000e00fffffff 0x000000000014220c\n",
        );
        write(device.join("resource1_resize"), "0000000000007fc0\n");
        let mut settings = Settings::default();
        settings.games.global.low_latency = LowLatency::On;
        let exec = profiles("balanced");
        let report = run(&Sources {
            sys: &pc.sys,
            dev: &pc.dev,
            proc_dir: &pc.proc_dir,
            exec: &exec,
            env: &|_| None,
            next_login_env: &|_| None,
            settings: &settings,
            gpus: &[gpu("580.95.05")],
            desktop: Desktop::Hyprland,
            default_proton: Some("proton-cachyos-slr".into()),
            recent_games: vec!["ARC Raiders (proton_experimental)".into()],
            last_launch: None,
            version: "0.1.0.r56".into(),
            go_to_linux_version: Some("2026.10.19-cf9724f".into()),
            pcie_in_game: vec![GameLink { slot: "0000:01:00.0".into(), width: 4, speed: None }],
            gamemode_allowed: true,
            psr_off: false,
            precache: Some(crate::games::shaders::Precache {
                game: Some("ARC Raiders".into()),
                done: Some(42),
                total: Some(100),
                readable: true,
                processes: 4,
                cpu_ticks: 120_000,
                running_secs: Some(1800),
                threads: Some(2),
                cores: 16,
                restart_to_speed_up: true,
            }),
            sessions: vec![GameSession {
                program: "PioneerGame.exe".into(),
                started: "2026-10-18 21:04".into(),
                minutes: 32.0,
                fps_average: 58.0,
                fps_one_percent_low: 31.0,
                cpu_load: 45.0,
                gpu_load: 60.0,
                gpu_clock: 2610.0,
                limit: "cpu",
                ..Default::default()
            }],
            mangohud: false,
            wrapped_games: Some((0, 3)),
            go_to_linux: true,
            can_zram: true,
            pacman: false,
            updates: Vec::new(),
            minimal_textures: Vec::new(),
            lowest_settings: Vec::new(),
            lowerable_textures: Vec::new(),
            textures_lowered: Vec::new(),
        });
        let ids =
            |level: Level| -> Vec<&str> { report.checks.iter().filter(|c| c.level == level).map(|c| c.id).collect() };
        assert_eq!(ids(Level::Problem), ["x3d", "pcie"]);

        // the only match is cpu-limited with no samples: the next one will tell
        // (never "nothing's holding you back")
        let cpu = report.checks.iter().find(|c| c.id == "cpu-limited").unwrap();
        assert_eq!(cpu.title, "Votre processeur ralentit vos jeux");
        assert!(cpu.detail.contains("pendant votre prochaine partie"), "{}", cpu.detail);
        assert_eq!(
            ids(Level::Warning),
            [
                "power",
                "split-lock",
                "ntsync",
                "shader-cache",
                "rebar",
                "driver",
                "measure",
                "low-latency",
                "cpu-limited",
                "shader-precache"
            ]
        );
        assert_eq!(ids(Level::Info), ["scheduler", "swap"]);
        let fixes: Vec<Fix> = report.checks.iter().filter_map(|c| c.fix).collect();
        assert_eq!(
            fixes,
            [
                Fix::X3dCache,
                Fix::Performance,
                Fix::SplitLock,
                Fix::Ntsync,
                Fix::ShaderCache,
                Fix::InstallMangoHud,
                Fix::LowLatency,
                Fix::Scheduler,
                Fix::Zram
            ]
        );
        assert!(report.text.contains("AMD Ryzen 9 7950X3D") && report.text.contains("balanced"));
        // versions first so you see right away if the PC is up to date
        assert!(
            report.text.starts_with(
                "Last1 Panel — diagnostic des performances\n\nLast1 Panel : 0.1.0.r56\ngo-to-linux : 2026.10.19-cf9724f\n"
            ),
            "{}",
            report.text
        );
        assert!(report.checks.iter().any(|c| c.title == "Steam compile les shaders de ARC Raiders (42 %)"));
        assert!(
            report.text.contains("proton-cachyos-slr") && report.text.contains("lavd") && report.text.contains("[!!]")
        );
    }

    #[test]
    fn well_set_up_pc_is_all_ok() {
        let pc = pc();
        write(pc.dev.join("ntsync"), "");
        write(pc.proc_dir.join("sys/kernel/split_lock_mitigate"), "0\n");
        write(pc.sys.join("bus/platform/drivers/amd_x3d_vcache/AMDI0101:00/amd_x3d_mode"), "cache\n");
        let device = pc.sys.join("bus/pci/devices/0000:01:00.0");
        write(device.join("current_link_width"), "16\n");
        write(device.join("max_link_width"), "16\n");
        write(
            device.join("resource"),
            "0x00000000fb000000 0x00000000fbffffff 0x0000000000040200\n0x000000c000000000 0x000000c3ffffffff 0x000000000014220c\n",
        );
        let exec = profiles("performance");
        let env = |name: &str| match name {
            "__GL_SHADER_DISK_CACHE_SIZE" => Some("12000000000".to_string()),
            "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP" => Some("1".to_string()),
            _ => None,
        };
        let mut sources = Sources {
            sys: &pc.sys,
            dev: &pc.dev,
            proc_dir: &pc.proc_dir,
            exec: &exec,
            env: &env,
            next_login_env: &|_| None,
            settings: &Settings::default(),
            gpus: &[gpu("595.58.03")],
            desktop: Desktop::Plasma,
            default_proton: None,
            recent_games: Vec::new(),
            last_launch: Some(LastLaunch {
                name: "Cyberpunk 2077".into(),
                seconds: 3 * 3600,
                measured: true,
                logged: true,
                skipped: false,
                shader_cache_mb: Some(1840),
            }),
            version: "0.1.0.r56".into(),
            go_to_linux_version: None,
            pcie_in_game: Vec::new(),
            gamemode_allowed: true,
            psr_off: false,
            precache: None,
            sessions: vec![GameSession {
                program: "Cyberpunk2077.exe".into(),
                started: "2026-10-18 21:04".into(),
                minutes: 75.0,
                fps_average: 96.0,
                fps_one_percent_low: 71.0,
                cpu_load: 38.0,
                gpu_load: 98.0,
                gpu_clock: 2745.0,
                limit: "gpu",
                ..Default::default()
            }],
            mangohud: true,
            wrapped_games: Some((1, 1)),
            go_to_linux: true,
            can_zram: true,
            pacman: false,
            updates: Vec::new(),
            minimal_textures: Vec::new(),
            lowest_settings: Vec::new(),
            lowerable_textures: Vec::new(),
            textures_lowered: Vec::new(),
        };
        let report = run(&sources);
        assert!(report.checks.iter().all(|c| c.level == Level::Ok), "{:#?}", report.checks);
        assert!(report.checks.iter().any(|c| c.id == "rebar" && c.detail.contains("16384")));
        assert!(report.text.contains("Cyberpunk 2077, il y a 3 h"), "{}", report.text);
        assert!(report.text.contains("Cache des shaders du dernier jeu : 1840 Mo"), "{}", report.text);

        // launched by Last1 Panel 5 min ago with no MangoHud log: say so
        sources.last_launch = Some(LastLaunch {
            name: "ARC Raiders".into(),
            seconds: 300,
            measured: true,
            logged: false,
            skipped: false,
            shader_cache_mb: None,
        });
        let measure = run(&sources).checks.into_iter().find(|c| c.id == "measure").unwrap();
        assert_eq!(measure.level, Level::Info, "nothing for the player to fix");
        assert!(measure.detail.contains("ARC Raiders") && measure.detail.contains("il y a 5 min"));

        // game just started: no alert yet
        sources.last_launch = Some(LastLaunch {
            name: "ARC Raiders".into(),
            seconds: 30,
            measured: true,
            logged: false,
            skipped: false,
            shader_cache_mb: None,
        });
        assert!(run(&sources).checks.iter().all(|c| c.level == Level::Ok));

        // NVIDIA card, unknown MangoHud (like before 0.8.5): one match in five,
        // said with nothing to fix
        let measure = |sources: &Sources| run(sources).checks.into_iter().find(|c| c.id == "measure").unwrap();
        let sampled = measure(&sources);
        assert_eq!(sampled.level, Level::Ok);
        assert!(sampled.detail.contains("une partie sur cinq"), "{}", sampled.detail);

        // match skipped on purpose 5 min ago, no log: nothing missed
        sources.last_launch = Some(LastLaunch {
            name: "ARC Raiders".into(),
            seconds: 300,
            measured: false,
            logged: false,
            skipped: true,
            shader_cache_mb: None,
        });
        assert!(run(&sources).checks.iter().all(|c| c.level == Level::Ok));
        assert_eq!(measure(&sources).title, "Parties mesurées");

        // no match kept: no "shows up after a minute"
        let sessions = std::mem::take(&mut sources.sessions);
        let none_yet = measure(&sources);
        assert_eq!(none_yet.title, "Aucune partie mesurée pour l'instant");
        assert!(none_yet.detail.contains("La prochaine partie mesurée apparaîtra ici"), "{}", none_yet.detail);
        sources.sessions = sessions;

        // MangoHud 0.8.5: every match gets measured
        let fixed = profiles("performance").on_args(
            "pacman",
            &["-Q", "mangohud", "lib32-mangohud"],
            crate::exec::Output { status: 0, stdout: "mangohud 0.8.5-1\n".into(), stderr: String::new() },
        );
        sources.exec = &fixed;
        assert!(measure(&sources).detail.starts_with("MangoHud enregistre chaque partie"));
    }

    #[test]
    fn each_fixable_point_has_its_button() {
        // Arch Linux, GeForce RTX 2060: 256 MB BAR1 the card can't grow (no resource1_resize)
        let pc = pc();
        write(pc.sys.join("kernel/sched_ext/state"), "enabled\n");
        write(pc.sys.join("kernel/sched_ext/root/ops"), "lavd_1.1.3_x86_64_unknown_linux_gnu\n");
        write(pc.proc_dir.join("777/comm"), "scx_lavd\n");
        write(pc.proc_dir.join("777/cgroup"), "0::/system.slice/scx-lavd-maison.service\n");
        write(pc.sys.join("devices/system/cpu/cpu0/cpufreq/scaling_governor"), "powersave\n");
        write(pc.proc_dir.join("sys/kernel/split_lock_mitigate"), "1\n");
        let device = pc.sys.join("bus/pci/devices/0000:01:00.0");
        write(
            device.join("resource"),
            "0x00000000fb000000 0x00000000fbffffff 0x0000000000040200\n0x000000e000000000 0x000000e00fffffff 0x000000000014220c\n",
        );
        let exec = FakeExec::new().without("powerprofilesctl").without("gamemoderun");
        let report = |next_login: Option<&str>| {
            let next_login = next_login.map(str::to_string);
            run(&Sources {
                sys: &pc.sys,
                dev: &pc.dev,
                proc_dir: &pc.proc_dir,
                exec: &exec,
                env: &|_| None,
                next_login_env: &|_| next_login.clone(),
                settings: &Settings::default(),
                gpus: &[Gpu { name: Some("GeForce RTX 2060 Rev. A".into()), ..gpu("615.71.09") }],
                desktop: Desktop::Hyprland,
                default_proton: None,
                recent_games: Vec::new(),
                last_launch: None,
                version: "0.1.0.r56".into(),
                go_to_linux_version: None,
                pcie_in_game: Vec::new(),
                gamemode_allowed: true,
                psr_off: false,
                precache: None,
                sessions: Vec::new(),
                mangohud: true,
                wrapped_games: Some((1, 1)),
                go_to_linux: false,
                can_zram: true,
                pacman: false,
                updates: Vec::new(),
                minimal_textures: Vec::new(),
                lowest_settings: Vec::new(),
                lowerable_textures: Vec::new(),
                textures_lowered: Vec::new(),
            })
        };
        let arch = report(None);
        let fix = |id: &str| arch.checks.iter().find(|c| c.id == id).unwrap().fix;
        assert_eq!(fix("ntsync"), Some(Fix::Ntsync));
        assert_eq!(fix("shader-cache"), Some(Fix::ShaderCache));
        assert_eq!(fix("scheduler"), Some(Fix::Scheduler));
        // the unit that starts it, for the report
        assert!(arch.facts.iter().any(|(_, value)| value == "scx-lavd-maison.service"), "{:?}", arch.facts);
        assert_eq!(fix("split-lock"), Some(Fix::SplitLock));
        // desktop without power-profiles-daemon: governor in one click
        assert_eq!(fix("power"), Some(Fix::Performance));
        // no command to type
        assert!(arch.checks.iter().all(|c| !c.detail.contains("sudo")), "{:#?}", arch.checks);

        // laptop without power-profiles-daemon: no permanent performance mode
        write(pc.sys.join("class/power_supply/BAT0/type"), "Battery\n");
        assert_eq!(report(None).checks.iter().find(|c| c.id == "power").unwrap().fix, None);

        // cache set for next login: no button anymore, just the instruction
        let pending = report(Some("12000000000"));
        let cache = pending.checks.iter().find(|c| c.id == "shader-cache").unwrap();
        assert_eq!((cache.level, cache.fix), (Level::Info, Some(Fix::Restart)));

        // CachyOS, 6 GB in zram (in memory): nothing to flag, just a fact
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t16318460\t6291456\t100\n/swap/swapfile file\t8388604\t0\t10\n",
        );
        let cachyos = report(None);
        assert!(cachyos.checks.iter().all(|c| c.id != "swap"));
        assert!(cachyos.facts.iter().any(|(name, value)| name.contains("zram") && value == "6 Go"));

        // zram is on but 7 GB stayed on disk: the game waits on them every time,
        // one click pulls them back into memory
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t16318460\t0\t100\n/swap/swapfile file\t8388604\t7340032\t-2\n",
        );
        let after = report(None);
        let left = after.checks.iter().find(|c| c.id == "swap").unwrap();
        assert_eq!((left.level, left.fix), (Level::Warning, Some(Fix::Zram)));
        assert!(left.detail.contains("7 Go sont restés sur le disque"), "{}", left.detail);

        // disk used before zram (higher priority)
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t16318460\t0\t5\n/swap/swapfile file\t8388604\t0\t10\n",
        );
        let first = report(None);
        assert!(first.checks.iter().find(|c| c.id == "swap").unwrap().detail.contains("avant la mémoire compressée"));

        // only 2 GB of zram for 16 GB and 7 GB on disk: it overflows, one click grows it
        write(pc.proc_dir.join("meminfo"), "MemTotal: 16000000 kB\n");
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t2097148\t2097148\t100\n/swapfile file\t16777212\t7340032\t-2\n",
        );
        let small = report(None);
        let swap = small.checks.iter().find(|c| c.id == "swap").unwrap();
        assert_eq!((swap.level, swap.fix), (Level::Warning, Some(Fix::Zram)));
        assert!(small.facts.iter().any(|(name, value)| name == "Échange"
            && value.starts_with("zram 2 Go (priorité 100, 2 Go) ; /swapfile 16 Go (disque, priorité -2, 7 Go)")));

        // 15 GB RAM, 15 GB zram full, 2 GB went to disk: twice the RAM
        write(pc.proc_dir.join("meminfo"), "MemTotal: 15700000 kB\n");
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t15700000\t15600000\t100\n/swapfile file\t25165820\t2097152\t-1\n",
        );
        let full = report(None);
        let swap = full.checks.iter().find(|c| c.id == "swap").unwrap();
        assert_eq!(swap.fix, Some(Fix::Zram));
        assert!(swap.detail.contains("Un clic l'agrandit à 30 Go"), "{}", swap.detail);
        write(pc.proc_dir.join("meminfo"), "MemTotal: 32768000 kB\n");

        // card can't resize: nothing to change in the BIOS
        let rebar = arch.checks.iter().find(|c| c.id == "rebar").unwrap();
        assert_eq!(rebar.level, Level::Ok);

        // kernel older than 6.1 has that file for no card at all: keep the warning
        write(pc.proc_dir.join("sys/kernel/osrelease"), "5.15.0-91-generic\n");
        assert_eq!(report(None).checks.iter().find(|c| c.id == "rebar").unwrap().level, Level::Warning);
        write(pc.proc_dir.join("sys/kernel/osrelease"), "7.2.7-arch1-1\n");
        assert_eq!(report(None).checks.iter().find(|c| c.id == "rebar").unwrap().level, Level::Ok);

        // only up to 256 MB: same thing
        write(device.join("resource1_resize"), "00000000000001c0\n");
        assert_eq!(report(None).checks.iter().find(|c| c.id == "rebar").unwrap().level, Level::Ok);
    }

    #[test]
    fn drivers_are_checked_against_the_repositories() {
        use crate::exec::Output;
        let pc = pc();
        let out = |status: i32, stdout: &str| Output { status, stdout: stdout.into(), ..Default::default() };
        let exec = FakeExec::new()
            .without("powerprofilesctl")
            .on_args("pacman", &["-T", "nvidia-utils", "lib32-nvidia-utils"], out(127, "lib32-nvidia-utils\n"))
            .on_args("pacman", &["-Q", "nvidia-utils"], out(0, "nvidia-utils 600.10-1\n"));
        let report = run(&Sources {
            sys: &pc.sys,
            dev: &pc.dev,
            proc_dir: &pc.proc_dir,
            exec: &exec,
            env: &|_| None,
            next_login_env: &|_| None,
            settings: &Settings::default(),
            // 580 driver loaded: with pacman there's no fixed floor anymore
            // (a GTX 10 rightly stays on the 580 branch)
            gpus: &[gpu("580.95.05")],
            desktop: Desktop::Hyprland,
            default_proton: None,
            recent_games: Vec::new(),
            last_launch: None,
            version: "0.1.0.r56".into(),
            go_to_linux_version: None,
            pcie_in_game: Vec::new(),
            gamemode_allowed: true,
            psr_off: false,
            precache: None,
            sessions: Vec::new(),
            mangohud: true,
            wrapped_games: Some((1, 1)),
            go_to_linux: false,
            can_zram: true,
            pacman: true,
            updates: vec!["firefox".into(), "nvidia-utils".into(), "lib32-nvidia-utils".into()],
            minimal_textures: Vec::new(),
            lowest_settings: Vec::new(),
            lowerable_textures: Vec::new(),
            textures_lowered: Vec::new(),
        });
        let find = |id: &str| report.checks.iter().find(|c| c.id == id);
        assert!(find("driver").is_none());
        let vulkan = find("vulkan").unwrap();
        assert_eq!((vulkan.level, vulkan.fix), (Level::Warning, Some(Fix::VulkanDriver)));
        assert!(vulkan.detail.contains("lib32-nvidia-utils"));
        let update = find("driver-update").unwrap();
        assert_eq!((update.level, update.fix), (Level::Warning, Some(Fix::SystemUpdate)));
        assert!(update.detail.contains("nvidia-utils, lib32-nvidia-utils") && !update.detail.contains("firefox"));

        // 600.10 installed, 580.95.05 loaded: restart
        let restart = find("driver-restart").unwrap();
        assert_eq!((restart.level, restart.fix), (Level::Info, Some(Fix::Restart)));
        assert!(!report.text.contains("go-to-linux"));
    }

    #[test]
    fn game_details_explain_a_laptop_session() {
        let session = GameSession {
            program: "PioneerGame.exe".into(),
            started: "2026-10-19 20:00".into(),
            minutes: 40.0,
            fps_average: 77.0,
            fps_one_percent_low: 52.0,
            cpu_load: 41.0,
            gpu_load: 98.0,
            gpu_clock: 1395.0,
            limit: "gpu",
            gpu_name: Some("GeForce RTX 3070 Laptop GPU".into()),
            gpu_power: 79.4,
            gpu_power_max: 80.1,
            gpu_temp_max: 86.0,
            cpu_temp_max: 97.0,
            cpu_mhz: 3100.0,
            cpu_power: 35.2,
            context: Some(crate::system::game_context::GameContext {
                samples: 40,
                on_battery: false,
                platform_profiles: vec!["balanced".into()],
                cpu_preferences: vec!["balance_performance".into()],
                gpu_power_limit: Some(80.0),
                gpu_power_limit_max: Some(125.0),
                gpu_throttle: vec!["power".into()],
                nvidia_powerd: Some(false),
                through_other_gpu: true,
                cpu_power_limit: Some(35.0),
                cpu_power_limit_short: Some(90.0),
                cpu_thermal_throttles: 12,
                cpu_throttle_count_start: Some(3),
                gpu_busy: None,
                gpu_busy_samples: 0,
                gpu_vram_total: None,
                razer: Some("mode 4/4, processeur 3, carte 2".into()),
                cpu_users: vec!["PioneerGame.exe 520 %".into(), "fossilize_repla 300 %".into()],
                background_compressed: vec!["discord 1.2 Go".into()],
                zram_used_max: Some(9.5),
                swap_disk_max: Some(0.0),
                memory_users: vec!["PioneerGame.exe 9.8 Go".into()],
                steam_shaders: true,
                input_changes: vec!["12.5 souris Logitech USB Receiver (récepteur USB 046d:c547) débranché(e)".into()],
                ..Default::default()
            }),
            details: Vec::new(),
            timeline: Vec::new(),
            ..GameSession::default()
        };
        let line = session_details(&session).join(" ; ");
        assert_eq!(
            line,
            "dessinée par GeForce RTX 3070 Laptop GPU ; carte 79.4 W (au plus 80.1 W) ; carte jusqu'à 86 °C ; \
             processeur jusqu'à 97 °C, 3100 MHz en moyenne ; processeur 35.2 W ; mode du PC balanced ; \
             processeur en balance_performance ; limite de la carte 80 W sur 125 W possibles ; \
             carte freinée : limite de puissance ; processeur limité à 35 W, 90 W en pointe ; \
             processeur bridé par la chaleur ; Razer mode 4/4, processeur 3, carte 2 ; \
             processeur pris par PioneerGame.exe 520 %, fossilize_repla 300 % ; Steam compilait des shaders ; échange jusqu'à 9.5 Go en mémoire compressée, 0 Go sur le disque ; \
             mémoire prise par PioneerGame.exe 9.8 Go ; \
             rangé en mémoire compressée : discord 1.2 Go ; \
             à 12.5 souris Logitech USB Receiver (récepteur USB 046d:c547) débranché(e) ; \
             Dynamic Boost (nvidia-powerd) arrêté ; \
             image affichée par une autre puce (portable hybride)"
        );

        // nothing sampled, nothing made up
        assert!(session_details(&GameSession::default()).is_empty());
    }

    #[test]
    fn gamemode_needs_its_group() {
        // Arch desktop without power-profiles-daemon, governor on powersave
        let pc = pc();
        let settings = Settings::default();
        write(pc.sys.join("devices/system/cpu/cpu0/cpufreq/scaling_governor"), "powersave\n");
        let gamemode = FakeExec::new().without("powerprofilesctl");
        let power = |src: Sources| found(&src, "power").unwrap();

        // GameMode installed, user not in its group: the button adds them
        let outside = Sources { gamemode_allowed: false, ..plain(&pc, &gamemode, &settings) };
        assert_eq!(power(outside), (Level::Warning, Some(Fix::GameMode)));
        // in the group: full speed while gaming
        assert_eq!(power(plain(&pc, &gamemode, &settings)).0, Level::Ok);

        // no GameMode: permanent performance mode on a desktop...
        let nothing = FakeExec::new().without("powerprofilesctl").without("gamemoderun");
        assert_eq!(power(plain(&pc, &nothing, &settings)), (Level::Warning, Some(Fix::Performance)));
        // ...and install GameMode on a laptop
        write(pc.sys.join("class/power_supply/BAT0/type"), "Battery\n");
        assert_eq!(power(plain(&pc, &nothing, &settings)), (Level::Warning, Some(Fix::GameMode)));
        let not_arch = Sources { pacman: false, ..plain(&pc, &nothing, &settings) };
        assert_eq!(power(not_arch), (Level::Warning, None));
    }

    /// The button only shows when it changes something, and never leaves a laptop at full
    /// speed outside games.
    #[test]
    fn full_speed_button_fits_the_pc() {
        let pc = pc();
        let settings = Settings::default();
        let balanced = profiles("balanced");
        let games = |wrapped| Sources { wrapped_games: wrapped, ..plain(&pc, &balanced, &settings) };
        // desktop: full speed for good, unless the games already get it
        assert_eq!(found(&games(Some((0, 3))), "power"), Some((Level::Warning, Some(Fix::Performance))));
        assert_eq!(found(&games(Some((1, 3))), "power").unwrap().0, Level::Ok);

        write(pc.sys.join("class/power_supply/BAT0/type"), "Battery\n");
        assert_eq!(found(&games(Some((0, 3))), "power"), Some((Level::Warning, Some(Fix::WrapGames))));
        // no game installed yet: nothing to click
        assert_eq!(found(&games(None), "power").unwrap().0, Level::Ok);
        // GameMode isn't the one used here: its group doesn't matter
        let outside = Sources { gamemode_allowed: false, ..games(Some((3, 3))) };
        assert_eq!((found(&outside, "power").unwrap().0, found(&outside, "gamemode")), (Level::Ok, None));

        // power-profiles-daemon without a performance mode (older Ryzen): it can't do the job
        write(pc.sys.join("devices/system/cpu/cpu0/cpufreq/scaling_governor"), "schedutil\n");
        let no_mode = FakeExec::new().on("powerprofilesctl", "balanced\n").without("gamemoderun");
        let laptop = plain(&pc, &no_mode, &settings);
        assert_eq!(found(&laptop, "power"), Some((Level::Warning, Some(Fix::GameMode))));
        // the governor says how fast it runs there, "balanced" is all the daemon ever answers
        write(pc.sys.join("devices/system/cpu/cpu0/cpufreq/scaling_governor"), "performance\n");
        assert_eq!(found(&laptop, "power"), Some((Level::Ok, None)));
    }

    /// A match played slowed down: the button is the power check's one, and only there when
    /// that isn't set since.
    #[test]
    fn slow_cpu_in_a_past_match_has_a_button_only_if_it_would_still_be_slow() {
        let pc = pc();
        let settings = Settings::default();
        let cpu = |exec: &FakeExec, wrapped: usize, on_battery: bool| {
            let context = GameContext {
                samples: 30,
                on_battery,
                cpu_preferences: vec!["balance_performance".into()],
                ..Default::default()
            };
            let session = GameSession {
                program: "PioneerGame.exe".into(),
                minutes: 30.0,
                limit: "cpu",
                context: Some(context),
                ..Default::default()
            };
            let src =
                Sources { sessions: vec![session], wrapped_games: Some((wrapped, 3)), ..plain(&pc, exec, &settings) };
            let check = run(&src).checks.into_iter().find(|c| c.id == "cpu-limited").unwrap();
            (check.fix, check.detail)
        };
        let slow = cpu(&profiles("balanced"), 0, false);
        assert_eq!(slow.0, Some(Fix::Performance));
        assert!(slow.1.contains("Un clic le met à pleine vitesse"), "{}", slow.1);
        // set since: nothing to click
        for (exec, wrapped) in [(profiles("performance"), 0), (profiles("balanced"), 3)] {
            let set = cpu(&exec, wrapped, false);
            assert_eq!(set.0, None);
            assert!(set.1.contains("c'est réglé pour les prochaines"), "{}", set.1);
        }
        // on battery the laptop slows it down on purpose
        let battery = cpu(&profiles("balanced"), 0, true);
        assert_eq!(battery.0, None);
        assert!(battery.1.contains("chargeur branché") && !battery.1.contains("au ralenti"), "{}", battery.1);
    }

    /// The advice fits the PC: no "back of the laptop" on a desktop.
    #[test]
    fn heat_advice_tells_a_laptop_from_a_desktop() {
        let pc = pc();
        let settings = Settings::default();
        let exec = profiles("performance");
        let advice = |chassis: &str| {
            write(pc.sys.join("class/dmi/id/chassis_type"), chassis);
            let context = GameContext { samples: 30, cpu_thermal_throttles: 12, ..Default::default() };
            let session = GameSession {
                program: "PioneerGame.exe".into(),
                minutes: 30.0,
                limit: "cpu",
                context: Some(context),
                ..Default::default()
            };
            let src = Sources { sessions: vec![session], ..plain(&pc, &exec, &settings) };
            run(&src).checks.into_iter().find(|c| c.id == "cpu-limited").unwrap().detail
        };
        assert!(advice("10").contains("l'arrière du portable"));
        let desktop = advice("3");
        assert!(desktop.contains("la poussière du PC") && !desktop.contains("portable"), "{desktop}");
    }

    /// go-to-linux installs drivers by itself: nothing to click, nothing to worry about.
    #[test]
    fn go_to_linux_installs_the_driver_by_itself() {
        let pc = pc();
        let settings = Settings::default();
        let installed = crate::exec::Output { stdout: "nvidia-utils 600.10-1\n".into(), ..Default::default() };
        let exec = profiles("performance").on_args("pacman", &["-Q", "nvidia-utils"], installed);
        let gpus = [gpu("580.95.05")];
        let src = Sources {
            go_to_linux: true,
            updates: vec!["nvidia-utils".into()],
            gpus: &gpus,
            ..plain(&pc, &exec, &settings)
        };
        let checks = run(&src).checks;
        let find = |id: &str| checks.iter().find(|c| c.id == id).unwrap();
        let update = find("driver-update");
        assert_eq!((update.level, update.fix), (Level::Info, None));
        assert!(update.detail.contains("go-to-linux l'installe tout seul"), "{}", update.detail);
        let restart = find("driver-restart");
        assert_eq!((restart.level, restart.fix), (Level::Info, None));
        assert!(restart.detail.contains("à son prochain démarrage"), "{}", restart.detail);
    }

    /// The NVIDIA driver takes no power limit on a laptop, the button couldn't do anything.
    #[test]
    fn power_limit_button_leaves_nvidia_laptops_out() {
        let pc = pc();
        let settings = Settings::default();
        let exec = profiles("performance");
        let limited = |name: Option<&str>| {
            let context =
                GameContext { gpu_power_limit: Some(80.0), gpu_power_limit_max: Some(125.0), ..Default::default() };
            let session = GameSession {
                program: "PioneerGame.exe".into(),
                minutes: 30.0,
                limit: "gpu",
                context: Some(context),
                ..Default::default()
            };
            let gpus = [Gpu { name: name.map(str::to_string), ..gpu("615.71.09") }];
            let src = Sources { sessions: vec![session], gpus: &gpus, ..plain(&pc, &exec, &settings) };
            found(&src, "gpu-limited").unwrap()
        };
        assert_eq!(limited(Some("GeForce RTX 4070")), (Level::Warning, Some(Fix::GpuPowerMax)));
        assert_eq!(limited(Some("GeForce RTX 3070 Mobile / Max-Q")), (Level::Ok, None));
        // card pci.ids doesn't know yet: the chassis tells
        assert_eq!(limited(None), (Level::Warning, Some(Fix::GpuPowerMax)));
        write(pc.sys.join("class/dmi/id/chassis_type"), "10\n");
        assert_eq!(limited(None), (Level::Ok, None));
    }

    /// No button for a module the running kernel doesn't have.
    #[test]
    fn ntsync_button_needs_the_module() {
        let pc = pc();
        let settings = Settings::default();
        let has_it = profiles("performance");
        assert_eq!(found(&plain(&pc, &has_it, &settings), "ntsync"), Some((Level::Warning, Some(Fix::Ntsync))));
        let missing = profiles("performance").on_output(
            "modinfo",
            crate::exec::Output { status: 1, stderr: "Module ntsync not found.".into(), ..Default::default() },
        );
        assert_eq!(found(&plain(&pc, &missing, &settings), "ntsync"), Some((Level::Info, None)));
    }

    #[test]
    fn game_memory_compressed_while_files_stay_cached() {
        let pc = pc();
        write(pc.proc_dir.join("meminfo"), "MemTotal: 15700000 kB\n");
        // zram sized right, nothing on disk, 4.8 GB of the game in zram
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t31400000\t5033164\t100\n/swapfile file\t25165820\t0\t-2\n",
        );
        let exec = FakeExec::new();
        let swap = |swappiness: &str, swap_max: f64| {
            write(pc.proc_dir.join("sys/vm/swappiness"), swappiness);
            let session =
                GameSession { program: "PioneerGame.exe".into(), minutes: 30.0, swap_max, ..GameSession::default() };
            run(&Sources {
                sys: &pc.sys,
                dev: &pc.dev,
                proc_dir: &pc.proc_dir,
                exec: &exec,
                env: &|_| None,
                next_login_env: &|_| None,
                settings: &Settings::default(),
                gpus: &[],
                desktop: Desktop::Hyprland,
                default_proton: None,
                recent_games: Vec::new(),
                last_launch: None,
                version: "0.1.0.r56".into(),
                go_to_linux_version: None,
                pcie_in_game: Vec::new(),
                gamemode_allowed: true,
                psr_off: false,
                precache: None,
                sessions: vec![session],
                mangohud: true,
                wrapped_games: Some((3, 3)),
                go_to_linux: false,
                can_zram: true,
                pacman: true,
                updates: Vec::new(),
                minimal_textures: Vec::new(),
                lowest_settings: Vec::new(),
                lowerable_textures: Vec::new(),
                textures_lowered: Vec::new(),
            })
            .checks
            .into_iter()
            .find(|c| c.id == "swap")
        };

        // 150 (Last1 Panel's old value): the game loses to the file cache
        let high = swap("150\n", 4.8).unwrap();
        assert_eq!((high.level, high.fix), (Level::Warning, Some(Fix::Zram)));
        assert!(high.detail.contains("jusqu'à 5 Go du jeu"), "{}", high.detail);

        // 10: nothing to say, and at 150 with no match that overflowed, same
        assert!(swap("10\n", 4.8).is_none());
        assert!(swap("150\n", 0.5).is_none());
    }

    #[test]
    fn cpu_bound_games_point_at_what_really_slows_them() {
        let pc = pc();
        write(pc.proc_dir.join("meminfo"), "MemTotal: 16000000 kB\n");
        let exec = FakeExec::new();
        let cpu = |swap_max: f64, shaders: bool, lowest: bool| {
            let session = GameSession {
                program: "PioneerGame.exe".into(),
                minutes: 30.0,
                limit: "cpu",
                swap_max,
                context: Some(crate::system::game_context::GameContext {
                    steam_shaders: shaders,
                    ..Default::default()
                }),
                ..GameSession::default()
            };
            run(&Sources {
                sys: &pc.sys,
                dev: &pc.dev,
                proc_dir: &pc.proc_dir,
                exec: &exec,
                env: &|_| None,
                next_login_env: &|_| None,
                settings: &Settings::default(),
                gpus: &[],
                desktop: Desktop::Plasma,
                default_proton: None,
                recent_games: Vec::new(),
                last_launch: None,
                version: "0.1.0.r56".into(),
                go_to_linux_version: None,
                pcie_in_game: Vec::new(),
                gamemode_allowed: true,
                psr_off: false,
                precache: None,
                sessions: vec![session],
                mangohud: true,
                wrapped_games: Some((3, 3)),
                go_to_linux: false,
                can_zram: true,
                pacman: true,
                updates: Vec::new(),
                minimal_textures: Vec::new(),
                lowest_settings: if lowest { vec!["PioneerGame.exe".into()] } else { Vec::new() },
                lowerable_textures: Vec::new(),
                textures_lowered: Vec::new(),
            })
            .checks
            .into_iter()
            .find(|c| c.id == "cpu-limited")
            .unwrap()
        };

        // 2 GB of zram for 16 GB RAM, 7 GB went to disk in game
        write(
            pc.proc_dir.join("swaps"),
            "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t2097148\t2097148\t100\n/swapfile file\t16777212\t7340032\t-2\n",
        );
        let swapping = cpu(7.0, true, true);
        assert_eq!(swapping.fix, Some(Fix::Zram));
        assert!(swapping.detail.contains("jusqu'à 7 Go de mémoire partent sur le disque"), "{}", swapping.detail);
        assert!(swapping.detail.contains("Steam compilait des shaders"), "{}", swapping.detail);
        assert!(!swapping.detail.contains("baissez"), "{}", swapping.detail);

        // nothing to fix and the game's already at lowest: no "lower it"
        let lowest = cpu(0.0, false, true);
        assert!(lowest.detail.contains("PioneerGame est déjà au plus bas"), "{}", lowest.detail);
        assert_eq!((lowest.level, lowest.title.as_str()), (Level::Ok, "Votre processeur donne tout dans vos jeux"));
        assert!(cpu(0.0, false, false).detail.contains("baissez la distance"));
    }

    #[test]
    fn full_card_memory_says_to_lower_textures() {
        let pc = pc();
        let exec = FakeExec::new();
        let with_vram = |vram_max: f64, kind: u8| {
            let session = GameSession {
                program: "PioneerGame.exe".into(),
                minutes: 30.0,
                limit: "gpu",
                vram_max,
                context: Some(crate::system::game_context::GameContext {
                    gpu_vram_total: Some(6.0),
                    ..Default::default()
                }),
                ..GameSession::default()
            };
            run(&Sources {
                sys: &pc.sys,
                dev: &pc.dev,
                proc_dir: &pc.proc_dir,
                exec: &exec,
                env: &|_| None,
                next_login_env: &|_| None,
                settings: &Settings::default(),
                gpus: &[],
                desktop: Desktop::Plasma,
                default_proton: None,
                recent_games: Vec::new(),
                last_launch: None,
                version: "0.1.0.r56".into(),
                go_to_linux_version: None,
                pcie_in_game: Vec::new(),
                gamemode_allowed: true,
                psr_off: false,
                precache: None,
                sessions: vec![session],
                mangohud: true,
                wrapped_games: Some((3, 3)),
                go_to_linux: false,
                can_zram: true,
                pacman: true,
                updates: Vec::new(),
                minimal_textures: if kind == 1 { vec!["PioneerGame.exe".into()] } else { Vec::new() },
                lowest_settings: Vec::new(),
                lowerable_textures: if kind == 2 { vec!["PioneerGame.exe".into()] } else { Vec::new() },
                textures_lowered: if kind == 3 { vec!["PioneerGame.exe".into()] } else { Vec::new() },
            })
            .checks
            .into_iter()
            .find(|c| c.id == "vram-full")
        };
        let full = with_vram(5.9, 0).unwrap();
        assert_eq!(full.level, Level::Warning);
        assert!(full.detail.contains("PioneerGame remplit les 6 Go"), "{}", full.detail);
        assert!(with_vram(4.0, 0).is_none());
        let fixable = with_vram(5.9, 2).unwrap();
        assert_eq!(fixable.fix, Some(Fix::GameTextures));
        let lowered = with_vram(5.9, 3).unwrap();
        assert_eq!((lowered.level, lowered.fix), (Level::Info, None));
        let limit = with_vram(5.9, 1).unwrap();
        assert_eq!(limit.level, Level::Info);
        assert!(limit.detail.contains("textures déjà au plus bas") && limit.detail.contains("FSR"), "{}", limit.detail);
    }

    #[test]
    fn pcie_link_is_read_at_the_slot() {
        // Radeon: CPU root port (AMD 1022), the card's own switch (1002, two bridges),
        // then the gpu. The gpu sees x16 (internal) but the slot link is x8.
        let dir = tempfile::tempdir().unwrap();
        let port = dir.path().join("devices/pci0000:00/0000:00:01.1");
        let up = port.join("0000:01:00.0");
        let down = up.join("0000:02:00.0");
        let gpu = down.join("0000:03:00.0");
        let device = |path: &PathBuf, vendor: &str, current: &str, max: &str| {
            write(path.join("vendor"), &format!("{vendor}\n"));
            write(path.join("current_link_width"), &format!("{current}\n"));
            write(path.join("max_link_width"), &format!("{max}\n"));
        };
        device(&port, "0x1022", "8", "16");
        device(&up, "0x1002", "8", "16");
        device(&down, "0x1002", "16", "16");
        device(&gpu, "0x1002", "16", "16");
        let link = dir.path().join("bus/pci/devices/0000:03:00.0");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&gpu, &link).unwrap();
        assert_eq!(slot_link(&link, 0x1002), Some(SlotLink { current: 8, card: 16, slot: Some(16), speed: None }));

        // laptop: CPU port wired x8, nothing wrong
        device(&port, "0x1022", "8", "8");
        assert_eq!(slot_link(&link, 0x1002), Some(SlotLink { current: 8, card: 16, slot: Some(8), speed: None }));

        // GeForce without a switch: its own link
        assert_eq!(slot_link(&gpu, 0x10de), Some(SlotLink { current: 16, card: 16, slot: Some(16), speed: None }));

        // asleep or powered off (reads 63): nothing
        write(gpu.join("current_link_width"), "63\n");
        assert_eq!(slot_link(&gpu, 0x10de), None);
        write(gpu.join("current_link_width"), "16\n");
        write(gpu.join("power/runtime_status"), "suspended\n");
        assert_eq!(slot_link(&gpu, 0x10de), None);
    }

    #[test]
    fn laptop_link_is_only_a_fact() {
        // RTX 3080 Laptop wired x8: a fact, not a finding
        let pc = pc();
        let device = pc.sys.join("bus/pci/devices/0000:01:00.0");
        write(device.join("current_link_width"), "8\n");
        write(device.join("max_link_width"), "16\n");
        let exec = FakeExec::new();
        let pcie = |gpu: &Gpu, in_game: Option<(u32, Option<f64>)>| {
            let report = run(&Sources {
                sys: &pc.sys,
                dev: &pc.dev,
                proc_dir: &pc.proc_dir,
                exec: &exec,
                env: &|_| None,
                next_login_env: &|_| None,
                settings: &Settings::default(),
                gpus: std::slice::from_ref(gpu),
                desktop: Desktop::Plasma,
                default_proton: None,
                recent_games: Vec::new(),
                last_launch: None,
                version: "0.1.0.r56".into(),
                go_to_linux_version: None,
                pcie_in_game: in_game
                    .map(|(width, speed)| GameLink { slot: "0000:01:00.0".into(), width, speed })
                    .into_iter()
                    .collect(),
                gamemode_allowed: true,
                psr_off: false,
                precache: None,
                sessions: Vec::new(),
                mangohud: true,
                wrapped_games: Some((1, 1)),
                go_to_linux: true,
                can_zram: true,
                pacman: false,
                updates: Vec::new(),
                minimal_textures: Vec::new(),
                lowest_settings: Vec::new(),
                lowerable_textures: Vec::new(),
                textures_lowered: Vec::new(),
            });
            let fact = report
                .facts
                .iter()
                .find(|(name, _)| name.starts_with("Liaison PCI Express"))
                .map(|(_, value)| value.clone())
                .unwrap_or_default();
            (report.checks.iter().find(|c| c.id == "pcie").map(|c| c.level), fact)
        };

        // desktop at x8 while idle: needs confirming during a match
        let desktop = gpu("595.58.03");
        assert_eq!(
            pcie(&desktop, None),
            (Some(Level::Info), "x8 (carte x16, emplacement ? ; pas encore mesurée en jeu)".to_string())
        );

        // x16 in game: only lowered at idle, nothing to say
        assert_eq!(
            pcie(&desktop, Some((16, Some(16.0)))),
            (None, "x8 au repos, x16 en PCIe 4.0 en jeu (carte x16, emplacement ?)".to_string())
        );

        // still x8 in game: it's how it's plugged in
        assert_eq!(
            pcie(&desktop, Some((8, None))),
            (Some(Level::Warning), "x8, même en jeu (carte x16, emplacement ?)".to_string())
        );

        // laptop: wired that way, just info with what it costs
        let laptop = Gpu { name: Some("GeForce RTX 3080 Laptop GPU".into()), ..desktop.clone() };
        assert_eq!(pcie(&laptop, Some((8, Some(16.0)))).0, Some(Level::Info));
        assert_eq!(pcie(&laptop, None).0, None);

        // RTX 5060 Ti has 8 lanes by design, so x8 is expected
        let x8 = Gpu { name: Some("GeForce RTX 5060 Ti".into()), ..desktop.clone() };
        assert_eq!(
            pcie(&x8, Some((8, Some(32.0)))),
            (None, "x8 en PCIe 5.0, même en jeu (carte x8, emplacement ?)".to_string())
        );

        // a wireless gamepad's battery doesn't turn the tower into a laptop
        write(pc.sys.join("class/power_supply/ps-controller-battery/type"), "Battery\n");
        write(pc.sys.join("class/power_supply/ps-controller-battery/scope"), "Device\n");
        assert_eq!(pcie(&desktop, Some((8, None))).0, Some(Level::Warning));
        write(pc.sys.join("class/dmi/id/chassis_type"), "10\n");
        assert_eq!(
            pcie(&desktop, Some((8, Some(16.0)))),
            (Some(Level::Info), "x8 en PCIe 4.0, même en jeu (carte x16, emplacement ?)".to_string())
        );
    }

    #[test]
    fn integrated_amd_gpu_is_left_out() {
        // Ryzen laptop (integrated Radeon Vega at 0000:05:00.0) + GTX 1650
        let pc = pc();
        for slot in ["0000:01:00.0", "0000:05:00.0"] {
            let device = pc.sys.join("bus/pci/devices").join(slot);
            write(device.join("current_link_width"), "16\n");
            write(device.join("max_link_width"), "16\n");
            write(device.join("resource"), "0x00000000e0000000 0x00000000efffffff 0x000000000014220c\n");
        }
        let vega = Gpu {
            card: "card0".into(),
            pci_slot: "0000:05:00.0".into(),
            vendor: Vendor::Amd,
            vendor_id: 0x1002,
            device_id: 0x15d8,
            name: Some("Radeon Vega Series / Radeon Vega Mobile Series".into()),
            driver: Some("amdgpu".into()),
            driver_version: None,
            boot_vga: true,
            integrated: true,
            games: false,
            connectors: vec![],
        };
        let gtx = Gpu { name: Some("GeForce GTX 1650".into()), boot_vga: false, ..gpu("615.78.08") };
        let exec = FakeExec::new();
        let report = run(&Sources {
            sys: &pc.sys,
            dev: &pc.dev,
            proc_dir: &pc.proc_dir,
            exec: &exec,
            env: &|_| None,
            next_login_env: &|_| None,
            settings: &Settings::default(),
            gpus: &[vega, gtx],
            desktop: Desktop::Hyprland,
            default_proton: None,
            recent_games: Vec::new(),
            last_launch: None,
            version: "0.1.0.r61".into(),
            go_to_linux_version: None,
            pcie_in_game: Vec::new(),
            gamemode_allowed: true,
            psr_off: false,
            precache: None,
            sessions: Vec::new(),
            mangohud: true,
            wrapped_games: Some((1, 1)),
            go_to_linux: false,
            can_zram: true,
            pacman: true,
            updates: Vec::new(),
            minimal_textures: Vec::new(),
            lowest_settings: Vec::new(),
            lowerable_textures: Vec::new(),
            textures_lowered: Vec::new(),
        });

        // only one card checked: the GTX 1650, and its driver
        assert_eq!(report.checks.iter().filter(|c| c.id == "rebar").count(), 1);
        assert_eq!(report.facts.iter().filter(|(name, _)| name.starts_with("Liaison PCI Express")).count(), 1);
        assert!(report.checks.iter().any(|c| c.id == "driver-update" && c.detail.starts_with("nvidia 615.78.08")));
        assert!(report.facts.iter().any(|(_, v)| v == "GeForce GTX 1650 (nvidia 615.78.08) — carte des jeux"));
        assert!(report.facts.iter().any(|(_, v)| v.ends_with("— puce intégrée")));

        // no duplicate names, the UI keys them by name
        let mut names: Vec<&String> = report.facts.iter().map(|(name, _)| name).collect();
        names.sort();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "{:?}", report.facts);
    }

    #[test]
    fn amd_link_reduced_at_rest_is_not_a_fault() {
        let dir = tempfile::tempdir().unwrap();
        let levels = dir.path().join("pp_dpm_pcie");
        write(levels.clone(), "0: 2.5GT/s, x8 97Mhz *\n1: 16.0GT/s, x16 619Mhz\n");
        assert!(amd_idle_link(dir.path()));
        write(levels.clone(), "0: 2.5GT/s, x8 97Mhz\n1: 16.0GT/s, x16 619Mhz *\n");
        assert!(!amd_idle_link(dir.path()));
        fs::remove_file(levels).unwrap();
        assert!(!amd_idle_link(dir.path()));
    }

    #[test]
    fn gamemode_group_members() {
        let dir = tempfile::tempdir().unwrap();
        let group = dir.path().join("group");
        write(group.clone(), "wheel:x:998:alice\ngamemode:x:961:bob,alice\n");
        assert!(gamemode_allowed(&group, "alice") && !gamemode_allowed(&group, "carol"));
        write(group.clone(), "wheel:x:998:alice\ngamemode:x:961:\n");
        assert!(!gamemode_allowed(&group, "alice"));

        // no gamemode group: nothing to say
        write(group.clone(), "wheel:x:998:alice\n");
        assert!(gamemode_allowed(&group, "alice"));
    }

    #[test]
    fn game_time_performance_counts() {
        let pc = pc();
        let power = |exec: &FakeExec| {
            run(&Sources {
                sys: &pc.sys,
                dev: &pc.dev,
                proc_dir: &pc.proc_dir,
                exec,
                env: &|_| None,
                next_login_env: &|_| None,
                settings: &Settings::default(),
                gpus: &[],
                desktop: Desktop::Plasma,
                default_proton: None,
                recent_games: Vec::new(),
                last_launch: None,
                version: "0.1.0.r56".into(),
                go_to_linux_version: None,
                pcie_in_game: Vec::new(),
                gamemode_allowed: true,
                psr_off: false,
                precache: None,
                sessions: Vec::new(),
                mangohud: true,
                wrapped_games: Some((1, 1)),
                go_to_linux: true,
                can_zram: true,
                pacman: false,
                updates: Vec::new(),
                minimal_textures: Vec::new(),
                lowest_settings: Vec::new(),
                lowerable_textures: Vec::new(),
                textures_lowered: Vec::new(),
            })
            .checks
            .into_iter()
            .find(|c| c.id == "power")
            .map(|c| c.level)
        };

        // laptop on balanced, switched to performance while gaming
        assert_eq!(power(&profiles("balanced").on("systemctl", "active\n")), Some(Level::Ok));
        // or by Last1 Panel (powerprofilesctl launch) for games it launches
        assert_eq!(power(&profiles("balanced")), Some(Level::Ok));
        // nothing readable (VM): no opinion
        assert_eq!(power(&FakeExec::new().without("powerprofilesctl")), None);
    }

    #[test]
    fn reads_the_environment_games_get() {
        let pc = pc();
        write(pc.proc_dir.join("900/comm"), "Hyprland\n");
        write(pc.proc_dir.join("900/environ"), "HOME=/home/j\0__GL_SHADER_DISK_CACHE_SIZE=12000000000\0");

        // Steam started before the re-login so it lacks the var, and it wins over
        // the desktop (games inherit from it)
        write(pc.proc_dir.join("1200/comm"), "steam\n");
        write(pc.proc_dir.join("1200/environ"), "HOME=/home/j\0");
        assert_eq!(game_env(&pc.proc_dir, "__GL_SHADER_DISK_CACHE_SIZE"), None);
        fs::remove_dir_all(pc.proc_dir.join("1200")).unwrap();
        assert_eq!(game_env(&pc.proc_dir, "__GL_SHADER_DISK_CACHE_SIZE").as_deref(), Some("12000000000"));
    }

    #[test]
    fn finds_what_blocks_ntsync_at_boot() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path().join("a/10-beep.conf"), "blacklist pcspkr\n");
        assert_eq!(ntsync_blocker(&[&dir.path().join("a")], "quiet splash"), None);
        write(dir.path().join("b/50-wine.conf"), "# old guide\nblacklist ntsync\n");
        let found = ntsync_blocker(&[&dir.path().join("a"), &dir.path().join("b")], "").unwrap();
        assert!(found.ends_with("b/50-wine.conf"), "{found}");
        assert!(ntsync_blocker(&[], "root=/dev/sda2 module_blacklist=nouveau,ntsync").is_some());
        assert!(ntsync_blocker(&[], "modprobe.blacklist=ntsync").is_some());
        assert_eq!(ntsync_blocker(&[], "module_blacklist=nouveau"), None);
    }

    #[test]
    fn reads_etc_environment() {
        let text = "# go-to-linux\n__GL_SHADER_DISK_CACHE_SIZE=12000000000\nexport EDITOR=\"nano\"\n#MESA_SHADER_CACHE_MAX_SIZE=1G\n";
        assert_eq!(environment_value(text, "__GL_SHADER_DISK_CACHE_SIZE").as_deref(), Some("12000000000"));
        assert_eq!(environment_value(text, "EDITOR").as_deref(), Some("nano"));
        assert_eq!(environment_value(text, "MESA_SHADER_CACHE_MAX_SIZE"), None);
    }

    #[test]
    fn bars_are_read_from_sysfs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resource");
        fs::write(
            &path,
            "0x0000000000000000 0x0000000000000000 0x0000000000000000\n0x000000e000000000 0x000000e00fffffff 0x000000000014220c\n",
        )
        .unwrap();
        assert_eq!(largest_prefetchable_bar(&path), Some((1, 256 * 1024 * 1024)));
        assert_eq!(largest_prefetchable_bar(&dir.path().join("absent")), None);
    }

    #[test]
    fn panel_self_refresh_of_a_laptop_screen() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("sys");
        let intel = Gpu { card: "card0".into(), driver: Some("i915".into()), ..gpu("615.71.09") };
        let nvidia = Gpu { card: "card1".into(), ..gpu("615.71.09") };
        let connector = |name: &str, status: &str| {
            let path = sys.join("class/drm").join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("status"), format!("{status}\n")).unwrap();
        };
        connector("card1-DP-1", "connected");
        connector("card0-eDP-1", "disconnected");
        assert_eq!(psr_panel(&sys, &[intel.clone(), nvidia.clone()]), None, "laptop screen off");
        connector("card0-eDP-1", "connected");
        assert_eq!(psr_panel(&sys, &[nvidia.clone(), intel]), Some("i915"));

        // laptop screen on the NVIDIA card (MUX): no PSR to turn off
        connector("card1-eDP-1", "connected");
        assert_eq!(psr_panel(&sys, &[nvidia]), None);

        let cmdline = dir.path().join("cmdline");
        let modprobe = dir.path().join("modprobe.d");
        fs::create_dir_all(&modprobe).unwrap();
        fs::write(&cmdline, "BOOT_IMAGE=/vmlinuz-linux-cachyos root=UUID=1 quiet\n").unwrap();
        fs::write(modprobe.join("nvidia.conf"), "options nvidia NVreg_PreserveVideoMemoryAllocations=1\n").unwrap();
        assert!(!psr_off(&cmdline, &modprobe, false));
        fs::write(&cmdline, "root=UUID=1 amdgpu.dcdebugmask=0x12\n").unwrap();
        assert!(psr_off(&cmdline, &modprobe, false));
        fs::write(&cmdline, "root=UUID=1 quiet\n").unwrap();
        fs::write(modprobe.join("99-last1-panel-psr.conf"), "# off\noptions i915 enable_psr=0\n").unwrap();
        assert!(psr_off(&cmdline, &modprobe, false));
        // Limine: our file was left behind by a rebuild that failed. The player's own counts
        assert!(!psr_off(&cmdline, &modprobe, true));
        fs::write(modprobe.join("i915.conf"), "options i915 enable_psr=0\n").unwrap();
        assert!(psr_off(&cmdline, &modprobe, true));
    }
}
