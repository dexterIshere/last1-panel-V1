//! Last1 Panel as the window and the cli see it: the PC, its desktop, and the
//! settings that touch several tools at once.

use crate::color::curve::ColorAdjust;
use crate::color::icc;
use crate::color::vibrance;
use crate::display::hypr_health;
use crate::display::hyprland::Hyprland;
use crate::display::kde::Kde;
use crate::display::model::{Output, OutputChange};
use crate::display::{DisplayBackend, Features, ProfileState};
use crate::error::{CoreError, CoreResult};
use crate::exec::{Exec, SystemExec};
use crate::i18n::{colon, semicolon, t};
use crate::settings::{GamesSettings, OutputSettings, Settings};
use crate::system::desktop::Desktop;
use crate::system::gpu::{self, Gpu, SysPaths, Vendor};
use crate::system::update_check::{self, Verdict};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ICC_PREFIX: &str = "last1-panel-";

/// Mouse page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseState {
    pub pointer: crate::input::pointer::PointerState,
    pub ratbag: crate::input::ratbag::Ratbag,
}

pub struct Panel {
    pub exec: Arc<dyn Exec>,
    pub desktop: Desktop,
    pub sys: SysPaths,
    pub settings_path: PathBuf,
    pub icc_dir: PathBuf,
    display: Option<Box<dyn DisplayBackend>>,
    /// One change at a time (colors and vibrance come in on two queues).
    busy: Mutex<()>,
}

/// Desktop session vars the desktop tools need.
const SESSION_VARS: [&str; 6] = [
    "WAYLAND_DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "DISPLAY",
    "XDG_RUNTIME_DIR",
];

/// A screen's color state, for the Colors page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorState {
    pub output: String,
    pub adjust: ColorAdjust,
    /// Vibrance in % (50 = unchanged).
    pub vibrance: f64,
    /// Why vibrance can't be set on this screen (None = it can).
    pub vibrance_unavailable: Option<String>,
    /// Why brightness, contrast and gamma can't be set (HDR...).
    pub color_unavailable: Option<String>,
    /// User's ICC profile we replaced (put back on reset).
    pub replaced_profile: Option<String>,
}

impl Panel {
    /// The real system: session desktop, installed tools.
    pub fn system() -> Self {
        Self::for_session(BTreeMap::new())
    }

    /// The real system, from the session service.
    pub fn session() -> Self {
        Self::for_session(crate::system::desktop::session_env())
    }

    /// The real system, from a service started before the desktop. Session vars
    /// come from what the desktop gave systemd (`systemctl --user show-environment`),
    /// else from our own env.
    pub fn for_session(session: BTreeMap<String, String>) -> Self {
        let lookup = |name: &str| session.get(name).cloned().or_else(|| std::env::var(name).ok());
        let desktop = Desktop::from_env(lookup);
        let env = SESSION_VARS.iter().filter_map(|name| Some((name.to_string(), lookup(name)?))).collect();
        let exec: Arc<dyn Exec> = Arc::new(SystemExec { env, ..SystemExec::default() });

        let sys = SysPaths::default();
        let display: Option<Box<dyn DisplayBackend>> = match desktop {
            Desktop::Plasma => {
                let scripts = crate::paths::data_home().join("kwin/scripts");
                Some(Box::new(Kde::new(exec.clone(), sys.sys.clone()).with_scripts(scripts)))
            }
            Desktop::Hyprland => Some(Box::new(Self::hyprland(exec.clone(), &sys, lookup("DISPLAY")))),
            Desktop::Other => None,
        };

        Self {
            exec,
            desktop,
            sys,
            settings_path: Settings::path(),
            icc_dir: crate::paths::icc_dir(),
            display,
            busy: Mutex::new(()),
        }
    }

    fn hyprland(exec: Arc<dyn Exec>, sys: &SysPaths, display: Option<String>) -> Hyprland {
        Hyprland::new(exec, sys.sys.clone(), crate::paths::user_config_dir().join("hypr")).with_x11(display)
    }

    /// Session service: games go on opening on the main screen the player picked.
    /// On Hyprland it stays the one X11 games see, on Plasma KWin is told what's a
    /// game. Returns when Xwayland or KWin goes away or isn't there yet, right away
    /// when nobody picked one.
    pub fn keep_main_screen() -> std::io::Result<()> {
        let hyprland = Hyprland::main_screen_picked(&crate::paths::user_config_dir().join("hypr"));
        if !hyprland && !Kde::games_go_to_main(&crate::paths::data_home().join("kwin/scripts")) {
            return Ok(());
        }
        let session = crate::system::desktop::session_env();
        let lookup = |name: &str| session.get(name).cloned().or_else(|| std::env::var(name).ok());
        match Desktop::from_env(lookup) {
            Desktop::Hyprland => {
                let exec = Self::for_session(session.clone()).exec;
                Self::hyprland(exec, &SysPaths::default(), lookup("DISPLAY")).keep_main_screen()
            }
            Desktop::Plasma => crate::games::bus::serve().map_err(std::io::Error::other),
            // the desktop comes up after the service
            Desktop::Other => Err(std::io::ErrorKind::NotConnected.into()),
        }
    }

    /// Remembers that the main screen is the player's choice, and has games open
    /// there.
    pub(crate) fn note_main_screen(&self, changes: &[OutputChange]) -> CoreResult<()> {
        if changes.iter().all(|change| change.primary != Some(true)) {
            return Ok(());
        }
        if !self.settings().main_screen_picked {
            self.update(|settings| settings.main_screen_picked = true)?;
        }
        // the screen is the main one already; at the next login otherwise
        if let Err(error) = self.display()?.send_games_to_main() {
            eprintln!("last1-panel: {error}");
        }
        Ok(())
    }

    /// For tests: system and desktop passed in.
    pub fn with(
        exec: Arc<dyn Exec>,
        desktop: Desktop,
        sys: SysPaths,
        settings_path: PathBuf,
        icc_dir: PathBuf,
        display: Option<Box<dyn DisplayBackend>>,
    ) -> Self {
        Self { exec, desktop, sys, settings_path, icc_dir, display, busy: Mutex::new(()) }
    }

    pub fn settings(&self) -> Settings {
        Settings::load_from(&self.settings_path)
    }

    fn update<T>(&self, change: impl FnOnce(&mut Settings) -> T) -> CoreResult<T> {
        Settings::update(&self.settings_path, change)
    }

    /// Game settings (Games page), rest of the file untouched.
    pub fn save_games(&self, games: GamesSettings) -> CoreResult<()> {
        self.update(|settings| settings.games = games)
    }

    pub fn gpus(&self) -> Vec<Gpu> {
        gpu::detect(&self.sys)
    }

