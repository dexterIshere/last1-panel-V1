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
use last1_panel_core::screen_trial::{self, Owner};
use last1_panel_core::settings::{ColorProfile, GamesSettings, Settings};
use last1_panel_core::system::desktop::Desktop;
use last1_panel_core::system::diagnostic::{Fix, Report};
use last1_panel_core::system::gpu::{Gpu, Vendor};
use last1_panel_core::system::{repair, sessions};
use last1_panel_core::tuning::lact::{self, ClockRanges, Device, FanLimits, Lact, OffsetRange, Stats, Tuning};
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
    blocking(move || panel.shown_outputs()).await
}

/// A screen change shown, not kept yet.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputsTrial {
    /// Screens as they are now.
    outputs: Vec<Output>,
    /// Seconds left to say `confirm_outputs`, else the screens go back by
    /// themselves, window open or not. 0: nothing changed, nothing to ask.
    seconds: u64,
}

/// Shows these changes, to answer with `confirm_outputs`.
#[tauri::command]
pub async fn try_outputs(panel: State<'_, Arc<Panel>>, changes: Vec<OutputChange>) -> Result<OutputsTrial> {
    let panel = panel.inner().clone();
    blocking(move || {
        let changed = panel.try_outputs(&changes, Owner::this_process())?;
        if changed {
            screen_trial::guard(&panel, &last1_panel_core::paths::cli());
        }
        Ok(OutputsTrial { outputs: settled_outputs(&panel)?, seconds: if changed { screen_trial::SECONDS } else { 0 } })
    })
    .await
}

/// The player's answer to `try_outputs`: keep the change, or go back.
#[tauri::command]
pub async fn confirm_outputs(panel: State<'_, Arc<Panel>>, keep: bool) -> Result<Vec<Output>> {
    let panel = panel.inner().clone();
    blocking(move || {
        panel.answer_outputs(keep)?;
        settled_outputs(&panel)
    })
    .await
}

/// Same as `try_outputs` for a page that only speaks up to go back.
#[tauri::command]
pub async fn apply_outputs(panel: State<'_, Arc<Panel>>, changes: Vec<OutputChange>) -> Result<Vec<Output>> {
    let panel = panel.inner().clone();
    blocking(move || {
        if panel.apply_outputs_unanswered(&changes, Owner::this_process())? {
            screen_trial::guard(&panel, &last1_panel_core::paths::cli());
        }
        settled_outputs(&panel)
    })
    .await
}

/// The compositor applies outputs right after it replies.
fn settled_outputs(panel: &Panel) -> std::result::Result<Vec<Output>, CoreError> {
    std::thread::sleep(Duration::from_millis(400));
    panel.shown_outputs()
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
    /// The laptop sets this card's power itself, no limit to choose.
    power_by_laptop: bool,
    gpu_offset: Option<OffsetRange>,
    mem_offset: Option<OffsetRange>,
    /// What the fans take, `gpu_try` sticks to it anyway.
    fans: FanLimits,
    stats: Stats,
}

/// The card behind a LACT id, which ends with its PCI address.
fn lact_gpu<'a>(gpus: &'a [Gpu], id: &str) -> Option<&'a Gpu> {
    let slot = id.rsplit('-').next()?;
    gpus.iter().find(|gpu| gpu.pci_slot.eq_ignore_ascii_case(slot))
}

fn power_by_laptop(gpu: &Gpu) -> bool {
    gpu.power_set_by_laptop(last1_panel_core::system::gpu::laptop(Path::new("/sys")))
}

