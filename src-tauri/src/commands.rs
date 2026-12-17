//! Commands called by the UI (src/lib/api/ipc.ts). Each one runs off the window
//! thread so a slow tool never freezes the UI.
//! Errors are sentences in the chosen language, shown as is.

use last1_panel_core::color::curve::ColorAdjust;
use last1_panel_core::display::Features;
use last1_panel_core::display::model::{Output, OutputChange};
use last1_panel_core::error::CoreError;
use last1_panel_core::exec::{Exec, SystemExec, which};
use last1_panel_core::games::profile::GameProfile;
use last1_panel_core::games::steam::{self, Game};
use last1_panel_core::i18n::{self, t};
use last1_panel_core::panel::{ColorState, Panel};
use last1_panel_core::settings::{ColorProfile, GamesSettings, Settings};
use last1_panel_core::system::desktop::Desktop;
use last1_panel_core::system::diagnostic::{Fix, Report};
use last1_panel_core::system::gpu::{Gpu, Vendor};
use last1_panel_core::system::repair;
use last1_panel_core::system::sharing;
use last1_panel_core::tuning::lact::{self, ClockRanges, Device, Lact, OffsetRange, Stats, Tuning};
use last1_panel_core::update;
use serde::Serialize;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

type Result<T> = std::result::Result<T, String>;

/// Runs `work` off the window thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::result::Result<T, CoreError> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tools {
    nvibrant: bool,
    lact: bool,
    lact_running: bool,
    /// LACT can be installed by the button (pacman: Arch, CachyOS).
    pacman: bool,
    mangohud: bool,
    dlss_swapper: bool,
    steam: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    version: String,
    lang: &'static str,
    desktop: Desktop,
    features: Option<Features>,
    gpus: Vec<Gpu>,
    tools: Tools,
}

#[tauri::command]
pub async fn system_info(panel: State<'_, Arc<Panel>>) -> Result<SystemInfo> {
    let panel = panel.inner().clone();
    blocking(move || {
        Ok(SystemInfo {
            version: last1_panel_core::update::installed_version(panel.exec.as_ref())
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
            lang: if i18n::is_english() { "en" } else { "fr" },
            desktop: panel.desktop,
            features: panel.features(),
            gpus: panel.gpus(),
            tools: Tools {
                nvibrant: panel.gpus().iter().any(|g| {
                    last1_panel_core::color::vibrance::program(panel.exec.as_ref(), g.driver_version.as_deref())
                        .is_some()
                }),
                lact: which("lact").is_some(),
                lact_running: lact::find_socket().is_some(),
                pacman: which("pacman").is_some(),
                mangohud: which("mangohud").is_some(),
                dlss_swapper: which("dlss-swapper").is_some(),
                steam: steam::find_root(&last1_panel_core::paths::home_dir()).is_some(),
            },
        })
    })
    .await
}

#[tauri::command]
pub fn set_language(lang: String) {
    i18n::set_english(lang == "en");
}

#[tauri::command]
pub async fn outputs(panel: State<'_, Arc<Panel>>) -> Result<Vec<Output>> {
    let panel = panel.inner().clone();
    blocking(move || panel.outputs()).await
}

#[tauri::command]
pub async fn apply_outputs(panel: State<'_, Arc<Panel>>, changes: Vec<OutputChange>) -> Result<Vec<Output>> {
    let panel = panel.inner().clone();
    blocking(move || {
        panel.apply_outputs(&changes)?;
        // the compositor applies outputs right after it replies
        std::thread::sleep(Duration::from_millis(400));
        panel.outputs()
    })
    .await
}

#[tauri::command]
pub async fn color_state(panel: State<'_, Arc<Panel>>, output: String) -> Result<ColorState> {
    let panel = panel.inner().clone();
    blocking(move || panel.color_state(&output)).await
}

#[tauri::command]
pub async fn set_color(panel: State<'_, Arc<Panel>>, output: String, adjust: ColorAdjust) -> Result<()> {
    let panel = panel.inner().clone();
    blocking(move || panel.set_color(&output, &adjust)).await
}

#[tauri::command]
pub async fn set_vibrance(panel: State<'_, Arc<Panel>>, output: String, percent: f64) -> Result<()> {
    let panel = panel.inner().clone();
    blocking(move || panel.set_vibrance(&output, percent)).await
}

#[tauri::command]
pub async fn gpu_devices() -> Result<Vec<Device>> {
    blocking(|| Lact::connect()?.devices()).await
}