    fn pointer(&self) -> crate::input::pointer::Pointer<'_> {
        crate::input::pointer::Pointer {
            exec: self.exec.as_ref(),
            desktop: self.desktop,
            hypr_dir: crate::paths::user_config_dir().join("hypr"),
        }
    }

    /// Mouse page: pointer (desktop) and configurable mice (libratbag).
    pub fn mouse_state(&self) -> MouseState {
        MouseState {
            pointer: self.pointer().state(&self.settings().mouse),
            ratbag: crate::input::ratbag::RatbagClient { exec: self.exec.as_ref() }.state(),
        }
    }

    /// Accel and speed for every mouse, saved and reapplied at each login.
    pub fn set_pointer(&self, acceleration: bool, speed: f64) -> CoreResult<()> {
        let mouse =
            crate::settings::MouseSettings { acceleration: Some(acceleration), speed: Some(speed.clamp(-1.0, 1.0)) };
        self.pointer().apply(&mouse)?;
        self.update(|settings| settings.mouse = mouse)
    }

    /// Reapply the saved pointer settings (login, a mouse just got plugged in).
    /// `playing`: right now only, saving them would reload the desktop.
    pub fn reapply_pointer(&self, playing: bool) -> CoreResult<()> {
        self.pointer().reapply(&self.settings().mouse, playing)
    }

    /// Writes DPI steps, active step and polling rate to mouse `id`.
    pub fn set_mouse_hardware(&self, id: &str, dpis: &[u32], active: usize, rate: Option<u32>) -> CoreResult<()> {
        let client = crate::input::ratbag::RatbagClient { exec: self.exec.as_ref() };
        let mouse = client.state().mice.into_iter().find(|mouse| mouse.id == id).ok_or_else(|| {
            CoreError::message(t(
                "Souris débranchée : rebranchez-la, puis réessayez.",
                "Mouse unplugged: plug it back in, then try again.",
            ))
        })?;
        client.apply(&mouse, dpis, active, rate)
    }

    pub fn display(&self) -> CoreResult<&dyn DisplayBackend> {
        self.display.as_deref().ok_or_else(|| {
            CoreError::message(t(
                "Réglages d'écran disponibles sous Hyprland et KDE Plasma (session Wayland) seulement.",
                "Screen settings are only available on Hyprland and KDE Plasma (Wayland session).",
            ))
        })
    }

    pub fn features(&self) -> Option<Features> {
        self.display.as_ref().map(|display| display.features())
    }

    pub fn outputs(&self) -> CoreResult<Vec<Output>> {
        self.display()?.outputs()
    }

    /// The same for the window, which says where games open: only on the main
    /// screen once it was picked here, Plasma having its own from the start.
    pub fn shown_outputs(&self) -> CoreResult<Vec<Output>> {
        let mut outputs = self.outputs()?;
        if !self.settings().main_screen_picked {
            outputs.iter_mut().for_each(|output| output.primary_by_default = output.primary);
        }
        Ok(outputs)
    }

    /// These changes and what comes with them: neighbor screens get lined back up
    /// side by side if a size changes (resolution, scale, rotation), none ends up
    /// on top of another, and only one is the main one.
    pub(crate) fn whole_change(&self, before: &[Output], changes: &[OutputChange]) -> CoreResult<Vec<OutputChange>> {
        let display = self.display()?;
        // a screen that shows the same as another has the place of that one, and
        // is the main one through it. A desktop without a main screen has none
        let source = |name: &str| before.iter().find(|o| o.name == name)?.mirror_of.clone();
        let main = changes.iter().rfind(|change| change.primary == Some(true) && display.features().primary);
        let main = main.map(|change| source(&change.name).unwrap_or_else(|| change.name.clone()));
        let mut after: Vec<Output> = before
            .iter()
            .map(|output| match changes.iter().find(|c| c.name == output.name) {
                Some(change) => {
                    let position = change.position.filter(|_| output.mirror_of.is_none());
                    let mut next = OutputChange { position, primary: None, ..change.clone() }.applied_to(output);
                    next.scale = display.normalize_scale(next.current_mode.as_ref(), next.scale);
                    next
                }
                None => output.clone(),
            })
            .collect();

        if !after.is_empty() && after.iter().all(|output| !output.enabled) {
            return Err(CoreError::message(t("Gardez au moins un écran allumé.", "Keep at least one screen on.")));
        }
        let lit: Vec<String> = after.iter().filter(|o| o.enabled).map(|o| o.name.clone()).collect();
        let mut freed = Vec::new();
        for output in &mut after {
            // the one it shows is back, or it has nothing left to show the same as:
            // it takes its place
            let shown = output.mirror_of.take();
            output.mirror_of = output.twin_of.clone().filter(|source| lit.contains(source));
            if output.enabled
                && output.mirror_of.is_none()
                && let Some(place) = before.iter().find(|o| Some(&o.name) == shown.as_ref()).map(|o| o.position)
            {
                output.position = place;
                freed.push(output.name.clone());
            }
        }
        if let Some(main) = main {
            if !lit.contains(&main) {
                return Err(CoreError::message(t(
                    "Cet écran est éteint : allumez-le pour en faire l'écran principal.",
                    "This screen is off: turn it on to make it the main one.",
                )));
            }
            // one of them has to be: which one is all there is to say
            for output in &mut after {
                (output.primary, output.primary_by_default) = (output.name == main, false);
            }
        }
        let by_hand = changes.iter().any(|change| change.position.is_some() && source(&change.name).is_none());
        crate::display::model::relayout(before, &mut after);
        crate::display::model::tidy(before, &mut after, by_hand);
        let mut whole = crate::display::model::diff(before, &after);
        // said even when it looks the same: the desktop only knew the place of the
        // screen it showed
        for output in after.iter().filter(|output| freed.contains(&output.name)) {
            match whole.iter_mut().find(|change| change.name == output.name) {
                Some(change) => change.position = Some(output.position),
                None => whole.push(OutputChange {
                    name: output.name.clone(),
                    position: Some(output.position),
                    ..Default::default()
                }),
            }
        }
        Ok(whole)
    }

    fn is_ours(&self, path: &str) -> bool {
        Path::new(path).parent() == Some(self.icc_dir.as_path())
            && Path::new(path).file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(ICC_PREFIX))
    }

    /// Removes our ICC profiles for this output, except `keep`.
    fn remove_old_profiles(&self, output: &str, keep: Option<&Path>) {
        let prefix = format!("{ICC_PREFIX}{}-", safe_name(output));
        let Ok(entries) = fs::read_dir(&self.icc_dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let ours = entry.file_name().to_str().is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".icc"));
            if ours && Some(path.as_path()) != keep {
                let _ = fs::remove_file(path);
            }
        }
    }

    pub fn color_state(&self, output: &str) -> CoreResult<ColorState> {
        let settings = self.settings();
        let saved = settings.outputs.get(output).cloned().unwrap_or_default();
        let screen = self.outputs()?.into_iter().find(|o| o.name == output);

        let color_unavailable = match &screen {
            None => Some(t("écran introuvable", "screen not found")),
            Some(screen) if screen.hdr == Some(true) => Some(t(
                "Écran en HDR : luminosité, contraste et gamma ne s'appliquent qu'en SDR. Coupez le HDR dans la page Écran.",
                "Screen in HDR mode: brightness, contrast and gamma only apply in SDR. Turn HDR off on the Screen page.",
            )),
            Some(screen) if screen.icc_profile.is_none() => {
                Some(t("Ce bureau ne gère pas les profils de couleur.", "This desktop does not handle color profiles."))
            }
            _ => self.features().and_then(|f| f.read_only),
        };

        // set aside only while ours is in its place
        let current = self.display()?.profile(output).unwrap_or_default();
        let replaced = saved
            .previous_profile
            .and_then(|previous| previous.icc)
            .filter(|path| !path.is_empty() && current.icc.is_some_and(|icc| self.is_ours(&icc)));

        Ok(ColorState {
            output: output.to_string(),
            adjust: saved.color,
            vibrance: saved.vibrance.unwrap_or(50.0),
            vibrance_unavailable: self.vibrance_unavailable(output),
            color_unavailable,
            replaced_profile: replaced,
        })
    }

    fn vibrance_unavailable(&self, output: &str) -> Option<String> {
        let gpus = self.gpus();
        match gpu::gpu_for_connector(&gpus, output) {
            Some(gpu) if gpu.vendor == Vendor::Nvidia => {
                vibrance::program(self.exec.as_ref(), gpu.driver_version.as_deref()).is_none().then(|| {
                    t(
                        "Vibrance indisponible pour cette version du pilote NVIDIA : mettez à jour Last1 Panel.",
                        "Vibrance unavailable for this NVIDIA driver version: update Last1 Panel.",
                    )
                })
            }
            Some(_) if gpus.iter().any(|g| g.vendor == Vendor::Nvidia) => Some(t(
                "Cet écran est branché sur la puce graphique intégrée : la vibrance NVIDIA ne s'y applique pas.",
                "This screen is driven by the integrated graphics: NVIDIA vibrance does not apply to it.",
            )),
            _ => Some(t(
                "Vibrance : cartes NVIDIA seulement, Wayland ne la permet pas aux autres.",
                "Vibrance: NVIDIA cards only, Wayland doesn't allow it for others.",
            )),
        }
    }

    /// Brightness, contrast and gamma for a screen: write an ICC profile and set it.
    /// New file every time, KWin and Hyprland don't reload a profile whose path didn't
    /// change. Back to defaults puts the pre-Last1 Panel profile back.
    pub fn set_color(&self, output: &str, adjust: &ColorAdjust) -> CoreResult<()> {
        let _busy = self.busy.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let display = self.display()?;

        // can't read the profile? stop here, or the user's one gets saved as "none"
        // and never comes back
        let current = display.profile(output)?;
        let previous = self.settings().outputs.get(output).and_then(|o| o.previous_profile.clone());
        // picked by the player since: it's the one to keep, not the one before
        let theirs = current.icc.as_deref().is_some_and(|path| !self.is_ours(path));

        if adjust.is_neutral() {
            if let Some(previous) = previous.filter(|_| !theirs) {
                display.set_profile(output, &previous)?;
            } else if current.icc.as_deref().is_some_and(|path| self.is_ours(path)) {
                display.set_profile(output, &ProfileState { icc: None, source: current_source_default(&current) })?;
            }
            self.update(|settings| {
                let entry = settings.outputs.entry(output.to_string()).or_default();
                entry.color = *adjust;
                entry.previous_profile = None;
            })?;
            self.remove_old_profiles(output, None);
            return Ok(());
        }

        let bytes = icc::build_profile(&format!("Last1 Panel {output}"), adjust, display.icc_transfer())?;
        fs::create_dir_all(&self.icc_dir)?;
        let path = self.icc_dir.join(format!("{ICC_PREFIX}{}-{:016x}.icc", safe_name(output), fnv1a(&bytes)));
        if !path.exists() {
            let temporary = path.with_extension("icc.new");
            fs::write(&temporary, &bytes)?;
            fs::rename(&temporary, &path)?;
        }

        let record = (theirs || previous.is_none() && current.icc.is_none()).then(|| current.clone());
        display.set_profile(
            output,
            &ProfileState {
                icc: Some(path.to_string_lossy().into_owned()),
                source: current.source.as_ref().map(|_| "ICC".into()),
            },
        )?;

        self.update(|settings| {
            let entry = settings.outputs.entry(output.to_string()).or_default();
            entry.color = *adjust;
            if record.is_some() {
                entry.previous_profile = record;
            }
        })?;
        self.remove_old_profiles(output, Some(&path));
        Ok(())
    }

    /// Vibrance for a screen, plus the other screens on the same card (nvibrant
    /// sets them all at once). Only a failure on this screen is an error, another
    /// screen being off doesn't block anything.
    pub fn set_vibrance(&self, output: &str, percent: f64) -> CoreResult<()> {
        let _busy = self.busy.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let gpus = self.gpus();
        let gpu = gpu::gpu_for_connector(&gpus, output).ok_or_else(|| {
            CoreError::message(format!("{output}{}{}", colon(), t("écran introuvable", "screen not found")))
        })?;
        let mut values = vibrance_values(&self.settings(), gpu);
        values.insert(output.to_string(), percent);
        vibrance::apply(self.exec.as_ref(), gpu, nvidia_index(&gpus, gpu), &values, &[output.to_string()])?;
        self.update(|settings| settings.outputs.entry(output.to_string()).or_default().vibrance = Some(percent))
    }

    /// Drops textures one notch in the game whose last session filled the card's
    /// memory ("vram-full" check).
    pub fn lower_game_textures(&self) -> CoreResult<()> {
        let sessions = crate::system::sessions::recent(&crate::paths::game_logs_dir(), 10);
        let (session, _) = crate::system::diagnostic::vram_full(&sessions)
            .ok_or_else(|| CoreError::message(t("Aucune partie n'a rempli la carte.", "No game filled the card.")))?;
        let root = crate::games::steam::find_root(&crate::paths::home_dir())
            .ok_or_else(|| CoreError::message(t("Steam n'est pas installé.", "Steam is not installed.")))?;

        if crate::games::running::in_steam(Path::new("/proc")) {
            return Err(CoreError::message(t(
                "Un jeu est ouvert : il réécrirait ses réglages en quittant. Rien n'a changé ; à refaire jeu fermé.",
                "A game is open: it would rewrite its settings when quitting. Nothing changed; do it again with the game closed.",
            )));
        }
        crate::games::steam::lower_textures(&root, &session.program)?;

        // once per session, the next one tells us if it was enough
        let _ = fs::write(lowered_file(), format!("{}\t{}\n", session.program, session.started));
        Ok(())
    }

    /// In-game perf check (system/diagnostic.rs), with the session env Steam
    /// and its games inherit.
    pub fn performance_report(&self) -> crate::system::diagnostic::Report {
        use crate::games::steam;
        let steam = crate::games::steam::find_root(&crate::paths::home_dir());
        let default_proton = steam.as_deref().and_then(crate::games::steam::default_compat_tool);

        // last three games played, with each one's Proton
        let recent_games = steam
            .as_deref()
            .map(|root| {
                steam::recently_played(root)
                    .into_iter()
                    .take(3)
                    .map(|game| {
                        let proton = steam::compat_tool(root, &game.app_id.to_string())
                            .or_else(|| default_proton.clone())
                            .unwrap_or_else(|| t("Proton de Steam", "Steam's Proton"));
                        format!("{} ({proton})", game.name)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let sessions = crate::system::sessions::recent(&crate::paths::game_logs_dir(), 10);
        // textures already lowered after the last session that filled the card
        let lowered_text = fs::read_to_string(lowered_file()).unwrap_or_default();
        let lowered = |program: &String| {
            crate::system::diagnostic::vram_full(&sessions).is_some_and(|(s, _)| {
                &s.program == program
                    && lowered_text.lines().any(|line| line == format!("{}\t{}", s.program, s.started))
            })
        };

        let mut report = crate::system::diagnostic::run(&crate::system::diagnostic::Sources {
            sys: &self.sys.sys,
            dev: Path::new("/dev"),
            proc_dir: Path::new("/proc"),
            exec: self.exec.as_ref(),
            env: &|name| crate::system::diagnostic::game_env(Path::new("/proc"), name),
            next_login_env: &crate::system::diagnostic::etc_environment,
            settings: &self.settings(),
            gpus: &self.gpus(),
            desktop: self.desktop,
            default_proton,
            recent_games,
            minimal_textures: steam
                .as_deref()
                .map(|root| {
                    let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                    programs.sort();
                    programs.dedup();
                    programs.retain(|program| steam::texture_quality(root, program) == Some(0));
                    programs
                })
                .unwrap_or_default(),
            lowest_settings: steam
                .as_deref()
                .map(|root| {
                    let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                    programs.sort();
                    programs.dedup();
                    programs.retain(|program| {
                        steam::unreal_settings(root, program).is_some_and(|settings| settings.values().all(|v| *v == 0))
                    });
                    programs
                })
                .unwrap_or_default(),
            lowerable_textures: steam
                .as_deref()
                .map(|root| {
                    let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                    programs.sort();
                    programs.dedup();
                    programs.retain(|program| {
                        steam::texture_quality(root, program).is_some_and(|q| q > 0) && !lowered(program)
                    });
                    programs
                })
                .unwrap_or_default(),
            textures_lowered: {
                let mut programs: Vec<String> = sessions.iter().map(|s| s.program.clone()).collect();
                programs.sort();
                programs.dedup();
                programs.retain(|program| lowered(program));
                programs
            },
            sessions,
            last_launch: last_launch(
                &crate::paths::last_launch_file(),
                &crate::paths::game_logs_dir(),
                steam.as_deref(),
            ),
            precache: crate::games::shaders::running(Path::new("/proc"), steam.as_deref()),
            version: crate::update::installed_version(self.exec.as_ref())
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
            go_to_linux_version: fs::read_to_string("/usr/local/lib/gtl/VERSION")
                .ok()
                .map(|version| version.trim().to_string())
                .filter(|version| !version.is_empty()),
            pcie_in_game: fs::read_to_string(crate::paths::pcie_in_game_file())
                .unwrap_or_default()
                .lines()
                .filter_map(|line| {
                    let mut words = line.split_whitespace();
                    Some(crate::system::diagnostic::GameLink {
                        slot: words.next()?.to_string(),
                        width: words.next()?.parse().ok()?,
                        speed: words.next().and_then(|speed| speed.parse().ok()),
                    })
                })
                .collect(),
            psr_off: crate::system::diagnostic::psr_off(
                Path::new("/proc/cmdline"),
                Path::new("/etc/modprobe.d"),
                crate::exec::which("limine-mkinitcpio").is_some(),
            ),
            gamemode_allowed: crate::system::diagnostic::gamemode_allowed(
                Path::new("/etc/group"),
                &std::env::var("USER").unwrap_or_default(),
            ),
            mangohud: crate::exec::which("mangohud").is_some(),
            wrapped_games: steam
                .as_deref()
                .map(steam::installed_games)
                .filter(|games| !games.is_empty())
                .map(|games| (games.iter().filter(|game| game.wrapped).count(), games.len())),
            go_to_linux: Path::new("/var/lib/gtl").is_dir(),
            can_zram: Path::new("/usr/lib/systemd/system-generators/zram-generator").exists()
                || crate::exec::which("pacman").is_some(),
            pacman: crate::exec::which("pacman").is_some(),
            updates: if crate::exec::which("pacman").is_some() {
                crate::system::packages::upgradable(self.exec.as_ref(), &crate::paths::cache_dir().join("updates.txt"))
            } else {
                Vec::new()
            },
        });

        // the player's config isn't used, put that first
        if self.desktop == Desktop::Hyprland
            && let Some(health) = hypr_health::read(self.exec.as_ref())
        {
            let hypr_dir = crate::paths::user_config_dir().join("hypr");
            let refused = crate::paths::hypr_restore_failed_file();
            report.checks.splice(0..0, hypr_health::check(&health.version, &hypr_dir, &refused));
            let said = [health.config_errors, health.deprecated].concat().join(semicolon());
            if !said.is_empty() {
                let title =
                    t("Ce que Hyprland reproche à sa configuration", "What Hyprland says about its configuration");
                report.facts.push((title, said.chars().take(480).collect()));
            }
        }

        // update trial on this PC (system/update_check.rs): hold it back if it'd
        // break the desktop, say so if it'll convert the config
        if let Some(update) = report.checks.iter_mut().find(|c| c.id == "driver-update" && c.fix.is_some())
            && let Some(check) = update_check::latest(self.exec.as_ref())
        {
            match &check.verdict {
                Verdict::Untried { reason } => {
                    // nothing says the desktop would break. held back just in case,
                    // and we say it like that
                    let why = update_check::why(std::slice::from_ref(reason));
                    update.fix = None;
                    update.detail.push_str(&t(
                        &format!(" Last1 Panel n'a pas encore pu l'essayer sur ce PC ({why}) ; il la proposera dès que l'essai passe."),
                        &format!(" Last1 Panel could not try it on this PC yet ({why}); it will offer it as soon as the trial passes."),
                    ));
                }
                Verdict::Blocked { reasons } => {
                    let why = update_check::why(reasons);
                    update.fix = None;
                    update.detail.push_str(&t(
                        &format!(" Last1 Panel l'a essayée sur ce PC et la retient, elle casserait le bureau : {why}. Il la proposera dès que c'est réglé."),
                        &format!(" Last1 Panel tried it on this PC and holds it back, it would break the desktop: {why}. It will offer it as soon as this is fixed."),
                    ));
                }
                Verdict::NeedsConversion => update.detail.push_str(&t(
                    " Hyprland y passe en Lua : Last1 Panel convertit votre configuration avant (essayée sur ce PC, l'ancienne gardée).",
                    " Hyprland moves to Lua with it: Last1 Panel converts your configuration first (tried on this PC, the old one kept).",
                )),
                Verdict::Ok => {}
            }
        }

        // shaders rebuilt in the last two weeks, and why (games/shader_runs.rs)
        use crate::games::shader_runs;
        let runs = shader_runs::parse(
            &fs::read_to_string(crate::paths::cache_dir().join("shader-runs.tsv")).unwrap_or_default(),
        );
        let causes = shader_runs::recent(&runs, crate::update::now().max(0) as u64, 14);
        let total: u32 = causes.iter().map(|(_, n)| n).sum();
        if total > 0 {
            let detail: Vec<String> = causes.iter().map(|(cause, n)| format!("{} {n}", cause.label())).collect();
            report.facts.push((
                t("Shaders refaits (14 jours)", "Shaders rebuilt (14 days)"),
                format!("{total}{}{}", colon(), detail.join(", ")),
            ));
        }

        // frame gen test (testers only): last session
        use crate::games::framegen;
        if framegen::tester(Path::new("/var/lib/gtl"))
            && let Some(summary) = framegen::summary(&framegen::log_dir(&crate::paths::data_home()))
        {
            report.facts.push((t("Génération d'images (essai)", "Frame generation (test)"), summary));
        }

        // stuff the player set up on their own (GOverlay: lsfg-vk, MangoHud, vkBasalt).
        // it changes what we measure and what's on screen (frame gen on top of MangoHud,
        // a MangoHud that stopped logging...), and ours adapt to theirs
        report.facts.extend(framegen::player_tools(&crate::paths::user_config_dir()));

        // last game launched: what the player added themselves (launch options,
        // OptiScaler and other frame gen files, in-game graphics). if someone doubles
        // their fps on their own, the report shows how
        if let Some(root) = steam.as_deref() {
            let launched = fs::read_to_string(crate::paths::last_launch_file()).ok().and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("SteamAppId="))
                    .and_then(|id| id.trim().parse::<u32>().ok())
            });
            let played = steam::recently_played(root);
            if let Some(game) =
                launched.and_then(|id| played.iter().find(|game| game.app_id == id)).or_else(|| played.first())
            {
                let home = crate::paths::home_dir().display().to_string();
                report.facts.extend(crate::games::player_setup::facts(root, game, &home));
            }
        }

        // screens that are on: size, refresh, VRR (an fps cap only makes sense
        // next to the refresh rate)
        if let Ok(outputs) = self.outputs() {
            let screens: Vec<String> = outputs
                .iter()
                .filter(|output| output.enabled)
                .filter_map(|output| {
                    let mode = output.current_mode.as_ref()?;
                    let vrr = match output.vrr {
                        Some(crate::display::model::Vrr::Never) => {
                            t(", fréquence variable coupée", ", variable refresh off")
                        }
                        Some(_) => t(", fréquence variable", ", variable refresh"),
                        None => String::new(),
                    };
                    Some(format!(
                        "{} {}x{} {} {} Hz{vrr}",
                        output.name,
                        mode.width,
                        mode.height,
                        t("à", "at"),
                        (f64::from(mode.refresh_mhz) / 1000.0).round()
                    ))
                })
                .collect();
            if !screens.is_empty() {
                report.facts.push((t("Écrans", "Screens"), screens.join(semicolon())));
            }
        }

        // Vulkan layers and logging asked for on last launch: why MangoHud logs
        // or not (GOverlay, lsfg-vk, vkBasalt...)
        if let Ok(text) = fs::read_to_string(crate::paths::last_launch_file()) {
            let keep =
                ["MANGOHUD", "VK_", "ENABLE_VKBASALT", "DISABLE_", "LSFG", "LAST1_", "PROTON_USE_WINED3D", "NVPRESENT"];
            let vars: Vec<String> = text
                .lines()
                .filter(|l| keep.iter().any(|k| l.starts_with(k)) && !l.starts_with("LAST1_FG_LOG_FILE"))
                .map(|l| l.chars().take(160).collect())
                .collect();
            if !vars.is_empty() {
                let mut value = vars.join(semicolon());
                if value.chars().count() > 480 {
                    value = value.chars().take(479).collect::<String>() + "…";
                }
                report
                    .facts
                    .push((t("Dernier lancement : couches et mesure", "Last launch: layers and measurement"), value));
            }
        }

        // personal Signal desktop tweaks we carried over (hypr_overlay)
        if let Ok(text) = fs::read_to_string(crate::paths::user_config_dir().join("hypr/last1-panel-perso.lua")) {
            let lines: Vec<&str> =
                text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("--")).collect();
            if !lines.is_empty() {
                let mut value = lines.join(" ");
                if value.chars().count() > 480 {
                    value = value.chars().take(479).collect::<String>() + "…";
                }
                report.facts.push((
                    t("Bureau Signal : réglages perso repris", "Signal desktop: personal settings kept"),
                    value,
                ));
            }
        }

        if framegen::lsfg_installed(&crate::paths::data_home()) {
            report.facts.push((
                t("Lossless Scaling (lsfg-vk)", "Lossless Scaling (lsfg-vk)"),
                t(
                    "installé : génère des images dans les jeux qu'il vise",
                    "installed: generates frames in the games it targets",
                ),
            ));
        }

        report.text = crate::system::diagnostic::text(&report.facts, &report.checks, &report.sessions);
        report
    }

    /// Hands low latency back to the games, everywhere (perf check fix).
    pub fn reset_low_latency(&self) -> CoreResult<()> {
        self.update(|settings| {
            settings.games.global.low_latency = crate::games::profile::LowLatency::App;
            for game in settings.games.per_game.values_mut() {
                game.low_latency = crate::games::profile::LowLatency::App;
            }
            settings.games.per_game.retain(|_, game| *game != crate::games::profile::GameProfile::default());
        })
    }

    /// Puts a profile's colors (or defaults) on a screen: curves, then vibrance on
    /// NVIDIA screens. Skips whatever's already in place so the screen doesn't flicker.
    pub fn apply_colors(&self, output: &str, color: &ColorAdjust, vibrance: f64) -> CoreResult<()> {
        let state = self.color_state(output)?;
        if !state.adjust.approx_eq(color) {
            if let Some(reason) = state.color_unavailable {
                return Err(CoreError::message(format!("{output}{}{reason}", colon())));
            }
            self.set_color(output, color)?;
        }

        if state.vibrance_unavailable.is_none() && (state.vibrance - vibrance).abs() >= 0.5 {
            self.set_vibrance(output, vibrance)?;
        }
        Ok(())
    }

    /// Puts right what an older version of ours left wrong on the screens.
    pub fn repair_screens(&self) -> CoreResult<()> {
        match &self.display {
            Some(display) if !self.trial_pending() => {
                display.repair()?;
                if self.settings().main_screen_picked { display.send_games_to_main() } else { Ok(()) }
            }
            _ => Ok(()),
        }
    }

    /// At login and when a screen comes: reapply vibrance (lost on reboot), put
    /// ICC profiles back if they vanished (monitors.conf rewritten by
    /// go-to-linux, nwg-displays...). `playing`: only what doesn't reload or
    /// redraw anything, call it again once the game is over.
    pub fn apply_saved(&self, playing: bool) -> Vec<String> {
        // the screens are being changed right now
        if self.trial_pending() {
            return Vec::new();
        }
        let mut problems = Vec::new();
        let settings = self.settings();

        // mouse pointer (KWin keeps it, Hyprland too through its file, this is
        // for a mouse plugged in since)
        if let Err(error) = self.reapply_pointer(playing) {
            problems.push(error.to_string());
        }

        let gpus = self.gpus();
        for gpu in gpus.iter().filter(|g| g.vendor == Vendor::Nvidia) {
            let values = vibrance_values(&settings, gpu);
            let targets: Vec<String> =
                values.iter().filter(|(_, v)| vibrance::to_nvkms(**v) != 0).map(|(name, _)| name.clone()).collect();
            if !targets.is_empty()
                && let Err(error) =
                    vibrance::apply(self.exec.as_ref(), gpu, nvidia_index(&gpus, gpu), &values, &targets)
            {
                problems.push(error.to_string());
            }
        }

        if !playing {
            problems.extend(self.restore_colors());
        }
        problems
    }

    /// The ICC profiles that vanished, back on their screens, and ours made again
    /// if the desktop's new version doesn't show them the same way.
    pub fn restore_colors(&self) -> Vec<String> {
        let (Some(display), false) = (&self.display, self.trial_pending()) else { return Vec::new() };
        let mut problems = Vec::new();
        let settings = self.settings();
        // off or in HDR, a screen has no use for them
        let ready = |screen: &Output| screen.enabled && screen.hdr != Some(true);
        let screens = display.outputs().unwrap_or_default();
        for name in screens.iter().filter(|screen| ready(screen)).map(|screen| &screen.name) {
            let Some(saved) = settings.outputs.get(name).filter(|saved| !saved.color.is_neutral()) else { continue };
            let Ok(current) = display.profile(name) else { continue };
            let lost = match current.icc.as_deref() {
                Some(path) if self.is_ours(path) => {
                    !fs::read(path).is_ok_and(|bytes| icc::carries(&bytes, &saved.color, display.icc_transfer()))
                }
                // the player picked another profile since
                Some(_) => false,
                None => true,
            };
            if lost && let Err(error) = self.set_color(name, &saved.color) {
                problems.push(format!("{name}{}{error}", colon()));
            }
        }
        problems
    }
}

