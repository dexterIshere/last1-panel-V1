//! Smooth Motion (NVIDIA driver frame generation). Only turned on where it
//! actually works, checked inside the game, otherwise left alone.
//!
//! What NVIDIA and CachyOS say about it (12/2026). The driver README
//! (575.57.08 to 595.84): `NVPRESENT_ENABLE_SMOOTH_MOTION=1` turns on the
//! implicit layer `VK_LAYER_NV_present`, 64-bit Vulkan games only (so DXVK and
//! VKD3D-Proton, no OpenGL, no 32-bit). It presents from an async compute
//! queue that messes with overlays, `NVPRESENT_QUEUE_FAMILY=1` moves it to the
//! graphics queue. RTX 50 got it in 575.51.02, RTX 40 in 580.82.07.
//!
//! A limiter after the layer holds back the generated frames (NVIDIA forum),
//! so the game gets capped at half the refresh rate before generation (DXVK).
//! External limiters like MangoHud don't mix with it, and MangoHud doesn't
//! count generated frames anyway (CachyOS wiki).
//!
//! The launcher (bin/cli.rs, `run`) decides. The background service then
//! checks the game process for the variable and the loaded layer
//! (system/game_context.rs). If it didn't load, it's set aside for that game
//! until the driver changes.

use crate::i18n::{colon, t};
use crate::system::game_context::GameContext;
use crate::system::gpu::{Gpu, Vendor};
use std::fs;
use std::path::{Path, PathBuf};

/// Driver variable that turns Smooth Motion on.
pub const ENABLE: &str = "NVPRESENT_ENABLE_SMOOTH_MOTION";
/// Present queue, 1 = graphics (plays nice with overlays).
pub const QUEUE_FAMILY: &str = "NVPRESENT_QUEUE_FAMILY";
/// The driver's Vulkan layer.
pub const LAYER: &str = "VK_LAYER_NV_present";
/// What the launcher planned, read back from the game process by the service.
pub const PLANNED: &str = "LAST1_FRAMEGEN";

/// Implicit layer dirs (Vulkan loader).
pub fn implicit_layer_dirs(data_home: &Path) -> Vec<PathBuf> {
    vec![
        PathBuf::from("/usr/share/vulkan/implicit_layer.d"),
        PathBuf::from("/usr/local/share/vulkan/implicit_layer.d"),
        PathBuf::from("/etc/vulkan/implicit_layer.d"),
        data_home.join("vulkan/implicit_layer.d"),
    ]
}