#[tauri::command]
pub async fn gpu_stats(id: String) -> Result<Stats> {
    blocking(move || Lact::connect()?.stats(&id)).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuTuning {
    tuning: Tuning,
    gpu_offset: Option<OffsetRange>,
    mem_offset: Option<OffsetRange>,
    stats: Stats,
}

#[tauri::command]
pub async fn gpu_tuning(id: String) -> Result<GpuTuning> {
    blocking(move || {
        let lact = Lact::connect()?;
        let ClockRanges { gpu_offset, mem_offset } = lact.clock_ranges(&id).unwrap_or_default();
        Ok(GpuTuning {
            tuning: lact::tuning_from_config(&lact.config(&id)?),
            gpu_offset,
            mem_offset,
            stats: lact.stats(&id)?,
        })
    })
    .await
}

#[tauri::command]
pub async fn gpu_try(panel: State<'_, Arc<Panel>>, id: String, tuning: Tuning) -> Result<u64> {
    let panel = panel.inner().clone();
    blocking(move || {
        let lact = Lact::connect()?;
        let slot = id.rsplit('-').next().unwrap_or_default().to_string();
        let nvidia = panel.gpus().iter().any(|g| g.pci_slot.eq_ignore_ascii_case(&slot) && g.vendor == Vendor::Nvidia);
        let config = lact::apply_tuning(&lact.config(&id)?, &tuning, nvidia);
        lact.try_config(&id, &config)
    })
    .await
}

#[tauri::command]
pub async fn gpu_confirm(keep: bool) -> Result<()> {
    blocking(move || Lact::connect()?.confirm(keep)).await
}

/// Newer version published on last1.fun, for Last1 Panel installed by the AppImage
/// or by go-to-linux (a plain package updates through pacman).
#[tauri::command]
pub async fn update_available() -> Result<Option<String>> {
    blocking(|| {
        if !update::enabled() && !update::by_go_to_linux() {
            return Ok(None);
        }

        let exec = SystemExec { timeout: Duration::from_secs(90), ..SystemExec::default() };
        Ok(update::check(&exec, update::now())?.map(|release| release.version))
    })
    .await
}

/// Installs the newer version, restarts the session service, then reopens
/// Last1 Panel on the new version.
#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<()> {
    blocking(|| {
        let exec = SystemExec { timeout: Duration::from_secs(90), ..SystemExec::default() };
        let program = if update::by_go_to_linux() {
            // go-to-linux waits for a running check to finish (15 min max)
            let exec = SystemExec { timeout: Duration::from_secs(3600), ..SystemExec::default() };
            update::update_by_go_to_linux(&exec)?;
            crate::restart_service();
            std::path::PathBuf::from(last1_panel_core::paths::SYSTEM_APP)
        } else {
            if let Some(release) = update::check(&exec, update::now())? {
                update::install(&release)?;
                crate::restart_service();
            }
            last1_panel_core::paths::user_appimage()
        };

        // new window once this one is closed (only one at a time)
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", "sleep 1; exec \"$0\""]).arg(program);
        last1_panel_core::exec::without_appimage_env(&mut command);
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command.stdin(std::process::Stdio::null()).spawn()?;
        Ok(())
    })
    .await?;
    app.exit(0);
    Ok(())
}

/// Performance report sharing (system/sharing.rs). Asked once per player, except
/// testers and admins (they send reports without asking). On a go-to-linux PC,
/// go-to-linux does the sending based on this answer (`shareReports` in
/// ~/.config/last1-panel/settings.json).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sharing {
    asked: bool,
    enabled: bool,
    go_to_linux: bool,
    tester: bool,
}

#[tauri::command]
pub async fn sharing() -> Result<Sharing> {
    blocking(|| {
        let choice = Settings::load().share_reports;
        Ok(Sharing {
            asked: choice.is_some(),
            enabled: choice == Some(true),
            go_to_linux: Path::new("/var/lib/gtl").is_dir(),
            tester: last1_panel_core::games::framegen::tester(
                Path::new("/var/lib/gtl"),
                &last1_panel_core::paths::config_dir(),
            ),
        })
    })
    .await
}

/// Sharing turned on or off. Off: last1.fun deletes this PC's reports (in the
/// background, it's still turned off without internet), and the next "yes"
/// sends a report right away instead of waiting a day.
#[tauri::command]
pub async fn set_sharing(enabled: bool) -> Result<()> {
    blocking(move || {
        let was = Settings::update(&Settings::path(), |s| s.share_reports.replace(enabled))?;
        if !enabled && was == Some(true) && !Path::new("/var/lib/gtl").is_dir() {
            let _ = std::fs::remove_file(last1_panel_core::paths::cache_dir().join("sharing.json"));
            std::thread::spawn(|| {
                let exec = SystemExec { timeout: Duration::from_secs(60), ..SystemExec::default() };
                if !sharing::withdraw(&exec, &sharing::this_pc()) {
                    eprintln!("Last1 Panel: reports not deleted on last1.fun yet");
                }
            });
        }
        Ok(())
    })
    .await
}

