//! Last1 Panel window. The Svelte UI calls the commands in `commands.rs`,
//! which hand off to the core crate (last1-panel-core).

mod commands;
mod install;
mod pictures;

use install::{Layout, Outcome};
use last1_panel_core::exec::{Exec, SystemExec};
use last1_panel_core::i18n::t;
use last1_panel_core::panel::Panel;
use last1_panel_core::system::gpu::{self, SysPaths, Vendor};
use last1_panel_core::update::RELEASE;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::sync::Arc;
use tauri::Manager;

pub fn run() {
    last1_panel_core::i18n::init_from_env();

    // update from the session service: the new AppImage installs itself
    // (game wrapper, nvibrant), no window
    if std::env::args().nth(1).as_deref() == Some("--integrate") {
        std::process::exit(integrate_only());
    }
    if install::running_appimage().is_some() && Path::new(install::SYSTEM_BINARY).is_file() {
        hand_over_to_package();
    }
    if let (Some((appimage, _)), Some(layout)) = (install::running_appimage(), Layout::for_user())
        && install::outdated(&appimage, &layout, RELEASE)
    {
        let error = open_instead(&layout.binary);
        eprintln!("Last1 Panel: {}: {error}", layout.binary.display());
    }

    // WebKitGTK shows a blank window on NVIDIA + Wayland when it shares
    // frames over DMA-BUF, so fall back to the classic renderer
    let nvidia = gpu::detect(&SysPaths::default()).iter().any(|g| g.vendor == Vendor::Nvidia);
    if nvidia && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // SAFETY: no other thread exists yet (start of main).
        unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
    }

    let result = tauri::Builder::default()
        // one window only, opening it again brings the first one back
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .setup(|app| {
            app.manage(Arc::new(Panel::system()));
            install_then_wake();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::system_info,
            commands::set_language,
            commands::outputs,
            commands::apply_outputs,
            commands::try_outputs,
            commands::confirm_outputs,
            commands::color_state,
            commands::set_color,
            commands::set_vibrance,
            commands::gpu_devices,
            commands::gpu_stats,
            commands::gpu_tuning,
            commands::gpu_try,
            commands::gpu_confirm,
            commands::enable_lact,
            commands::games,
            pictures::game_cover,
            pictures::game_scene,
            pictures::clip_picture,
            commands::save_game_settings,
            commands::set_wrapped,
            commands::color_profiles,
            commands::save_color_profile,
            commands::delete_color_profile,
            commands::apply_color_profile,
            commands::set_tray,
            commands::link_game_color,
            commands::close_steam_and_wrap,
            commands::performance_report,
            commands::performance_fix,
            commands::update_available,
            commands::install_update,
            commands::quit,
            commands::shader_precache,
            commands::speed_up_shaders,
            commands::news,
            commands::dismiss_news,
            commands::clips_state,
            commands::set_clips,
            commands::install_clips,
            commands::open_clip,
            commands::open_vice,
            commands::delete_clip,
            commands::mouse_state,
            commands::set_pointer,
            commands::set_mouse_hardware,
            commands::install_ratbag,
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("Last1 Panel: failed to start: {error}");
        std::process::exit(1);
    }
}

/// Launched from the AppImage while the package is installed (go-to-linux).
/// Removes what the AppImage put in place, then execs the packaged binary
/// with the AppImage env stripped.
fn hand_over_to_package() -> ! {
    if let Some(layout) = Layout::for_user() {
        match install::yield_to_package(&layout) {
            Ok(true) => restart_service(),
            Ok(false) => {}
            Err(error) => eprintln!("Last1 Panel: couldn't remove AppImage files: {error}"),
        }
    }

    let error = open_instead(Path::new(install::SYSTEM_BINARY));
    eprintln!("Last1 Panel: {} not found: {error}", install::SYSTEM_BINARY);
    std::process::exit(1);
}

/// Turns into the Last1 Panel installed there, without this AppImage's env. Only comes
/// back if it can't start.
fn open_instead(program: &Path) -> std::io::Error {
    let mut command = std::process::Command::new(program);
    command.args(std::env::args_os().skip(1));
    last1_panel_core::exec::without_appimage_env(&mut command);
    command.exec()
}