/// A layer's library file name, from its manifest.
pub fn layer_library(dirs: &[PathBuf], layer: &str) -> Option<String> {
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for file in files.iter().filter(|p| p.extension().is_some_and(|e| e == "json")) {
            let Some(json) =
                fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            else {
                continue;
            };
            let layers = json.get("layers").and_then(|l| l.as_array()).cloned().unwrap_or_default();
            let found = layers
                .iter()
                .chain(json.get("layer"))
                .find(|l| l.get("name").and_then(|n| n.as_str()) == Some(layer))
                .and_then(|l| l.get("library_path")?.as_str().map(str::to_string));
            if let Some(path) = found {
                return Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// The layer library tells us something only if it's not the whole Vulkan
/// driver (that one's always loaded).
pub fn telling_library(library: &str) -> bool {
    !["libGLX_nvidia", "libnvidia-glcore", "libnvidia-eglcore", "libEGL_nvidia"]
        .iter()
        .any(|generic| library.starts_with(generic))
}

/// Card generation, as far as Smooth Motion cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generation {
    /// RTX 40 (Ada), needs driver 580.82.07+.
    Ada,
    /// RTX 50 (Blackwell) and newer, needs 575.51.02+.
    Blackwell,
}

/// From the NVIDIA PCI device id. Ada is 0x2680..0x28FF (AD102 to AD107,
/// laptops too), consumer Blackwell starts at 0x2B80 (GB202 to GB207).
/// Anything else (RTX 30 and older, compute cards) gets nothing.
pub fn generation(device_id: u32) -> Option<Generation> {
    match device_id {
        0x2680..=0x28FF => Some(Generation::Ada),
        0x2B80..=0xFFFF => Some(Generation::Blackwell),
        _ => None,
    }
}

fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.trim().split('.').map(|p| p.parse::<u32>().ok());
    Some((parts.next()??, parts.next().flatten().unwrap_or(0), parts.next().flatten().unwrap_or(0)))
}

/// Driver is recent enough for this generation.
pub fn driver_supports(generation: Generation, driver: &str) -> bool {
    let needed = match generation {
        Generation::Ada => (580, 82, 7),
        Generation::Blackwell => (575, 51, 2),
    };
    version(driver).is_some_and(|v| v >= needed)
}

/// Can this PC run Smooth Motion? Gaming card is RTX 40 or newer, recent
/// enough proprietary driver, layer installed.
pub fn pc_supports(gpu: Option<&Gpu>, layer_installed: bool) -> Result<String, Why> {
    let gpu = gpu.filter(|g| g.vendor == Vendor::Nvidia).ok_or(Why::NotNvidia)?;
    if gpu.driver.as_deref().is_some_and(|d| d != "nvidia") {
        return Err(Why::NotNvidia);
    }

    let generation = generation(gpu.device_id).ok_or(Why::Card)?;
    let driver = gpu.driver_version.clone().ok_or(Why::Driver)?;
    if !driver_supports(generation, &driver) {
        return Err(Why::Driver);
    }
    if !layer_installed {
        return Err(Why::Layer);
    }
    Ok(driver)
}

/// Why Smooth Motion stays off for this launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NotWanted,
    NotNvidia,
    /// RTX 30 or older.
    Card,
    /// Driver too old (or unknown).
    Driver,
    /// Driver layer missing (incomplete package).
    Layer,
    /// 32-bit game.
    Bits32,
    /// Game runs inside gamescope. No telling if the layer works there, the
    /// compositor is Vulkan too and gets the same variable.
    Gamescope,
    /// Proton on wined3d (OpenGL), no Vulkan.
    Wined3d,
    /// Native game capped by MangoHud, external limiters don't mix with it.
    ExternalLimiter,
    /// lsfg-vk already targets this game, never stack two generators.
    Lsfg,
    /// Didn't load in this game last time, same driver.
    FailedBefore,
    /// The player set the variable themselves, theirs wins.
    Player,
}

impl Why {
    pub fn code(self) -> &'static str {
        match self {
            Why::NotWanted => "not-wanted",
            Why::NotNvidia => "not-nvidia",
            Why::Card => "card",
            Why::Driver => "driver",
            Why::Layer => "layer",
            Why::Bits32 => "32-bit",
            Why::Gamescope => "gamescope",
            Why::Wined3d => "wined3d",
            Why::ExternalLimiter => "external-limiter",
            Why::Lsfg => "lsfg",
            Why::FailedBefore => "failed",
            Why::Player => "player",
        }
    }
}

/// What the launcher knows about this launch.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    /// Player wants generated frames (Smooth Motion setting).
    pub wanted: bool,
    /// `pc_supports` result: driver version, or why not.
    pub pc: Option<Result<String, Why>>,
    /// Bitness read from the executable, `None` if unknown.
    pub bits: Option<u8>,
    pub gamescope: bool,
    pub wined3d: bool,
    /// Native game with a frame cap (MangoHud).
    pub native_fps_limit: bool,
    /// lsfg-vk targets this game.
    pub lsfg: bool,
    /// Variable set by the player (`Some(true)` means they turned it on).
    pub player: Option<bool>,
    /// Smooth Motion didn't load in this game with this driver.
    pub failed_before: bool,
}

/// On for this launch (`Ok` holds the driver version), or why not.
pub fn decide(launch: &Launch) -> Result<String, Why> {
    if launch.player.is_some() {
        return Err(Why::Player);
    }
    if !launch.wanted {
        return Err(Why::NotWanted);
    }
    let driver = launch.pc.clone().unwrap_or(Err(Why::NotNvidia))?;
    if launch.lsfg {
        Err(Why::Lsfg)
    } else if launch.bits == Some(32) {
        Err(Why::Bits32)
    } else if launch.wined3d {
        Err(Why::Wined3d)
    } else if launch.gamescope {
        Err(Why::Gamescope)
    } else if launch.native_fps_limit {
        Err(Why::ExternalLimiter)
    } else if launch.failed_before {
        Err(Why::FailedBefore)
    } else {
        Ok(driver)
    }
}