/// Shaders Steam is compiling right now and how far along it is (banner on every page).
#[tauri::command]
pub async fn shader_precache() -> Result<Option<last1_panel_core::games::shaders::Precache>> {
    blocking(|| {
        let steam = last1_panel_core::games::steam::find_root(&last1_panel_core::paths::home_dir());
        Ok(last1_panel_core::games::shaders::running(Path::new("/proc"), steam.as_deref()))
    })
    .await
}

/// Quits Last1 Panel for good: tray icon (session service) then the window.
/// Everything's back on next login.
#[tauri::command]
pub async fn quit(app: tauri::AppHandle) -> Result<()> {
    blocking(|| {
        crate::stop_service();
        Ok(())
    })
    .await?;
    app.exit(0);
    Ok(())
}

/// Installs LACT if missing (pacman, with a full upgrade if the package list is
/// too old), then enables and starts its service. pkexec asks for the password.
const INSTALL_LACT: &str = "pacman -S --needed --noconfirm lact || pacman -Syu --needed --noconfirm lact";

#[tauri::command]
pub async fn enable_lact() -> Result<()> {
    blocking(|| {
        let enable = "systemctl enable --now lactd.service";
        let script =
            if which("lact").is_some() { enable.to_string() } else { format!("{{ {INSTALL_LACT}; }} && {enable}") };
        let exec = SystemExec { timeout: Duration::from_secs(1800), ..SystemExec::default() };
        exec.run_ok(
            "pkexec",
            &["/bin/sh".into(), "-c".into(), last1_panel_core::system::system_update::guarded(&script)],
        )?;

        // the socket shows up a moment after the service starts
        for _ in 0..30 {
            if lact::find_socket().is_some() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(CoreError::message(t("Le service LACT ne répond pas.", "The LACT service does not answer.")))
    })
    .await
}

/// Release notes for the installed version, not dismissed yet.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsView {
    version: String,
    notes: Vec<String>,
}

#[tauri::command]
pub async fn news() -> Result<Option<NewsView>> {
    blocking(|| {
        Ok(last1_panel_core::release_notes::pending(&last1_panel_core::paths::cache_dir())
            .map(|news| NewsView { version: news.version, notes: news.notes.iter().map(|note| note.text()).collect() }))
    })
    .await
}

#[tauri::command]
pub async fn dismiss_news() -> Result<()> {
    blocking(|| {
        last1_panel_core::release_notes::dismiss(&last1_panel_core::paths::cache_dir());
        Ok(())
    })
    .await
}

/// Clips page: gpu-screen-recorder, F8 and F9 keys, saved videos.
#[tauri::command]
pub async fn clips_state() -> Result<last1_panel_core::clips::ClipsState> {
    blocking(|| {
        let enabled = Settings::load().clips != Some(false);
        Ok(last1_panel_core::clips::state(
            &last1_panel_core::paths::home_dir(),
            last1_panel_core::system::desktop::Desktop::detect(),
            enabled,
        ))
    })
    .await
}

/// Clips during games, on or off.
#[tauri::command]
pub async fn set_clips(enabled: bool) -> Result<()> {
    blocking(move || Settings::update(&Settings::path(), |s| s.clips = Some(enabled))).await
}

/// Installs gpu-screen-recorder (pacman). F8 and F9 are desktop shortcuts the
/// session service sets up once it's there (clip_keys.rs). The keyboard rule
/// older versions dropped goes away with it.
#[tauri::command]
pub async fn install_clips() -> Result<()> {
    blocking(|| {
        if which("pacman").is_none() {
            return Err(CoreError::message(t(
                "Installez gpu-screen-recorder avec le gestionnaire de paquets du système, puis rouvrez cette page.",
                "Install gpu-screen-recorder with the system's package manager, then reopen this page.",
            )));
        }

        // the install last: its result is the script's
        let script = format!(
            "{}\ncommand -v gpu-screen-recorder >/dev/null || pacman -S --needed --noconfirm gpu-screen-recorder || pacman -Syu --needed --noconfirm gpu-screen-recorder",
            last1_panel_core::clips::drop_old_rule_script("/etc", "/dev")
        );
        let exec = SystemExec { timeout: Duration::from_secs(1800), ..SystemExec::default() };
        exec.run_ok("pkexec", &["/bin/sh".into(), "-c".into(), last1_panel_core::system::system_update::guarded(&script)])?;
        Ok(())
    })
    .await
}