/// Color source to set when we drop our profile and don't know the old one:
/// sRGB, Plasma's default.
fn current_source_default(current: &ProfileState) -> Option<String> {
    current.source.as_ref().map(|_| "sRGB".to_string())
}

fn vibrance_values(settings: &Settings, gpu: &Gpu) -> BTreeMap<String, f64> {
    gpu.connectors
        .iter()
        .filter_map(|c| {
            let saved: &OutputSettings = settings.outputs.get(&c.name)?;
            Some((c.name.clone(), saved.vibrance?))
        })
        .collect()
}

/// Name of the last game we launched (Steam name, else its exe).
pub fn last_game_name() -> Option<String> {
    let steam = crate::games::steam::find_root(&crate::paths::home_dir());
    last_launch(&crate::paths::last_launch_file(), &crate::paths::game_logs_dir(), steam.as_deref()).map(|l| l.name)
}

/// Last game we launched (the cli writes the file on every launch): its Steam
/// name, and whether MangoHud wrote a log since.
fn last_launch(file: &Path, logs: &Path, steam: Option<&Path>) -> Option<crate::system::diagnostic::LastLaunch> {
    let text = fs::read_to_string(file).ok()?;
    let launched = fs::metadata(file).and_then(|m| m.modified()).ok()?;
    let app_id =
        text.lines().find_map(|line| line.strip_prefix("SteamAppId=")).and_then(|id| id.trim().parse::<u32>().ok());
    let name = steam
        .zip(app_id)
        .and_then(|(root, id)| crate::games::steam::installed_games(root).into_iter().find(|g| g.app_id == id))
        .map(|game| game.name)
        .or_else(|| {
            // not from Steam: the Windows exe in the command (last line)
            text.lines()
                .last()?
                .split_whitespace()
                .rev()
                .find(|arg| arg.to_ascii_lowercase().ends_with(".exe"))
                .map(|exe| Path::new(exe).file_name().map_or(exe.to_string(), |n| n.to_string_lossy().into_owned()))
        })
        .or_else(|| app_id.map(|id| format!("AppId {id}")))
        .unwrap_or_else(|| t("un jeu", "a game"));

    let logged = fs::read_dir(logs).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.path().extension().is_some_and(|ext| ext == "csv")
                && entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at >= launched)
        })
    });

    Some(crate::system::diagnostic::LastLaunch {
        name,
        seconds: std::time::SystemTime::now().duration_since(launched).unwrap_or_default().as_secs(),
        measured: text.lines().any(|line| line.starts_with("MANGOHUD_CONFIG=") && line.contains("autostart_log=1")),
        skipped: crate::games::measure::skipped_in_launch(&text),
        logged,
        shader_cache_mb: steam.zip(app_id).map(|(root, id)| {
            let bytes: u64 = crate::games::steam::libraries(root)
                .iter()
                .map(|library| dir_size(&library.join("steamapps/shadercache").join(id.to_string())))
                .sum();
            bytes / 1_000_000
        }),
    })
}