/// Value of `LAST1_FRAMEGEN`: the plan, read back from the game later.
pub fn planned(decision: &Result<String, Why>) -> Option<String> {
    match decision {
        Ok(driver) => Some(format!("smooth-motion@{driver}")),
        Err(Why::NotWanted | Why::Player) => None,
        Err(why) => Some(format!("smooth-motion-off:{}", why.code())),
    }
}

/// Bitness of a PE (Windows game) or ELF binary. `None` if it's neither or
/// can't be read.
pub fn binary_bits(path: &Path) -> Option<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let mut head = [0u8; 64];
    file.read_exact(&mut head).ok()?;
    if head.starts_with(b"\x7fELF") {
        return match head[4] {
            1 => Some(32),
            2 => Some(64),
            _ => None,
        };
    }

    if !head.starts_with(b"MZ") {
        return None;
    }
    let offset = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as u64;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut pe = [0u8; 6];
    file.read_exact(&mut pe).ok()?;
    if &pe[..4] != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes([pe[4], pe[5]]) {
        0x014C => Some(32),
        0x8664 | 0xAA64 => Some(64),
        _ => None,
    }
}

/// Steam tools and wrappers sitting in front of the game, not the game itself.
fn tooling(path: &str) -> bool {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    path.contains("SteamLinuxRuntime")
        || path.contains("/ubuntu12_")
        || path.contains("/steamapps/common/Proton")
        || ["reaper", "_v2-entry-point", "proton", "gamescope", "mangohud", "gamemoderun", "steam-launch-wrapper"]
            .contains(&name.as_str())
}

/// The game binary in the command: the `.exe` under Proton, otherwise the
/// last file that isn't a Steam tool.
pub fn game_binary(command: &[String], proton: bool) -> Option<PathBuf> {
    let found = command.iter().rev().find(|arg| {
        let path = Path::new(arg.as_str());
        if proton {
            arg.to_lowercase().ends_with(".exe") && path.is_file()
        } else {
            path.is_absolute() && path.is_file() && !tooling(arg)
        }
    });
    found.map(PathBuf::from)
}

/// lsfg-vk asked for through env vars in the player's launch options. Covers
/// lsfg-vk 2 (`LSFGVK_ENV=1`, layer often outside the usual dirs and added via
/// `VK_ADD_IMPLICIT_LAYER_PATH`) and the older ones.
pub fn lsfg_env(existing: impl Fn(&str) -> Option<String>) -> bool {
    ["LSFGVK_ENV", "LSFGVK_MULTIPLIER", "LSFG_PROCESS", "ENABLE_LSFG", "LSFG_MULTIPLIER"]
        .iter()
        .any(|name| existing(name).is_some_and(|v| !v.trim().is_empty() && v.trim() != "0"))
}