/// Opens Vice, detached from the window and without the AppImage env.
#[tauri::command]
pub async fn open_vice() -> Result<()> {
    blocking(|| {
        let mut command = if which("vice-app").is_some() {
            std::process::Command::new("vice-app")
        } else {
            let mut launch = std::process::Command::new("gtk-launch");
            launch.arg("vice");
            launch
        };
        command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        last1_panel_core::exec::without_appimage_env(&mut command);
        command.spawn().map(|_| ()).map_err(|e| CoreError::message(e.to_string()))
    })
    .await
}

/// Opens a video or the clips folder with the desktop's default app.
#[tauri::command]
pub async fn open_clip(path: String) -> Result<()> {
    blocking(move || {
        let folder = last1_panel_core::clips::dir(&last1_panel_core::paths::home_dir());
        let _ = std::fs::create_dir_all(&folder);
        // resolved first: `..` or a link can't lead out of the folder
        let Some(path) = last1_panel_core::clips::inside(&folder, Path::new(&path)) else {
            return Err(CoreError::message(t("Fichier hors du dossier des clips.", "File outside the clips folder.")));
        };
        let mut command = std::process::Command::new("xdg-open");
        command.arg(&path).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
        last1_panel_core::exec::without_appimage_env(&mut command);
        command.spawn().map(|_| ()).map_err(|e| CoreError::message(e.to_string()))
    })
    .await
}

#[tauri::command]
pub async fn delete_clip(path: String) -> Result<()> {
    blocking(move || {
        let folder = last1_panel_core::clips::dir(&last1_panel_core::paths::home_dir());
        let path = Path::new(&path);
        if path.parent() != Some(folder.as_path()) {
            return Err(CoreError::message(t("Fichier hors du dossier des clips.", "File outside the clips folder.")));
        }
        std::fs::remove_file(path).map_err(|e| CoreError::message(e.to_string()))
    })
    .await
}

/// Mouse page: desktop pointer and configurable mice (libratbag).
#[tauri::command]
pub async fn mouse_state(panel: State<'_, Arc<Panel>>) -> Result<last1_panel_core::panel::MouseState> {
    let panel = panel.inner().clone();
    blocking(move || Ok(panel.mouse_state())).await
}

#[tauri::command]
pub async fn set_pointer(panel: State<'_, Arc<Panel>>, acceleration: bool, speed: f64) -> Result<()> {
    let panel = panel.inner().clone();
    blocking(move || panel.set_pointer(acceleration, speed)).await
}

/// DPI stages, active stage and polling rate, written to the mouse.
#[tauri::command]
pub async fn set_mouse_hardware(
    panel: State<'_, Arc<Panel>>,
    id: String,
    dpis: Vec<u32>,
    active: usize,
    rate: Option<u32>,
) -> Result<()> {
    let panel = panel.inner().clone();
    blocking(move || panel.set_mouse_hardware(&id, &dpis, active, rate)).await
}