#[tauri::command]
pub async fn gpu_tuning(panel: State<'_, Arc<Panel>>, id: String) -> Result<GpuTuning> {
    let panel = panel.inner().clone();
    blocking(move || {
        let lact = Lact::connect()?;
        let ClockRanges { gpu_offset, mem_offset } = lact.clock_ranges(&id).unwrap_or_default();
        Ok(GpuTuning {
            tuning: lact::tuning_from_config(&lact.config(&id)?),
            power_by_laptop: lact_gpu(&panel.gpus(), &id).is_some_and(power_by_laptop),
            gpu_offset,
            mem_offset,
            fans: lact.fan_limits(&id)?,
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
        let gpus = panel.gpus();
        let gpu = lact_gpu(&gpus, &id);
        // a limit the driver refuses would take the other settings down with it
        let power_cap = tuning.power_cap.filter(|_| !gpu.is_some_and(power_by_laptop));
        let nvidia = gpu.is_some_and(|gpu| gpu.vendor == Vendor::Nvidia);
        let fans = lact.fan_limits(&id)?.accept(&tuning.fans)?;
        let config = lact::apply_tuning(&lact.config(&id)?, &Tuning { power_cap, fans, ..tuning }, nvidia);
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
        let wait = "i=0; while [ -e /proc/$1 ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i + 1)); done; exec \"$0\"";
        let me = std::process::id().to_string();
        launch("/bin/sh", &["-c", wait, &program.to_string_lossy(), &me])
    })
    .await?;
    app.exit(0);
    Ok(())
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
/// Everything's back when it's opened again, or on next login.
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

/// Runs what repair.rs prepared as root (one password).
fn as_root(script: &str) -> last1_panel_core::error::CoreResult<()> {
    repair::as_root(&SystemExec { timeout: repair::ROOT_TIMEOUT, ..SystemExec::default() }, script)
}

/// Installs LACT if missing, then enables and starts its service.
#[tauri::command]
pub async fn enable_lact() -> Result<()> {
    blocking(|| {
        let enable = "systemctl enable --now lactd.service";
        let script = if which("lact").is_some() {
            enable.to_string()
        } else {
            format!("{}\n{enable}", repair::install_script("lact"))
        };
        as_root(&script)?;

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
        as_root(&format!(
            "{}\n{}",
            last1_panel_core::clips::drop_old_rule_script("/etc", "/dev"),
            repair::install_script("gpu-screen-recorder")
        ))?;
        Ok(())
    })
    .await
}

/// Starts a program that stays when this window closes, without the AppImage env.
fn launch(program: &str, args: &[&str]) -> last1_panel_core::error::CoreResult<()> {
    last1_panel_core::system::desktop::launch(program, args, &Default::default())
}

/// Opens Vice.
#[tauri::command]
pub async fn open_vice() -> Result<()> {
    blocking(|| if which("vice-app").is_some() { launch("vice-app", &[]) } else { launch("gtk-launch", &["vice"]) })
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
        launch("xdg-open", &[&path.to_string_lossy()])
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

        as_root(&repair::install_script("libratbag"))?;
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
    /// Images a second the screen shows, when that's too few for it.
    slow_screen: Option<u32>,
    last_games: Vec<last1_panel_core::games::framegen::LastGame>,
}

fn frame_gen_info(panel: &Panel) -> Option<FrameGenInfo> {
    use last1_panel_core::games::framegen;
    let data = last1_panel_core::paths::data_home();
    framegen::tester(Path::new("/var/lib/gtl")).then(|| FrameGenInfo {
        installed: framegen::installed(&data),
        lsfg: framegen::lsfg_installed(&data),
        slow_screen: framegen::slow_screens(&panel.outputs().unwrap_or_default()),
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
pub async fn games(panel: State<'_, Arc<Panel>>) -> Result<GamesInfo> {
    let panel = panel.inner().clone();
    blocking(move || {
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
            frame_gen: frame_gen_info(&panel),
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
    blocking(move || {
        let mut report = panel.performance_report();
        if let Some(root) = steam::find_root(&last1_panel_core::paths::home_dir()) {
            sessions::name_games(&mut report.sessions, &steam::installed_games(&root));
        }
        Ok(report)
    })
    .await
}

/// What the fixes did.
#[derive(Serialize)]
pub struct Fixed {
    /// What changed that can't be seen yet, or is left for the player to do (log back in...).
    notices: Vec<String>,
    /// Those that didn't work. The others did.
    failed: Vec<NotFixed>,
}

#[derive(Serialize)]
pub struct NotFixed {
    fix: Fix,
    reason: String,
}

/// Fixes from the diagnostic, one or all of them ("Fix everything"). System ones
/// go through a single root script (password asked once), then Last1 Panel
/// settings, then games (Steam closed while writing). One that fails doesn't stop
/// the others. Err: nothing changed.
#[tauri::command]
pub async fn performance_fix(panel: State<'_, Arc<Panel>>, fixes: Vec<Fix>) -> Result<Fixed> {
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
        let exec = SystemExec { timeout: Duration::from_secs(600), ..SystemExec::default() };
        // two checks can offer the same fix
        let mut fixes = fixes;
        let mut seen = Vec::new();
        fixes.retain(|fix| !seen.contains(fix) && { seen.push(*fix); true });
        let mut failed: Vec<(Fix, String)> = Vec::new();
        let first = |reasons: Vec<String>, separator: &str| {
            reasons.into_iter().take(5).collect::<Vec<_>>().join(separator)
        };

        // system update: dry run on this PC first (desktop packages, player's
        // config). Config moves to Lua first if the next Hyprland only reads that
        let held = |why: String| t(
            &format!("Last1 Panel l'a essayée sur ce PC et la retient : {why}"),
            &format!("Last1 Panel tried it on this PC and holds it back: {why}"),
        );
        let mut converted = None;
        // a package can need it too: not while it's held back
        let mut full_update = update_check::latest(&exec).is_none_or(|last| !last.holds_back());
        if fixes.contains(&Fix::SystemUpdate) {
            let not_now = match update_check::check_now(&exec).verdict {
                Verdict::Blocked { reasons } => Some(held(update_check::why(&reasons))),
                Verdict::Untried { reason } => {
                    let why = update_check::why(&[reason]);
                    Some(t(
                        &format!("Last1 Panel n'a pas pu l'essayer sur ce PC ({why}) : rien n'a changé, il réessaiera tout seul."),
                        &format!("Last1 Panel could not try it on this PC ({why}): nothing changed, it will try again by itself."),
                    ))
                }
                Verdict::NeedsConversion if hypr_migrate::needed(&home.join(".config/hypr")) => {
                    let root = update_check::work_dir().join("root");
                    match hypr_migrate::migrate(&exec, &home, Some(&root)) {
                        Ok(done) => {
                            converted = Some(done);
                            None
                        }
                        Err(reasons) => Some(held(first(reasons, &t(" ; ", "; ")))),
                    }
                }
                _ => None,
            };
            full_update = not_now.is_none();
            failed.extend(not_now.map(|why| (Fix::SystemUpdate, why)));
        }

        // the desktop's configuration before anything that asks for a password: without it,
        // Hyprland may have no window to ask in
        if fixes.contains(&Fix::HyprlandLua) {
            match hypr_migrate::migrate(&exec, &home, None) {
                Ok(_) => {
                    // reload Hyprland's config (it does it by itself if it watches the file)
                    let _ = exec.run("hyprctl", &["reload".into()]);
                }
                Err(reasons) => failed.push((Fix::HyprlandLua, first(reasons, "\n"))),
            }
        }

        let vulkan = last1_panel_core::system::packages::vulkan_packages(&panel.gpus());
        let pc = repair::Target {
            etc: Path::new("/etc"),
            power_profiles: last1_panel_core::games::launch::performance_profile(&exec),
            pacman: which("pacman").is_some(),
            full_update,
            vulkan: &vulkan,
        };
        let left: Vec<Fix> = fixes.iter().copied().filter(|fix| !failed.iter().any(|(f, _)| f == fix)).collect();
        let root = SystemExec { timeout: repair::ROOT_TIMEOUT, ..SystemExec::default() };
        // no password given: that's a no for the rest too
        let refused = match repair::apply(&root, &left, &pc) {
            Ok(more) => {
                failed.extend(more);
                None
            }
            Err(error) => {
                failed.extend(left.iter().filter(|fix| **fix != Fix::HyprlandLua).map(|fix| (*fix, error.to_string())));
                Some(error)
            }
        };
        // update didn't happen: undo the conversion only the next Hyprland reads
        if failed.iter().any(|(fix, _)| *fix == Fix::SystemUpdate)
            && let Some(done) = converted.as_ref().filter(|done| !done.read_by_installed)
        {
            hypr_migrate::rollback(done);
        }
        if let Some(error) = refused.filter(|_| failed.len() == fixes.len()) {
            return Err(error);
        }

        let mut set = |fix: Fix, work: &dyn Fn() -> last1_panel_core::error::CoreResult<()>| {
            if fixes.contains(&fix)
                && !failed.iter().any(|(f, _)| *f == fix)
                && let Err(error) = work()
            {
                failed.push((fix, error.to_string()));
            }
        };
        set(Fix::GpuPowerMax, &|| gpu_power_max(&panel));
        if pc.power_profiles {
            set(Fix::Performance, &|| {
                exec.run_ok("powerprofilesctl", &["set".into(), "performance".into()]).map(|_| ())
            });
        }
        set(Fix::GameTextures, &|| panel.lower_game_textures().map(|_| ()));
        set(Fix::LowLatency, &|| panel.reset_low_latency().map(|_| ()));
        set(Fix::WrapGames, &|| {
            let root = steam::find_root(&home)
                .ok_or_else(|| CoreError::message(t("Steam n'est pas installé.", "Steam is not installed.")))?;
            let ids: Vec<u32> = steam::installed_games(&root).iter().map(|game| game.app_id).collect();
            set_wrapped_closing_steam(&ids, true).map(|_| ())
        });
        // last: logind reboots the PC for the active session, no password
        set(Fix::Restart, &|| exec.run_ok("systemctl", &["reboot".into()]).map(|_| ()));

        let done = |fix: Fix| fixes.contains(&fix) && !failed.iter().any(|(f, _)| *f == fix);
        if done(Fix::SystemUpdate) || done(Fix::VulkanDriver) {
            // package lists changed, make the diagnostic read pacman again
            let _ = std::fs::remove_file(last1_panel_core::paths::cache_dir().join("updates.txt"));
        }
        let notices = [
            (Fix::HyprlandLua, t(
                "Configuration reprise en Lua : raccourcis, clavier, barre et applications de démarrage reviennent. L'ancienne est gardée à côté (hyprland.conf, *.last1-panel.bak).",
                "Configuration carried over to Lua: shortcuts, keyboard, bar and startup apps are back. The old one is kept alongside (hyprland.conf, *.last1-panel.bak).",
            )),
            (Fix::SystemUpdate, t(
                "Système à jour : un redémarrage met en service le nouveau pilote et le nouveau noyau.",
                "System up to date: a restart puts the new driver and kernel into service.",
            )),
            (Fix::Zram, t(
                "Mémoire compressée activée : les programmes en arrière-plan restent en mémoire, même après un redémarrage.",
                "Compressed memory on: background programs stay in memory, even after a restart.",
            )),
            (Fix::RazerCooling, t(
                "Ventilateurs du Razer à fond pendant les jeux, dès la prochaine partie, chargeur branché.",
                "Razer fans at full speed during games, from the next game, charger plugged in.",
            )),
            (Fix::GpuPowerMax, t(
                "Carte graphique à sa puissance maximale, gardée à chaque démarrage (page Carte graphique pour la changer).",
                "Graphics card at its maximum power, kept at every boot (Graphics card page to change it).",
            )),
            (Fix::CpuPowerLimit, t(
                "Puissance du processeur libérée pour les jeux : elle vaut dès la prochaine partie, chargeur branché.",
                "CPU power freed for games: it applies from the next game, with the charger plugged in.",
            )),
            (Fix::PanelSelfRefresh, t(
                "Panel Self Refresh coupé : il vaut après un redémarrage du PC.",
                "Panel Self Refresh off: it applies after restarting the PC.",
            )),
            (Fix::ShaderCache, t(
                "Cache des shaders agrandi : il vaudra après une déconnexion-reconnexion (ou un redémarrage).",
                "Shader cache enlarged: it applies after logging out and back in (or a restart).",
            )),
        ];
        Ok(Fixed {
            notices: notices.into_iter().filter(|(fix, _)| done(*fix)).map(|(_, notice)| notice).collect(),
            failed: failed.into_iter().map(|(fix, reason)| NotFixed { fix, reason }).collect(),
        })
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
        if last1_panel_core::games::running::in_steam(proc_dir) {
            return Err(CoreError::message(t(
                "Un jeu est lancé : quittez-le, puis réessayez (fermer Steam le fermerait aussi).",
                "A game is running: quit it, then try again (closing Steam would close it too).",
            )));
        }

        let _ = launch("steam", &["-shutdown"]);
        if !steam::wait_closed(proc_dir, Duration::from_secs(60)) {
            return Err(CoreError::message(t(
                "Steam ne s'est pas fermé : quittez-le (menu Steam > Quitter), puis réessayez.",
                "Steam did not close: quit it (Steam menu > Exit), then try again.",
            )));
        }
    }

    let result = work();
    if was_running {
        let _ = launch("steam", &[]);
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
