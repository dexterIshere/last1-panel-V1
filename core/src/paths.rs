//! Where Last1 Panel keeps its files (XDG spec).

use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(value) if Path::new(&value).is_absolute() => PathBuf::from(value),
        _ => home().join(fallback),
    }
}

pub fn home_dir() -> PathBuf {
    home()
}

/// ~/.local/share: app data (Vulkan layers, logs).
pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

/// ~/.config/last1-panel: settings.
pub fn config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("last1-panel")
}

/// ~/.config: other apps' configs (Hyprland...).
pub fn user_config_dir() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

/// ~/.cache/last1-panel: stuff we can rebuild anytime (game color LUTs).
pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("last1-panel")
}

/// CPU power limits from before the game (power_limit.rs).
pub fn power_limit_file() -> PathBuf {
    cache_dir().join("power-limit.txt")
}

/// Background apps' CPU weight from before the game (system/background_cpu.rs).
pub fn background_cpu_file() -> PathBuf {
    cache_dir().join("background-cpu.txt")
}

/// Razer controller mode from before the game (system/razer.rs).
pub fn razer_mode_file() -> PathBuf {
    cache_dir().join("razer-mode.txt")
}

/// PCIe link seen during the last game (cli.rs, watch_pcie_link): "slot width" per card.
pub fn pcie_in_game_file() -> PathBuf {
    cache_dir().join("pcie-in-game.txt")
}

/// Last game we launched (cli.rs, log_launch): its SteamAppId, env and command.
pub fn last_launch_file() -> PathBuf {
    cache_dir().join("last-launch.txt")
}

/// ~/.local/share/last1-panel/parties: MangoHud logs (one CSV per game session),
/// read by the perf check. go-to-linux points MangoHud here, otherwise set its `output_folder` to it.
pub fn game_logs_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("last1-panel/parties")
}

/// ~/.local/share/last1-panel/mesures.json: sessions per game since the last
/// measured one, MangoHud only logs one in five (games/measure.rs).
pub fn measure_turns_file() -> PathBuf {
    data_home().join("last1-panel/mesures.json")
}

/// Game color Vulkan layer (our bundled vkBasalt): package manifest, or the one the AppImage drops.
pub const COLOR_LAYER: &str = "last1-panel-color.json";
/// Frame gen Vulkan layer (framegen/, based on afmf-linux). Explicit layer turned on with
/// `VK_LOADER_LAYERS_ENABLE` so it sits below the implicit ones (MangoHud, vkBasalt, Steam overlay).
pub const FRAMEGEN_LAYER: &str = "last1-panel-framegen.json";
/// Layer name (manifest).
pub const FRAMEGEN_LAYER_NAME: &str = "VK_LAYER_LAST1_framegen";

pub fn color_layer_installed() -> bool {
    Path::new("/usr/share/vulkan/implicit_layer.d").join(COLOR_LAYER).is_file()
        || xdg("XDG_DATA_HOME", ".local/share").join("vulkan/implicit_layer.d").join(COLOR_LAYER).is_file()
}

/// ~/.local/share/icc: usual spot for the user's ICC profiles (what Plasma settings use).
pub fn icc_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("icc")
}

/// Game launcher + service binary from the Arch package.
pub const SYSTEM_CLI: &str = "/usr/bin/last1-panel-cli";

/// ~/.local/lib/last1-panel: cli and nvibrant, dropped by the AppImage on first run
/// (`src-tauri/src/install.rs`).
pub fn user_lib_dir() -> PathBuf {
    home().join(".local/lib/last1-panel")
}

/// The cli: the package one if it's there, else the AppImage one.
pub fn cli() -> PathBuf {
    if Path::new(SYSTEM_CLI).is_file() { PathBuf::from(SYSTEM_CLI) } else { user_lib_dir().join("last1-panel-cli") }
}

/// Last1 Panel from the Arch package (go-to-linux keeps it updated).
pub const SYSTEM_APP: &str = "/usr/bin/last1-panel";

/// ~/.local/bin/last1-panel: the per-user AppImage install.
pub fn user_appimage() -> PathBuf {
    home().join(".local/bin/last1-panel")
}