/// lsfg-vk settings read from its env vars, for the report. `None` when
/// lsfg-vk wasn't asked for through env vars.
pub fn lsfg_settings(existing: impl Fn(&str) -> Option<String>) -> Option<String> {
    if !lsfg_env(&existing) {
        return None;
    }
    let get = |names: [&str; 2]| {
        names.iter().find_map(|n| existing(n)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    };
    let safe =
        |v: &String| v.len() <= 16 && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    let mut parts = Vec::new();
    if let Some(m) = get(["LSFGVK_MULTIPLIER", "LSFG_MULTIPLIER"]).filter(safe) {
        parts.push(format!("×{m}"));
    }
    if let Some(flow) = get(["LSFGVK_FLOW_SCALE", "LSFG_FLOW_SCALE"]).filter(safe) {
        parts.push(t(&format!("précision {flow}"), &format!("precision {flow}")));
    }
    if get(["LSFGVK_PERFORMANCE_MODE", "LSFG_PERFORMANCE_MODE"]).is_some_and(|v| v != "0") {
        parts.push(t("mode performance", "performance mode"));
    }
    if let Some(pacing) = get(["LSFGVK_PACING_MODE", "LSFG_PACING_MODE"]).filter(safe) {
        parts.push(t(&format!("cadence {pacing}"), &format!("pacing {pacing}")));
    }
    if parts.is_empty() {
        parts.push(t("réglages par défaut", "default settings"));
    }
    Some(parts.join(", "))
}

/// lsfg-vk targets this game, through its env vars or the exe named in its
/// config (`active_in`, ~/.config/lsfg-vk/conf.toml).
pub fn lsfg_targets(config_home: &Path, existing: impl Fn(&str) -> Option<String>, binary: Option<&Path>) -> bool {
    if lsfg_env(&existing) {
        return true;
    }
    let Some(name) = binary.and_then(|b| b.file_name()).map(|n| n.to_string_lossy().to_lowercase()) else {
        return false;
    };
    fs::read_to_string(config_home.join("lsfg-vk/conf.toml"))
        .is_ok_and(|text| text.to_lowercase().contains(&format!("\"{name}\"")))
}

/// The last run of this game that planned Smooth Motion didn't load it, with
/// this same driver. `app_id` is the Steam id, `program` the name MangoHud
/// gives the run.
pub fn failed_before(logs: &Path, app_id: Option<u32>, program: Option<&str>, driver: &str) -> bool {
    let Ok(entries) = fs::read_dir(logs) else { return false };
    let mut files: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".context.json")).collect();
    // file name ends with the run's date
    files.sort_by_key(|p| {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = name.trim_end_matches(".context.json").to_string();
        std::cmp::Reverse(stem.len().checked_sub(19).map(|s| stem[s..].to_string()).unwrap_or_default())
    });
    for file in files {
        let Some(context) = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<GameContext>(&t).ok())
        else {
            continue;
        };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let same_game = match (app_id, context.steam_app_id) {
            (Some(a), Some(b)) => a == b,
            _ => program.is_some_and(|p| name.starts_with(&format!("{p}_"))),
        };
        let Some(plan) = context.frame_generation_planned.as_deref().filter(|_| same_game) else { continue };
        if let Some(seen_driver) = plan.strip_prefix("smooth-motion@") {
            return seen_driver == driver
                && context.frame_generation_loaded.as_ref().is_some_and(|l| !l.iter().any(|g| g == SMOOTH_MOTION));
        }
    }
    false
}

/// Generator name in the report.
pub const SMOOTH_MOTION: &str = "Smooth Motion";

/// Frame generators loaded in the game process (from `/proc/<pid>/maps`).
/// `libraries` is a list of (name, file).
pub fn loaded(maps: &str, libraries: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, file) in libraries {
        let hit = maps.lines().any(|line| {
            line.split_whitespace()
                .nth(5)
                .and_then(|p| Path::new(p).file_name())
                .is_some_and(|f| f.to_string_lossy() == *file)
        });
        if hit && !out.contains(name) {
            out.push(name.clone());
        }
    }

    // lsfg-vk living somewhere else (VK_ADD_IMPLICIT_LAYER_PATH), spot it
    // by its file name (liblsfg-vk-layer.so)
    let lsfg = maps.lines().any(|line| {
        line.split_whitespace().nth(5).and_then(|p| Path::new(p).file_name()).is_some_and(|f| {
            let f = f.to_string_lossy().to_lowercase();
            f.contains("lsfg") && f.contains(".so")
        })
    });
    if lsfg && !out.iter().any(|name| name == "lsfg-vk") {
        out.push("lsfg-vk".into());
    }
    out
}

/// Generator libraries we can spot on this PC: Smooth Motion (driver layer),
/// lsfg-vk, and ours.
pub fn generator_libraries(data_home: &Path) -> Vec<(String, String)> {
    let implicit = implicit_layer_dirs(data_home);
    let mut libs = Vec::new();
    if let Some(lib) = layer_library(&implicit, LAYER).filter(|l| telling_library(l)) {
        libs.push((SMOOTH_MOTION.to_string(), lib));
    }
    for dir in &implicit {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.contains("lsfg")
                && let Some(lib) = fs::read_to_string(entry.path())
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .and_then(|j| j.get("layer")?.get("library_path")?.as_str().map(str::to_string))
                    .and_then(|p| Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()))
            {
                libs.push(("lsfg-vk".into(), lib));
            }
        }
    }
    let explicit = [PathBuf::from("/usr/share/vulkan/explicit_layer.d"), data_home.join("vulkan/explicit_layer.d")];
    if let Some(lib) = layer_library(&explicit, crate::paths::FRAMEGEN_LAYER_NAME) {
        libs.push(("Last1".into(), lib));
    }
    libs
}