/// Installs libratbag (ratbagd, started on demand by D-Bus). pkexec asks for the password.
#[tauri::command]
pub async fn install_ratbag() -> Result<()> {
    blocking(|| {
        if which("pacman").is_none() {
            return Err(CoreError::message(t(
                "Installez libratbag avec le gestionnaire de paquets du système, puis rouvrez cette page.",
                "Install libratbag with the system's package manager, then reopen this page.",
            )));
        }

        let exec = SystemExec { timeout: Duration::from_secs(1800), ..SystemExec::default() };
        let script = "pacman -S --needed --noconfirm libratbag || pacman -Syu --needed --noconfirm libratbag";
        exec.run_ok(
            "pkexec",
            &["/bin/sh".into(), "-c".into(), last1_panel_core::system::system_update::guarded(script)],
        )?;
        Ok(())
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GamesInfo {
    steam: bool,
    steam_running: bool,
    games: Vec<Game>,
    settings: GamesSettings,
    launch_option: String,
    color_profiles: Vec<ColorProfile>,
    /// Vulkan layer for game colors is installed (vkBasalt shipped with Last1 Panel).
    color_layer: bool,
    /// Last1 Panel frame gen, tester PCs only.
    frame_gen: Option<FrameGenInfo>,
    /// Smooth Motion works on this PC (RTX 40 or newer, driver and its layer).
    /// Not offered otherwise.
    smooth_motion: bool,
}

/// Frame gen being tested: layer installed, last session of each game.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameGenInfo {
    installed: bool,
    /// lsfg-vk (Lossless Scaling) installed, so ours doesn't apply.
    lsfg: bool,
    last_games: Vec<last1_panel_core::games::framegen::LastGame>,
}

fn frame_gen_info() -> Option<FrameGenInfo> {
    use last1_panel_core::games::framegen;
    let data = last1_panel_core::paths::data_home();
    framegen::tester(Path::new("/var/lib/gtl"), &last1_panel_core::paths::config_dir()).then(|| FrameGenInfo {
        installed: framegen::installed(&data),
        lsfg: framegen::lsfg_installed(&data),
        last_games: framegen::last_games(&framegen::log_dir(&data)),
    })
}

fn smooth_motion_possible() -> bool {
    use last1_panel_core::games::smooth_motion;
    let gpus = last1_panel_core::system::gpu::detect(&last1_panel_core::system::gpu::SysPaths::default());
    let dirs = smooth_motion::implicit_layer_dirs(&last1_panel_core::paths::data_home());
    let layer = smooth_motion::layer_library(&dirs, smooth_motion::LAYER).is_some();
    smooth_motion::pc_supports(last1_panel_core::system::gpu::games_gpu(&gpus), layer).is_ok()
}

#[tauri::command]
pub async fn games() -> Result<GamesInfo> {
    blocking(|| {
        let root = steam::find_root(&last1_panel_core::paths::home_dir());
        let settings = Settings::load();
        Ok(GamesInfo {
            steam: root.is_some(),
            steam_running: steam::is_running(Path::new("/proc")),
            games: root.as_deref().map(steam::installed_games).unwrap_or_default(),
            settings: settings.games,
            launch_option: format!("{} %command%", steam::wrapper()),
            color_profiles: settings.color_profiles,
            color_layer: last1_panel_core::paths::color_layer_installed(),
            frame_gen: frame_gen_info(),
            smooth_motion: smooth_motion_possible(),
        })
    })
    .await
}

#[tauri::command]
pub async fn save_game_settings(panel: State<'_, Arc<Panel>>, settings: GamesSettings) -> Result<()> {
    let panel = panel.inner().clone();
    blocking(move || panel.save_games(settings)).await
}

/// Color profiles, and the tray icon that puts them on screen.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorProfiles {
    profiles: Vec<ColorProfile>,
    tray: bool,
}

#[tauri::command]
pub async fn color_profiles() -> Result<ColorProfiles> {
    blocking(|| {
        let settings = Settings::load();
        Ok(ColorProfiles { profiles: settings.color_profiles, tray: settings.tray })
    })
    .await
}

/// Puts a profile's colors on screen (no `id` means defaults).
#[tauri::command]
pub async fn apply_color_profile(panel: State<'_, Arc<Panel>>, output: String, id: Option<String>) -> Result<()> {
    let panel = panel.inner().clone();
    blocking(move || {
        let (color, vibrance) = match id {
            None => (ColorAdjust::default(), 50.0),
            Some(id) => {
                let profile = panel
                    .settings()
                    .color_profile(&id)
                    .cloned()
                    .ok_or_else(|| CoreError::message(t("Profil introuvable.", "Profile not found.")))?;
                (profile.color, profile.vibrance)
            }
        };
        panel.apply_colors(&output, &color, vibrance)
    })
    .await
}

/// In-game performance check.
#[tauri::command]
pub async fn performance_report(panel: State<'_, Arc<Panel>>) -> Result<Report> {
    let panel = panel.inner().clone();
    blocking(move || Ok(panel.performance_report())).await
}

/// Fixes from the diagnostic, one or all of them ("Fix everything"). System ones
/// go through a single root script (password asked once), then Last1 Panel
/// settings, then games (Steam closed while writing). Returns what's left for
/// the player to do (log back in, etc).
#[tauri::command]
pub async fn performance_fix(panel: State<'_, Arc<Panel>>, fixes: Vec<Fix>) -> Result<Vec<String>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// One fix at a time: a system update takes a while and the window can get
    /// reloaded meanwhile.
    static FIXING: AtomicBool = AtomicBool::new(false);
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            FIXING.store(false, Ordering::SeqCst);
        }
    }
    if FIXING.swap(true, Ordering::SeqCst) {
        return Err(CoreError::message(t(
            "Une correction est déjà en cours : elle continue, rien n'a été relancé.",
            "A fix is already running: it carries on, nothing was started again.",
        ))
        .to_string());
    }

    let running = Running;
    let panel = panel.inner().clone();
    blocking(move || {
        let _running = running;
        use last1_panel_core::display::hypr_migrate;
        use last1_panel_core::system::update_check::{self, Verdict};
        let home = last1_panel_core::paths::home_dir();
        let unsure = |reasons: Vec<String>| {
            CoreError::message(t(
                &format!("Rien n'a changé : {}", reasons.iter().take(5).cloned().collect::<Vec<_>>().join(" ; ")),
                &format!("Nothing changed: {}", reasons.iter().take(5).cloned().collect::<Vec<_>>().join("; ")),
            ))
        };

        // system update: dry run on this PC first (desktop packages, player's
        // config). Config moves to Lua first if the next Hyprland only reads that
        let mut converted = None;
        if fixes.contains(&Fix::SystemUpdate) {
            let exec = SystemExec { timeout: Duration::from_secs(600), ..SystemExec::default() };
            let check = update_check::check_now(&exec);
            match check.verdict {
                Verdict::Blocked { reasons } => return Err(unsure(reasons)),
                Verdict::NeedsConversion if hypr_migrate::needed(&home.join(".config/hypr")) => {
                    let root = update_check::work_dir().join("root");
                    converted = Some(hypr_migrate::migrate(&exec, &home, Some(&root)).map_err(unsure)?);
                }
                _ => {}
            }
        }

        // update didn't happen: undo the conversion only the next Hyprland reads
        let undo = |converted: &Option<hypr_migrate::Done>| {
            if let Some(done) = converted.as_ref().filter(|d| !d.read_by_installed) {
                hypr_migrate::rollback(done);
            }
        };

        if fixes.contains(&Fix::HyprlandLua) {
            let exec = SystemExec { timeout: Duration::from_secs(120), ..SystemExec::default() };
            hypr_migrate::migrate(&exec, &home, None).map_err(unsure)?;
            // reload Hyprland's config (it does it by itself if it watches the file)
            let _ = exec.run("hyprctl", &["reload".into()]);
        }

        let power_profiles = which("powerprofilesctl").is_some();
        let vulkan = last1_panel_core::system::packages::vulkan_packages(&panel.gpus());
        let script =
            repair::root_script(&fixes, Path::new("/etc"), power_profiles, which("pacman").is_some(), &vulkan)?;
        if let Some(script) = script {
            // a system update can take a long time
            let exec = SystemExec { timeout: Duration::from_secs(3 * 3600), ..SystemExec::default() };
            let output = exec.run("pkexec", &["/bin/sh".into(), "-c".into(), script]);
            if output.as_ref().map_or(true, |o| repair::refused(o.status) || !o.success()) {
                undo(&converted);
            }
            let output = output?;
            if repair::refused(output.status) {
                return Err(CoreError::message(if output.stderr.contains("authentication agent") {
                    t(
                        "Ce bureau n'a pas de fenêtre de mot de passe (agent polkit, hyprpolkitagent sous Hyprland) : rien n'a changé.",
                        "This desktop has no password window (polkit agent, hyprpolkitagent on Hyprland): nothing changed.",
                    )
                } else {
                    t("Mot de passe non donné : rien n'a changé.", "No password given: nothing changed.")
                }));
            }
            if !output.success() && output.stderr.contains("unable to lock database") {
                return Err(CoreError::message(t(
                    "Une autre installation de paquets n'a pas fini : rien n'a changé. Réessayez dans quelques minutes.",
                    "Another package install hasn't finished: nothing changed. Try again in a few minutes.",
                )));
            }
            if !output.success() {
                return Err(CoreError::ToolFailed {
                    program: "pkexec".into(),
                    detail: output.stderr.trim().to_string(),
                });
            }
        }

        if fixes.contains(&Fix::GpuPowerMax) {
            gpu_power_max(&panel)?;
        }
        if fixes.contains(&Fix::Performance) && power_profiles {
            SystemExec::default().run_ok("powerprofilesctl", &["set".into(), "performance".into()])?;
        }
        if fixes.contains(&Fix::GameTextures) {
            panel.lower_game_textures()?;
        }
        if fixes.contains(&Fix::LowLatency) {
            panel.reset_low_latency()?;
        }
        if fixes.contains(&Fix::WrapGames) {
            let root = steam::find_root(&last1_panel_core::paths::home_dir())
                .ok_or_else(|| CoreError::message(t("Steam n'est pas installé.", "Steam is not installed.")))?;
            let ids: Vec<u32> = steam::installed_games(&root).iter().map(|game| game.app_id).collect();
            set_wrapped_closing_steam(&ids, true)?;
        }

        // last: logind reboots the PC for the active session, no password
        if fixes.contains(&Fix::Restart) {
            SystemExec::default().run_ok("systemctl", &["reboot".into()])?;
        }

        let mut notices = Vec::new();
        if fixes.contains(&Fix::SystemUpdate) || fixes.contains(&Fix::VulkanDriver) {
            // package lists changed, make the diagnostic read pacman again
            let _ = std::fs::remove_file(last1_panel_core::paths::cache_dir().join("updates.txt"));
        }
        if fixes.contains(&Fix::HyprlandLua) {
            notices.push(t(
                "Configuration reprise en Lua : raccourcis, clavier, barre et applications de démarrage reviennent. L'ancienne est gardée à côté (hyprland.conf, *.last1-panel.bak).",
                "Configuration carried over to Lua: shortcuts, keyboard, bar and startup apps are back. The old one is kept alongside (hyprland.conf, *.last1-panel.bak).",
            ));
        }
        if fixes.contains(&Fix::SystemUpdate) {
            notices.push(t(
                "Système à jour : un redémarrage met en service le nouveau pilote et le nouveau noyau.",
                "System up to date: a restart puts the new driver and kernel into service.",
            ));
        }
        if fixes.contains(&Fix::Zram) {
            notices.push(t(
                "Mémoire compressée activée : les programmes en arrière-plan restent en mémoire, même après un redémarrage.",
                "Compressed memory on: background programs stay in memory, even after a restart.",
            ));
        }
        if fixes.contains(&Fix::RazerCooling) {
            notices.push(t(
                "Ventilateurs du Razer à fond pendant les jeux, dès la prochaine partie, chargeur branché.",
                "Razer fans at full speed during games, from the next game, charger plugged in.",
            ));
        }
        if fixes.contains(&Fix::GpuPowerMax) {
            notices.push(t(
                "Carte graphique à sa puissance maximale, gardée à chaque démarrage (page Carte graphique pour la changer).",
                "Graphics card at its maximum power, kept at every boot (Graphics card page to change it).",
            ));
        }
        if fixes.contains(&Fix::CpuPowerLimit) {
            notices.push(t(
                "Puissance du processeur libérée pour les jeux : elle vaut dès la prochaine partie, chargeur branché.",
                "CPU power freed for games: it applies from the next game, with the charger plugged in.",
            ));
        }
        if fixes.contains(&Fix::PanelSelfRefresh) {
            notices.push(t(
                "Panel Self Refresh coupé : il vaut après un redémarrage du PC.",
                "Panel Self Refresh off: it applies after restarting the PC.",
            ));
        }
        if fixes.contains(&Fix::ShaderCache) {
            notices.push(t(
                "Cache des shaders agrandi : il vaudra après une déconnexion-reconnexion (ou un redémarrage).",
                "Shader cache enlarged: it applies after logging out and back in (or a restart).",
            ));
        }
        Ok(notices)
    })
    .await
}