/// In the background, so the window isn't held up: the AppImage installs itself, then the
/// session service starts if it's stopped.
fn install_then_wake() {
    let spawned = std::thread::Builder::new().name("last1-panel-install".into()).spawn(|| {
        integrate_appimage();
        wake_service(&SystemExec::default());
    });
    if let Err(error) = spawned {
        eprintln!("Last1 Panel: couldn't start the install: {error}");
    }
}

/// Installs or updates the AppImage for the user (menu entry, game wrapper,
/// session service).
fn integrate_appimage() {
    let (Some((appimage, appdir)), Some(layout)) = (install::running_appimage(), Layout::for_user()) else {
        return;
    };
    if install::outdated(&appimage, &layout, RELEASE) {
        return;
    }
    match install::integrate(&appimage, &appdir, &layout, RELEASE) {
        Ok(report) => {
            if report.restart_service {
                restart_service();
            }
            if report.outcome == Outcome::Installed {
                notify(&t(
                    "Last1 Panel est installé : il est dans le menu des applications, et vos réglages reviennent à chaque connexion.",
                    "Last1 Panel is installed: it's in the applications menu, and your settings come back at every login.",
                ));
            }
        }
        Err(error) => eprintln!("Last1 Panel: install failed: {error}"),
    }
}

/// `last1-panel --integrate`: install only, exits 0 on success.
/// The service that ran it restarts itself afterwards.
fn integrate_only() -> i32 {
    let (Some((appimage, appdir)), Some(layout)) = (install::running_appimage(), Layout::for_user()) else {
        eprintln!("Last1 Panel: --integrate only works from the AppImage");
        return 2;
    };
    match install::integrate(&appimage, &appdir, &layout, RELEASE) {
        Ok(report) => {
            if report.restart_service {
                systemctl(&SystemExec::default(), &["daemon-reload"]);
            }
            0
        }
        Err(error) => {
            eprintln!("Last1 Panel: install failed: {error}");
            1
        }
    }
}

/// Reloads and restarts the session service (new wrapper, or the package's one).
pub(crate) fn restart_service() {
    let exec = SystemExec::default();
    systemctl(&exec, &["daemon-reload"]);
    systemctl(&exec, &["restart", "last1-panel-apply.service"]);
}

/// Stops the session service (the tray icon goes away). It's back when the window opens
/// again (`wake_service`), or on next login.
pub(crate) fn stop_service() {
    systemctl(&SystemExec::default(), &["--no-block", "stop", "last1-panel-apply.service"]);
}

/// Starts the session service if it's stopped, does nothing otherwise. "Quit" stops it, and
/// without it there's no tray icon, no clip key, and a replugged screen loses its settings.
fn wake_service(exec: &dyn Exec) {
    systemctl(exec, &["--no-block", "start", "last1-panel-apply.service"]);
}

fn systemctl(exec: &dyn Exec, args: &[&str]) {
    let args: Vec<String> = ["--user"].iter().chain(args).map(|arg| arg.to_string()).collect();
    if let Err(error) = exec.run_ok("systemctl", &args) {
        eprintln!("Last1 Panel: systemctl {}: {error}", args.join(" "));
    }
}

fn notify(message: &str) {
    let args = ["--app-name=Last1 Panel", "--icon=last1-panel", "Last1 Panel", message].map(String::from);
    let _ = SystemExec::default().run("notify-send", &args);
}

#[cfg(test)]
mod tests {
    use super::*;
    use last1_panel_core::exec::FakeExec;

    /// "Quit" stops the service: opening the window again brings it back, tray icon
    /// included. `start` leaves a running one alone (`restart` would cut a game's clips).
    #[test]
    fn opening_the_window_wakes_the_service() {
        let exec = FakeExec::new().on("systemctl", "");
        wake_service(&exec);
        let expected = ["--user", "--no-block", "start", "last1-panel-apply.service"].map(String::from).to_vec();
        assert_eq!(exec.calls(), [("systemctl".to_string(), expected)]);
    }
}