/// Fills the run report: what the launcher planned (game process env) and
/// which generators got loaded. `process` is `/proc/<pid>`.
pub fn observe(context: &mut GameContext, process: &Path, libraries: &[(String, String)]) {
    let environ = fs::read(process.join("environ")).unwrap_or_default();
    let var = |key: &str| {
        environ.split(|b| *b == 0).find_map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            entry.strip_prefix(&format!("{key}=")).map(str::to_string)
        })
    };
    if let Some(plan) = var(PLANNED) {
        context.frame_generation_planned = Some(plan);
    }
    if context.steam_app_id.is_none() {
        context.steam_app_id = ["SteamAppId", "STEAM_COMPAT_APP_ID"].iter().find_map(|k| var(k)?.parse().ok());
    }
    if let Some(settings) = lsfg_settings(var) {
        context.lsfg_settings = Some(settings);
    }

    let Ok(maps) = fs::read_to_string(process.join("maps")) else { return };
    let mut seen = context.frame_generation_loaded.take().unwrap_or_default();
    for name in loaded(&maps, libraries) {
        if !seen.contains(&name) {
            seen.push(name);
        }
    }

    // smooth motion planned but we can't spot its library, can't conclude
    // anything
    let smooth_planned = context.frame_generation_planned.as_deref().is_some_and(|p| p.starts_with("smooth-motion@"));
    if smooth_planned && !libraries.iter().any(|(name, _)| name == SMOOTH_MOTION) {
        context.frame_generation_loaded = None;
        return;
    }
    context.frame_generation_loaded = Some(seen);
}