/// Size of a folder and everything in it, in bytes.
fn dir_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(_) => entry.metadata().map_or(0, |m| m.len()),
            Err(_) => 0,
        })
        .sum()
}

/// Card's index among NVIDIA cards (nvibrant's NVIDIA_GPU var).
fn nvidia_index(gpus: &[Gpu], gpu: &Gpu) -> usize {
    let mut nvidia: Vec<&Gpu> = gpus.iter().filter(|g| g.vendor == Vendor::Nvidia).collect();
    nvidia.sort_by(|a, b| a.pci_slot.cmp(&b.pci_slot));
    nvidia.iter().position(|g| g.card == gpu.card).unwrap_or(0)
}

fn safe_name(output: &str) -> String {
    output.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// 64-bit FNV-1a hash of the profile (lcms2 writes the time in it, so it's a new
/// file every change).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// Last session after which we lowered textures ("program<TAB>start").
fn lowered_file() -> PathBuf {
    crate::paths::cache_dir().join("textures-lowered.txt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::curve::Channel;
    use crate::display::model::tests::output;
    use std::sync::Mutex;

    /// Fake desktop, keeps the profile set on each output.
    struct FakeDisplay {
        profiles: Mutex<BTreeMap<String, ProfileState>>,
        hdr: bool,
        transfer: icc::Transfer,
    }

    impl DisplayBackend for FakeDisplay {
        fn features(&self) -> Features {
            Features { primary: true, bit_depths: vec![0, 8, 10], live_color: true, read_only: None }
        }
        fn icc_transfer(&self) -> icc::Transfer {
            self.transfer
        }
        fn outputs(&self) -> CoreResult<Vec<Output>> {
            let mut screen = output("DP-1", 0, 2560, 1440, 1.0);
            screen.hdr = Some(self.hdr);
            screen.icc_profile =
                Some(self.profiles.lock().unwrap().get("DP-1").and_then(|p| p.icc.clone()).unwrap_or_default());
            Ok(vec![screen])
        }
        fn apply(&self, _: &[OutputChange]) -> CoreResult<()> {
            Ok(())
        }
        fn profile(&self, output: &str) -> CoreResult<ProfileState> {
            Ok(self.profiles.lock().unwrap().get(output).cloned().unwrap_or_default())
        }
        fn set_profile(&self, output: &str, state: &ProfileState) -> CoreResult<()> {
            self.profiles.lock().unwrap().insert(output.to_string(), state.clone());
            Ok(())
        }
    }

    fn panel(dir: &Path, start: ProfileState, hdr: bool) -> Panel {
        Panel::with(
            Arc::new(crate::exec::FakeExec::new().without("nvibrant")),
            Desktop::Plasma,
            SysPaths { sys: dir.join("sys"), pci_ids: vec![] },
            dir.join("settings.json"),
            dir.join("icc"),
            Some(screen(start, hdr, icc::Transfer::Gamma22)),
        )
    }

    fn screen(profile: ProfileState, hdr: bool, transfer: icc::Transfer) -> Box<dyn DisplayBackend> {
        let profiles = Mutex::new(BTreeMap::from([("DP-1".to_string(), profile)]));
        Box::new(FakeDisplay { profiles, hdr, transfer })
    }

    /// The window's pages are flat: no "Hardware › Screen", no "In-game colors".
    fn assert_names_todays_pages(reason: &str) {
        for old in ["›", "Matériel", "Hardware", "Couleurs dans le jeu", "In-game colors"] {
            assert!(!reason.contains(old), "{reason}");
        }
    }

    fn icc_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.join("icc"))
            .map(|entries| entries.flatten().filter_map(|e| e.file_name().into_string().ok()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn color_profile_is_set_then_the_original_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let original = ProfileState { icc: Some("/home/j/calibration.icc".into()), source: Some("ICC".into()) };
        let panel = panel(dir.path(), original.clone(), false);

        let warm = ColorAdjust::all(Channel { brightness: 55.0, contrast: 50.0, gamma: 1.1 });
        panel.set_color("DP-1", &warm).unwrap();
        let first = panel.display().unwrap().profile("DP-1").unwrap();
        assert!(panel.is_ours(first.icc.as_deref().unwrap()));
        assert_eq!(first.source.as_deref(), Some("ICC"));
        assert_eq!(icc_files(dir.path()).len(), 1);

        let state = panel.color_state("DP-1").unwrap();
        assert_eq!(state.adjust, warm);
        assert_eq!(state.replaced_profile.as_deref(), Some("/home/j/calibration.icc"));
        assert_names_todays_pages(&state.vibrance_unavailable.unwrap());

        // new setting, new file, old one's gone
        let brighter = ColorAdjust::all(Channel { brightness: 60.0, contrast: 50.0, gamma: 1.1 });
        panel.set_color("DP-1", &brighter).unwrap();
        let second = panel.display().unwrap().profile("DP-1").unwrap();
        assert_ne!(first.icc, second.icc);
        assert_eq!(icc_files(dir.path()).len(), 1);

        // back to defaults: calibration profile restored, our files deleted
        panel.set_color("DP-1", &ColorAdjust::default()).unwrap();
        assert_eq!(panel.display().unwrap().profile("DP-1").unwrap(), original);
        assert!(icc_files(dir.path()).is_empty());
        assert!(panel.settings().outputs["DP-1"].previous_profile.is_none());
    }

    #[test]
    fn profile_colors_go_on_the_screen_once() {
        let dir = tempfile::tempdir().unwrap();
        let panel = panel(dir.path(), ProfileState::default(), false);
        let guide = ColorAdjust::all(Channel { brightness: 52.0, contrast: 47.0, gamma: 1.47 });
        panel.apply_colors("DP-1", &guide, 62.0).unwrap();
        let first = panel.display().unwrap().profile("DP-1").unwrap();
        assert_eq!(panel.settings().outputs["DP-1"].color, guide);
        // no vibrance (no NVIDIA card), the rest still applies
        assert_eq!(panel.settings().outputs["DP-1"].vibrance, None);
        // already in place, nothing redone
        panel.apply_colors("DP-1", &guide, 62.0).unwrap();
        assert_eq!(panel.display().unwrap().profile("DP-1").unwrap(), first);
        panel.apply_colors("DP-1", &ColorAdjust::default(), 50.0).unwrap();
        assert!(panel.settings().outputs["DP-1"].color.is_neutral());
    }

    #[test]
    fn hdr_blocks_color_curves() {
        let dir = tempfile::tempdir().unwrap();
        let panel = panel(dir.path(), ProfileState::default(), true);
        let reason = panel.color_state("DP-1").unwrap().color_unavailable.unwrap();
        assert!(reason.contains("HDR"));
        assert!(reason.contains(&t("la page Écran", "the Screen page")));
        assert_names_todays_pages(&reason);
    }

    #[test]
    fn colors_stay_off_an_hdr_screen_and_the_players_own_profile() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = panel(dir.path(), ProfileState::default(), false);
        panel.set_color("DP-1", &ColorAdjust::all(Channel { gamma: 1.2, ..Default::default() })).unwrap();
        let screen = |icc: Option<&str>, hdr| {
            let state = ProfileState { icc: icc.map(str::to_string), source: None };
            Some(screen(state, hdr, icc::Transfer::Gamma22))
        };
        let profile = |panel: &Panel| panel.display().unwrap().profile("DP-1").unwrap().icc;

        // a profile would turn HDR off
        panel.display = screen(None, true);
        assert!(panel.apply_saved(false).is_empty());
        assert_eq!(profile(&panel), None);
        // picked in Plasma since: it stays, and nothing says it was set aside
        panel.display = screen(Some("/home/j/calibration.icc"), false);
        assert!(panel.apply_saved(false).is_empty());
        assert_eq!(profile(&panel).as_deref(), Some("/home/j/calibration.icc"));
        assert_eq!(panel.color_state("DP-1").unwrap().replaced_profile, None);
        // new colors on top of it, then none: it's the one that comes back
        panel.set_color("DP-1", &ColorAdjust::all(Channel { gamma: 1.3, ..Default::default() })).unwrap();
        assert!(profile(&panel).is_some_and(|path| panel.is_ours(&path)));
        panel.set_color("DP-1", &ColorAdjust::default()).unwrap();
        assert_eq!(profile(&panel).as_deref(), Some("/home/j/calibration.icc"));
        panel.set_color("DP-1", &ColorAdjust::all(Channel { gamma: 1.2, ..Default::default() })).unwrap();
        // lost: back, but never during a game (the screen gets redrawn)
        panel.display = screen(None, false);
        assert!(panel.apply_saved(true).is_empty());
        assert_eq!(profile(&panel), None);
        assert!(panel.apply_saved(false).is_empty());
        assert!(profile(&panel).is_some_and(|path| panel.is_ours(&path)));
    }

    #[test]
    fn colors_are_made_again_for_a_new_desktop_version() {
        let dir = tempfile::tempdir().unwrap();
        let mut panel = panel(dir.path(), ProfileState::default(), false);
        panel.set_color("DP-1", &ColorAdjust::all(Channel { gamma: 1.2, ..Default::default() })).unwrap();
        let state = panel.display().unwrap().profile("DP-1").unwrap();
        assert!(panel.apply_saved(false).is_empty());
        assert_eq!(panel.display().unwrap().profile("DP-1").unwrap(), state, "still right: the screen isn't redrawn");

        panel.display = Some(screen(state.clone(), false, icc::Transfer::SrgbTable));
        assert!(panel.apply_saved(false).is_empty());
        let remade = panel.display().unwrap().profile("DP-1").unwrap();
        assert!(remade != state && panel.is_ours(remade.icc.as_deref().unwrap()));
        assert_eq!(icc_files(dir.path()).len(), 1);
    }

    #[test]
    fn login_restores_a_lost_profile() {
        let dir = tempfile::tempdir().unwrap();
        let panel = panel(dir.path(), ProfileState { icc: None, source: Some("sRGB".into()) }, false);
        let adjust = ColorAdjust::all(Channel { brightness: 50.0, contrast: 58.0, gamma: 1.0 });
        panel.set_color("DP-1", &adjust).unwrap();
        // another tool removed the profile
        panel.display().unwrap().set_profile("DP-1", &ProfileState::default()).unwrap();
        assert!(panel.apply_saved(false).is_empty());
        assert!(panel.display().unwrap().profile("DP-1").unwrap().icc.is_some_and(|p| panel.is_ours(&p)));
    }

    #[test]
    fn last_launch_is_named_and_checked_against_the_logs() {
        let dir = tempfile::tempdir().unwrap();
        let steam = dir.path().join("Steam");
        fs::create_dir_all(steam.join("steamapps")).unwrap();
        fs::write(
            steam.join("steamapps/appmanifest_1091500.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\t\"1091500\"\n\t\"name\"\t\t\"Cyberpunk 2077\"\n}\n",
        )
        .unwrap();
        let file = dir.path().join("last-launch.txt");
        let logs = dir.path().join("parties");
        fs::create_dir_all(&logs).unwrap();
        fs::write(
            &file,
            "SteamAppId=1091500\nMANGOHUD_CONFIG=autostart_log=1,log_interval=100\nmangohud /proton waitforexitandrun /jeu/bin/x64/Cyberpunk2077.exe\n",
        )
        .unwrap();
        let last = last_launch(&file, &logs, Some(&steam)).unwrap();
        assert_eq!((last.name.as_str(), last.measured, last.logged), ("Cyberpunk 2077", true, false));
        assert!(last.seconds < 60);
        // log written during the session
        fs::write(logs.join("Cyberpunk2077.exe_2026-10-19_20-00-00.csv"), "fps\n").unwrap();
        assert!(last_launch(&file, &logs, Some(&steam)).unwrap().logged);
        // game not in Steam: its exe
        assert_eq!(last_launch(&file, &logs, None).unwrap().name, "Cyberpunk2077.exe");
        assert!(last_launch(&dir.path().join("absent"), &logs, None).is_none());
        assert!(!last_launch(&file, &logs, None).unwrap().skipped);
        // session skipped on purpose (one in five): not measured, not missed either
        fs::write(
            &file,
            "SteamAppId=1091500\nLAST1_MEASURE=skipped (MangoHud 0.8.4)\n/proton waitforexitandrun /jeu/bin/x64/Cyberpunk2077.exe\n",
        )
        .unwrap();
        let last = last_launch(&file, &logs, None).unwrap();
        assert!(!last.measured && last.skipped);
    }

    #[test]
    fn same_profile_same_file_name() {
        assert_eq!(fnv1a(b"abc"), fnv1a(b"abc"));
        assert_ne!(fnv1a(b"abc"), fnv1a(b"abd"));
        assert_eq!(safe_name("DP-1"), "DP-1");
        assert_eq!(safe_name("Virtual 1"), "Virtual_1");
    }
}