/// Games GPU at max power, kept by LACT (service just started by the root script).
fn gpu_power_max(panel: &Panel) -> last1_panel_core::error::CoreResult<()> {
    for _ in 0..50 {
        if lact::find_socket().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let lact = Lact::connect()?;
    let gpus = panel.gpus();
    let games = last1_panel_core::system::gpu::games_gpu(&gpus)
        .ok_or_else(|| CoreError::message(t("Aucune carte graphique pour les jeux.", "No graphics card for games.")))?;
    let device =
        lact.devices()?.into_iter().find(|device| device.pci_slot.eq_ignore_ascii_case(&games.pci_slot)).ok_or_else(
            || CoreError::message(t("LACT ne voit pas la carte des jeux.", "LACT doesn't see the games card.")),
        )?;
    let max = lact.stats(&device.id)?.power_cap_max.ok_or_else(|| {
        CoreError::message(t(
            "Cette carte ne donne pas sa puissance maximale.",
            "This card doesn't report its maximum power.",
        ))
    })?;
    let config = lact.config(&device.id)?;
    let tuning = Tuning { power_cap: Some(max), ..lact::tuning_from_config(&config) };
    let config = lact::apply_tuning(&config, &tuning, games.vendor == Vendor::Nvidia);
    lact.try_config(&device.id, &config)?;
    lact.confirm(true)
}

/// What happens to the link between a game and a color profile.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameLink {
    /// Last1 Panel's launch option is missing and Steam is open, so it waits for
    /// Steam to close (`close_steam_and_wrap`).
    needs_steam_closed: bool,
}