/// The report line: did frame generation actually kick in?
pub fn summary(context: &GameContext) -> Option<(String, String)> {
    let plan = context.frame_generation_planned.as_deref();
    let loaded = context.frame_generation_loaded.as_ref();
    let has = |name: &str| loaded.is_some_and(|l| l.iter().any(|g| g == name));
    if plan.is_some_and(|p| p.starts_with("smooth-motion@")) {
        return Some(match loaded {
            Some(_) if has(SMOOTH_MOTION) => (
                "Smooth Motion actif : couche du pilote chargée dans le jeu (MangoHud ne compte pas ses images)".into(),
                "Smooth Motion active: driver layer loaded in the game (MangoHud does not count its frames)".into(),
            ),
            Some(_) => (
                "Smooth Motion n'a pas agi : couche du pilote pas chargée par le jeu, laissé de côté pour ce jeu"
                    .into(),
                "Smooth Motion did not act: driver layer not loaded by the game, set aside for this game".into(),
            ),
            None => return None,
        });
    }
    if let Some(why) = plan.and_then(|p| p.strip_prefix("smooth-motion-off:")) {
        let (fr, en) = match why {
            "card" => ("carte trop ancienne (RTX 40 et plus récentes)", "card too old (RTX 40 and newer)"),
            "driver" => ("pilote NVIDIA trop ancien", "NVIDIA driver too old"),
            "layer" => ("couche du pilote absente", "driver layer missing"),
            "32-bit" => ("jeu 32 bits", "32-bit game"),
            "gamescope" => ("jeu dans gamescope", "game inside gamescope"),
            "wined3d" => ("jeu sans Vulkan (wined3d)", "game without Vulkan (wined3d)"),
            "external-limiter" => ("limite d'images par MangoHud", "frame limit by MangoHud"),
            "lsfg" => ("lsfg-vk vise déjà ce jeu", "lsfg-vk already targets this game"),
            "failed" => (
                "pas chargé dans ce jeu à une partie d'avant (réessayé avec un autre pilote)",
                "not loaded in this game in an earlier session (tried again with another driver)",
            ),
            _ => ("carte non NVIDIA", "not an NVIDIA card"),
        };
        return Some((format!("Smooth Motion laissé de côté : {fr}"), format!("Smooth Motion set aside: {en}")));
    }
    if has("Last1") {
        return Some((
            "génération d'images de Last1 Panel chargée dans le jeu".into(),
            "Last1 Panel frame generation loaded in the game".into(),
        ));
    }
    // lossless scaling set up by the player: log its settings to compare with
    // ours. Loaded, or asked for through env vars (library not readable)
    if has("lsfg-vk") || context.lsfg_settings.is_some() {
        let settings = context.lsfg_settings.as_deref().map(|s| format!("{}{s}", colon())).unwrap_or_default();
        let state = if has("lsfg-vk") {
            ("chargé dans le jeu", "loaded in the game")
        } else {
            ("demandé par le joueur", "asked by the player")
        };
        return Some((
            format!("Lossless Scaling (lsfg-vk) {}{settings}", state.0),
            format!("Lossless Scaling (lsfg-vk) {}{settings}", state.1),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsfg_vk_2_asked_by_launch_variables_is_read() {
        // a tester's launch options (lsfg-vk 2.0, layer in ~/Applications,
        // 12/2026)
        let vars = [
            ("LSFGVK_ENV", "1"),
            ("LSFGVK_MULTIPLIER", "3"),
            ("LSFGVK_FLOW_SCALE", "0.75"),
            ("LSFGVK_PERFORMANCE_MODE", "1"),
            ("LSFGVK_PACING_MODE", "vsync"),
        ];
        let var = |name: &str| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string());
        assert!(lsfg_env(var));
        assert!(lsfg_targets(Path::new("/nulle-part"), var, None));
        assert_eq!(lsfg_settings(var).as_deref(), Some("×3, précision 0.75, mode performance, cadence vsync"));
        assert!(!lsfg_env(|_| None));
        assert!(!lsfg_env(|n| (n == "LSFGVK_ENV").then(|| "0".into())));
        assert_eq!(lsfg_settings(|_| None), None);
        // library outside the dirs we read, spotted by name
        let maps = "7f00-7f01 r-xp 00000000 fd:01 42 /home/j/Applications/lsfg-vk-2.0.0/lib/liblsfg-vk-layer.so\n";
        assert_eq!(loaded(maps, &[]), ["lsfg-vk"]);
        let context = GameContext { lsfg_settings: lsfg_settings(var), ..Default::default() };
        assert_eq!(
            summary(&context).unwrap().0,
            "Lossless Scaling (lsfg-vk) demandé par le joueur : ×3, précision 0.75, mode performance, cadence vsync"
        );
    }
    use crate::system::game_context;

    fn nvidia(device_id: u32, driver: &str) -> Gpu {
        Gpu {
            card: "card1".into(),
            pci_slot: "0000:01:00.0".into(),
            vendor: Vendor::Nvidia,
            vendor_id: 0x10DE,
            device_id,
            name: None,
            driver: Some("nvidia".into()),
            driver_version: Some(driver.into()),
            boot_vga: true,
            integrated: false,
            games: true,
            connectors: Vec::new(),
        }
    }

    #[test]
    fn card_and_driver_decide() {
        // RTX 4070 (AD104) needs 580.82.07+
        assert_eq!(pc_supports(Some(&nvidia(0x2786, "580.82.07")), true), Ok("580.82.07".into()));
        assert_eq!(pc_supports(Some(&nvidia(0x2786, "575.64.05")), true), Err(Why::Driver));
        // RTX 5070 (GB205) from 575.51.02
        assert!(pc_supports(Some(&nvidia(0x2F04, "575.57.08")), true).is_ok());
        assert_eq!(pc_supports(Some(&nvidia(0x2F04, "570.153.02")), true), Err(Why::Driver));
        // RTX 3080 (GA102) never
        assert_eq!(pc_supports(Some(&nvidia(0x2206, "595.84")), true), Err(Why::Card));
        // layer missing
        assert_eq!(pc_supports(Some(&nvidia(0x2684, "590.48.01")), false), Err(Why::Layer));
        // nouveau, AMD
        let mut nouveau = nvidia(0x2684, "");
        nouveau.driver = Some("nouveau".into());
        assert_eq!(pc_supports(Some(&nouveau), true), Err(Why::NotNvidia));
        assert_eq!(pc_supports(None, true), Err(Why::NotNvidia));
        assert!(driver_supports(Generation::Ada, "590.48.01"));
        assert!(driver_supports(Generation::Ada, "600"));
    }

    #[test]
    fn only_where_it_acts() {
        let ok = Launch { wanted: true, pc: Some(Ok("590.48.01".into())), bits: Some(64), ..Default::default() };
        assert_eq!(decide(&ok), Ok("590.48.01".into()));
        assert_eq!(planned(&decide(&ok)).as_deref(), Some("smooth-motion@590.48.01"));
        assert_eq!(decide(&Launch { bits: None, ..ok.clone() }), Ok("590.48.01".into()));
        assert_eq!(decide(&Launch { wanted: false, ..ok.clone() }), Err(Why::NotWanted));
        assert_eq!(decide(&Launch { bits: Some(32), ..ok.clone() }), Err(Why::Bits32));
        assert_eq!(decide(&Launch { gamescope: true, ..ok.clone() }), Err(Why::Gamescope));
        assert_eq!(decide(&Launch { wined3d: true, ..ok.clone() }), Err(Why::Wined3d));
        assert_eq!(decide(&Launch { native_fps_limit: true, ..ok.clone() }), Err(Why::ExternalLimiter));
        assert_eq!(decide(&Launch { lsfg: true, ..ok.clone() }), Err(Why::Lsfg));
        assert_eq!(decide(&Launch { failed_before: true, ..ok.clone() }), Err(Why::FailedBefore));
        assert_eq!(decide(&Launch { player: Some(true), ..ok.clone() }), Err(Why::Player));
        assert_eq!(decide(&Launch { pc: Some(Err(Why::Card)), ..ok.clone() }), Err(Why::Card));
        assert_eq!(planned(&Err(Why::Card)).as_deref(), Some("smooth-motion-off:card"));
        assert_eq!(planned(&Err(Why::NotWanted)), None);
        assert_eq!(planned(&Err(Why::FailedBefore)).as_deref(), Some("smooth-motion-off:failed"));
    }

    #[test]
    fn layer_library_read_from_the_manifest() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("nvidia_layers.json"),
            r#"{"file_format_version":"1.0.1","layers":[
                {"name":"VK_LAYER_NV_optimus","library_path":"libGLX_nvidia.so.0"},
                {"name":"VK_LAYER_NV_present","library_path":"libnvidia-present.so.590.48.01"}]}"#,
        )
        .unwrap();
        let dirs = vec![dir.path().to_path_buf(), PathBuf::from("/nulle/part")];
        assert_eq!(layer_library(&dirs, LAYER).as_deref(), Some("libnvidia-present.so.590.48.01"));
        assert_eq!(layer_library(&dirs, "VK_LAYER_NV_optimus").as_deref(), Some("libGLX_nvidia.so.0"));
        assert!(!telling_library("libGLX_nvidia.so.0"));
        assert!(telling_library("libnvidia-present.so.590.48.01"));
        assert_eq!(layer_library(&dirs, "VK_LAYER_absent"), None);
    }

    #[test]
    fn bits_of_windows_and_linux_games() {
        let dir = tempfile::tempdir().unwrap();
        let pe = |machine: u16| {
            let mut bytes = vec![0u8; 0x80];
            bytes[..2].copy_from_slice(b"MZ");
            bytes[0x3C] = 0x40;
            bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
            bytes[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
            bytes
        };
        let game64 = dir.path().join("Game.exe");
        let game32 = dir.path().join("Old.exe");
        fs::write(&game64, pe(0x8664)).unwrap();
        fs::write(&game32, pe(0x014C)).unwrap();
        assert_eq!(binary_bits(&game64), Some(64));
        assert_eq!(binary_bits(&game32), Some(32));
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 2;
        let native = dir.path().join("game.x86_64");
        fs::write(&native, &elf).unwrap();
        assert_eq!(binary_bits(&native), Some(64));
        let script = dir.path().join("start.sh");
        fs::write(&script, "#!/bin/sh\nexec ./game\n".repeat(8)).unwrap();
        assert_eq!(binary_bits(&script), None);

        let proton = vec![
            "/steam/ubuntu12_32/reaper".to_string(),
            "/steam/steamapps/common/Proton 10.0/proton".to_string(),
            "waitforexitandrun".to_string(),
            game32.display().to_string(),
        ];
        assert_eq!(game_binary(&proton, true), Some(game32.clone()));
        let linux = vec![native.display().to_string(), "-windowed".to_string()];
        assert_eq!(game_binary(&linux, false), Some(native));
    }

    #[test]
    fn lsfg_targets_the_game() {
        let dir = tempfile::tempdir().unwrap();
        let exe = Path::new("/games/PioneerGame.exe");
        assert!(!lsfg_targets(dir.path(), |_| None, Some(exe)));
        assert!(lsfg_targets(dir.path(), |n| (n == "LSFG_PROCESS").then(|| "pioneer".into()), None));
        fs::create_dir_all(dir.path().join("lsfg-vk")).unwrap();
        fs::write(
            dir.path().join("lsfg-vk/conf.toml"),
            "version = 1\n[[game]]\nexe = \"pioneergame.exe\"\nmultiplier = 2\n",
        )
        .unwrap();
        assert!(lsfg_targets(dir.path(), |_| None, Some(exe)));
        assert!(!lsfg_targets(dir.path(), |_| None, Some(Path::new("/games/Other.exe"))));
    }

    #[test]
    fn seen_in_the_game_and_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let process = dir.path().join("1234");
        fs::create_dir_all(&process).unwrap();
        fs::write(
            process.join("environ"),
            b"HOME=/home/a\0SteamAppId=1808500\0LAST1_FRAMEGEN=smooth-motion@590.48.01\0NVPRESENT_ENABLE_SMOOTH_MOTION=1\0",
        )
        .unwrap();
        let libs = vec![(SMOOTH_MOTION.to_string(), "libnvidia-present.so.590.48.01".to_string())];
        fs::write(process.join("maps"), "7f00-7f10 r-xp 00000000 00:1f 42 /usr/lib/libvulkan.so.1\n").unwrap();
        let mut context = GameContext::default();
        observe(&mut context, &process, &libs);
        assert_eq!(context.steam_app_id, Some(1808500));
        assert_eq!(context.frame_generation_loaded, Some(vec![]));
        assert!(summary(&context).unwrap().0.contains("n'a pas agi"));

        // not loaded, same driver: set aside. other driver: try again
        let logs = dir.path().join("logs");
        fs::create_dir_all(&logs).unwrap();
        game_context::save(&logs.join("PioneerGame.exe_2026-12-01_20-00-00.csv"), &context);
        assert!(failed_before(&logs, Some(1808500), None, "590.48.01"));
        assert!(!failed_before(&logs, Some(1808500), None, "595.84"));
        assert!(!failed_before(&logs, Some(730), None, "590.48.01"));
        assert!(failed_before(&logs, None, Some("PioneerGame.exe"), "590.48.01"));

        // loaded on the next run: active, not set aside anymore
        fs::write(
            process.join("maps"),
            "7f00-7f10 r-xp 00000000 00:1f 43 /run/host/usr/lib/libnvidia-present.so.590.48.01\n",
        )
        .unwrap();
        let mut context = GameContext::default();
        observe(&mut context, &process, &libs);
        assert_eq!(context.frame_generation_loaded, Some(vec![SMOOTH_MOTION.to_string()]));
        assert!(summary(&context).unwrap().0.starts_with("Smooth Motion actif"));
        game_context::save(&logs.join("PioneerGame.exe_2026-12-02_20-00-00.csv"), &context);
        assert!(!failed_before(&logs, Some(1808500), None, "590.48.01"));

        // can't spot the library: nothing to conclude
        let mut context = GameContext::default();
        observe(&mut context, &process, &[]);
        assert_eq!(context.frame_generation_loaded, None);
        assert_eq!(summary(&context), None);
    }

    #[test]
    fn set_aside_reason_in_the_report() {
        let context =
            GameContext { frame_generation_planned: Some("smooth-motion-off:32-bit".into()), ..Default::default() };
        assert_eq!(summary(&context).unwrap().0, "Smooth Motion laissé de côté : jeu 32 bits");
    }
}