/// Color profile for a Steam game (no `profile` means none), plus Last1 Panel's
/// launch option if it's missing, so the profile kicks in when the game starts.
#[tauri::command]
pub async fn link_game_color(app_id: u32, profile: Option<String>) -> Result<GameLink> {
    blocking(move || {
        let linked = profile.is_some();
        Settings::update(&Settings::path(), |s| {
            let game = s.games.per_game.entry(app_id).or_default();
            game.color_profile = profile;
            if *game == GameProfile::default() {
                s.games.per_game.remove(&app_id);
            }
        })?;

        let root = steam::find_root(&last1_panel_core::paths::home_dir());
        let wrapped = root
            .as_deref()
            .is_some_and(|root| steam::installed_games(root).iter().any(|game| game.app_id == app_id && game.wrapped));
        let Some(root) = root.filter(|_| linked && !wrapped) else { return Ok(GameLink { needs_steam_closed: false }) };
        if steam::is_running(Path::new("/proc")) {
            return Ok(GameLink { needs_steam_closed: true });
        }
        steam::set_wrapped(&root, Path::new("/proc"), &[app_id], true)?;
        Ok(GameLink { needs_steam_closed: false })
    })
    .await
}

/// Closes Steam cleanly, sets the launch option for these games, then reopens
/// Steam like before.
#[tauri::command]
pub async fn close_steam_and_wrap(app_ids: Vec<u32>) -> Result<usize> {
    blocking(move || set_wrapped_closing_steam(&app_ids, true)).await
}

/// Adds (or removes) Last1 Panel's launch option. If Steam's running it gets
/// closed while writing (it'd overwrite it on exit), then reopened even on
/// failure. Never during a game, closing Steam would close the game too.
fn set_wrapped_closing_steam(app_ids: &[u32], wrapped: bool) -> last1_panel_core::error::CoreResult<usize> {
    let root = steam::find_root(&last1_panel_core::paths::home_dir())
        .ok_or_else(|| CoreError::message(t("Steam n'est pas installé.", "Steam is not installed.")))?;
    steam::check_writable(&root, wrapped)?;
    with_steam_closed(|| steam::set_wrapped(&root, Path::new("/proc"), app_ids, wrapped))
}

/// Runs `work` with Steam closed cleanly (if it was running), then reopens it,
/// even on failure. Never during a game, closing Steam would close it too.
fn with_steam_closed<T>(
    work: impl FnOnce() -> last1_panel_core::error::CoreResult<T>,
) -> last1_panel_core::error::CoreResult<T> {
    let proc_dir = Path::new("/proc");
    let was_running = steam::is_running(proc_dir);
    if was_running {
        if steam::game_running(proc_dir) {
            return Err(CoreError::message(t(
                "Un jeu est lancé : quittez-le, puis réessayez (fermer Steam le fermerait aussi).",
                "A game is running: quit it, then try again (closing Steam would close it too).",
            )));
        }

        let _ = steam_command(&["-shutdown"]).spawn().map(|mut child| std::thread::spawn(move || child.wait()));
        if !steam::wait_closed(proc_dir, Duration::from_secs(60)) {
            return Err(CoreError::message(t(
                "Steam ne s'est pas fermé : quittez-le (menu Steam > Quitter), puis réessayez.",
                "Steam did not close: quit it (Steam menu > Exit), then try again.",
            )));
        }
    }

    let result = work();
    if was_running && let Ok(mut child) = steam_command(&[]).spawn() {
        std::thread::spawn(move || child.wait());
    }
    result
}

/// Restarts Steam with every core for shader compiling (steam_dev.cfg, read at
/// startup). It picks the compile back up right away.
#[tauri::command]
pub async fn speed_up_shaders() -> Result<()> {
    blocking(|| {
        let root = steam::find_root(&last1_panel_core::paths::home_dir())
            .ok_or_else(|| CoreError::message(t("Steam n'est pas installé.", "Steam is not installed.")))?;
        with_steam_closed(|| {
            last1_panel_core::games::shaders::give_cores(&root, last1_panel_core::games::shaders::cores())?;
            Ok(())
        })
    })
    .await
}

/// Steam detached from the window (own process group) and without the AppImage env.
fn steam_command(args: &[&str]) -> std::process::Command {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new("steam");
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    last1_panel_core::exec::without_appimage_env(&mut command);
    command
}

/// Shows or hides the tray icon (the session service rereads the setting).
#[tauri::command]
pub async fn set_tray(shown: bool) -> Result<()> {
    blocking(move || Settings::update(&Settings::path(), |s| s.tray = shown)).await
}

/// Creates a profile (no `id`) or replaces it.
#[tauri::command]
pub async fn save_color_profile(
    id: Option<String>,
    name: String,
    color: ColorAdjust,
    vibrance: f64,
) -> Result<ColorProfile> {
    blocking(move || {
        Settings::update(&Settings::path(), |s| s.put_color_profile(id.as_deref(), &name, color, vibrance))
    })
    .await
}

#[tauri::command]
pub async fn delete_color_profile(id: String) -> Result<()> {
    blocking(move || Settings::update(&Settings::path(), |s| s.remove_color_profile(&id))).await
}

/// Adds or removes the launch option. If Steam's open it's closed then reopened.
#[tauri::command]
pub async fn set_wrapped(app_ids: Vec<u32>, wrapped: bool) -> Result<usize> {
    blocking(move || set_wrapped_closing_steam(&app_ids, wrapped)).await
}
