//! The AppImage installs itself: download one file, open it once.
//! It copies itself to `~/.local/bin/last1-panel`, drops the icon and menu entry,
//! puts the game wrapper, nvibrant and vkBasalt in `~/.local/lib/last1-panel`
//! (plus the Vulkan layer for game colors), and enables the session service that
//! reapplies settings at login. Opening a newer AppImage later updates it all, an
//! older one just opens the installed version. No password needed.
//!
//! When the Arch package is installed (go-to-linux always installs it), Last1 Panel
//! lives in /usr/bin and the AppImage just hands over to it.

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Last1 Panel from the Arch package.
pub const SYSTEM_BINARY: &str = "/usr/bin/last1-panel";
const SERVICE: &str = "last1-panel-apply.service";
const ICON: &[u8] = include_bytes!("../icons/icon.png");
/// Same text as the package's menu entry and service.
const DESKTOP_ENTRY: &str = include_str!("../../packaging/last1-panel.desktop");
const SERVICE_UNIT: &str = include_str!("../../packaging/last1-panel-apply.service");
/// Vulkan layer manifest for game colors (vkBasalt).
const COLOR_LAYER: &str = include_str!("../../packaging/last1-panel-color.json");
/// Vulkan layer manifest for frame generation (framegen/).
const FRAMEGEN_LAYER: &str = include_str!("../../packaging/last1-panel-framegen.json");

/// Where files go. Same names as the package, so the user's menu entry and
/// icon win over the system ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub binary: PathBuf,
    /// `last1-panel-cli` next to it for the terminal (symlink to the game wrapper).
    pub command: PathBuf,
    pub desktop_entry: PathBuf,
    pub icon: PathBuf,
    /// Game wrapper, nvibrant and vkBasalt.
    pub lib: PathBuf,
    /// User systemd units.
    pub units: PathBuf,
    /// Vulkan layer for game colors.
    pub color_layer: PathBuf,
    /// Explicit Vulkan layer for frame generation (off until Last1 Panel turns it
    /// on for a game).
    pub framegen_layer: PathBuf,
}

impl Layout {
    pub fn for_user() -> Option<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())?;
        let xdg = |var: &str, fallback: &str| {
            std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback))
        };
        Some(Self::under(&home, &xdg("XDG_DATA_HOME", ".local/share"), &xdg("XDG_CONFIG_HOME", ".config")))
    }

    fn under(home: &Path, data: &Path, config: &Path) -> Self {
        Self {
            binary: home.join(".local/bin/last1-panel"),
            command: home.join(".local/bin/last1-panel-cli"),
            desktop_entry: data.join("applications/last1-panel.desktop"),
            icon: data.join("icons/hicolor/512x512/apps/last1-panel.png"),
            lib: home.join(".local/lib/last1-panel"),
            units: config.join("systemd/user"),
            color_layer: data.join("vulkan/implicit_layer.d").join(last1_panel_core::paths::COLOR_LAYER),
            framegen_layer: data.join("vulkan/explicit_layer.d").join(last1_panel_core::paths::FRAMEGEN_LAYER),
        }
    }

    pub fn cli(&self) -> PathBuf {
        self.lib.join("last1-panel-cli")
    }

    /// Which version is installed (its RELEASE).
    fn version(&self) -> PathBuf {
        self.lib.join("version")
    }

    fn unit(&self) -> PathBuf {
        self.units.join(SERVICE)
    }

    fn unit_link(&self) -> PathBuf {
        self.units.join("default.target.wants").join(SERVICE)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// First AppImage launch, Last1 Panel is now in the menu.
    Installed,
    /// A newer AppImage replaced the installed one.
    Updated,
    /// Already installed, nothing changed.
    UpToDate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub outcome: Outcome,
    /// Wrapper or service changed, so the service needs a restart.
    pub restart_service: bool,
}

/// The running AppImage and its mount dir, set by the AppImage runtime.
pub fn running_appimage() -> Option<(PathBuf, PathBuf)> {
    let file = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_file())?;
    let dir = std::env::var_os("APPDIR").map(PathBuf::from).filter(|p| p.is_absolute() && p.is_dir())?;
    Some((file, dir))
}

/// `appimage` (`version`) is an old download: a newer one is installed.
pub fn outdated(appimage: &Path, layout: &Layout, version: Option<&str>) -> bool {
    !same_file(appimage, &layout.binary)
        && layout.binary.is_file()
        && version
            .zip(fs::read_to_string(layout.version()).ok())
            .is_some_and(|(version, installed)| last1_panel_core::update::newer(&installed, version))
}

/// Installs or updates Last1 Panel from `appimage` (`version`), mounted at `appdir`.
pub fn integrate(appimage: &Path, appdir: &Path, layout: &Layout, version: Option<&str>) -> io::Result<Report> {
    let existed = layout.binary.is_file();
    let outcome = if sync_file(appimage, &layout.binary, 0o755)? {
        if existed { Outcome::Updated } else { Outcome::Installed }
    } else {
        Outcome::UpToDate
    };

    let mut restart_service = sync_file(&appdir.join("usr/bin/last1-panel-cli"), &layout.cli(), 0o755)?;
    sync_dir(&appdir.join("usr/lib/last1-panel/nvibrant"), &layout.lib.join("nvibrant"))?;

    sync_dir(&appdir.join("usr/lib/last1-panel/vkbasalt"), &layout.lib.join("vkbasalt"))?;
    let vkbasalt = layout.lib.join("vkbasalt/libvkbasalt.so");
    if vkbasalt.is_file() {
        write_if_changed(&layout.color_layer, layer_manifest(COLOR_LAYER, &vkbasalt).as_bytes())?;
    }

    sync_dir(&appdir.join("usr/lib/last1-panel/framegen"), &layout.lib.join("framegen"))?;
    let framegen = layout.lib.join("framegen/libVkLayer_last1_framegen.so");
    if framegen.is_file() {
        write_if_changed(&layout.framegen_layer, layer_manifest(FRAMEGEN_LAYER, &framegen).as_bytes())?;
    }

    if fs::read_link(&layout.command).ok() != Some(layout.cli()) {
        let _ = fs::remove_file(&layout.command);
        std::os::unix::fs::symlink(layout.cli(), &layout.command)?;
    }

    if write_if_changed(&layout.icon, ICON)? {
        icons_changed(&layout.icon);
    }
    write_if_changed(&layout.desktop_entry, desktop_entry(&layout.binary).as_bytes())?;
    restart_service |= write_if_changed(&layout.unit(), service_unit(&layout.cli()).as_bytes())?;

    let link = layout.unit_link();
    if fs::symlink_metadata(&link).is_err() {
        fs::create_dir_all(link.parent().expect("units dir"))?;
        std::os::unix::fs::symlink(format!("../{SERVICE}"), &link)?;
        restart_service = true;
    }

    write_if_changed(&layout.version(), version.unwrap_or_default().as_bytes())?;
    Ok(Report { outcome, restart_service })
}

/// Removes what the AppImage installed that would shadow the packaged Last1 Panel
/// (menu entry, icon, service, AppImage copy). The game wrapper stays, Steam
/// launch options may still point at it.
pub fn yield_to_package(layout: &Layout) -> io::Result<bool> {
    let mut removed = false;
    for path in [
        &layout.desktop_entry,
        &layout.icon,
        &layout.unit_link(),
        &layout.unit(),
        &layout.command,
        &layout.binary,
        &layout.color_layer,
        &layout.framegen_layer,
    ] {
        match fs::remove_file(path) {
            Ok(()) => removed = true,
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            Err(_) => {}
        }
    }
    Ok(removed)
}

fn desktop_entry(binary: &Path) -> String {
    // quoted per the desktop entry spec (spaces, quotes, `$`, `\`)
    let exec: String = binary
        .display()
        .to_string()
        .chars()
        .flat_map(|c| match c {
            '"' | '`' | '$' | '\\' => vec!['\\', c],
            c => vec![c],
        })
        .collect();
    DESKTOP_ENTRY.replace("\nExec=last1-panel\n", &format!("\nExec=\"{exec}\"\n"))
}

fn service_unit(cli: &Path) -> String {
    // quoted path, and `%` is a systemd specifier
    let path = cli.display().to_string().replace('%', "%%").replace('\\', "\\\\").replace('"', "\\\"");
    SERVICE_UNIT
        .replace("Enabled for every account by the package", "Enabled for this account by the AppImage")
        .replace("/usr/bin/last1-panel-cli", &format!("\"{path}\""))
}

/// The package manifest, pointed at the user's library.
fn layer_manifest(package_manifest: &str, library: &Path) -> String {
    let mut manifest: serde_json::Value = serde_json::from_str(package_manifest).expect("valid layer manifest");
    manifest["layer"]["library_path"] = library.display().to_string().into();
    serde_json::to_string_pretty(&manifest).expect("serializable manifest") + "\n"
}

fn same_file(a: &Path, b: &Path) -> bool {
    fs::canonicalize(a).ok().is_some_and(|a| fs::canonicalize(b).ok() == Some(a))
}

/// Copies `source` over `target` if they differ. True if copied.
fn sync_file(source: &Path, target: &Path, mode: u32) -> io::Result<bool> {
    if same_file(source, target) || (target.is_file() && same_content(source, target)?) {
        return Ok(false);
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    // copy next to it then rename: a running copy keeps running, and a failed
    // copy never leaves a broken file behind
    let temporary = target.with_extension("download");
    let _ = fs::remove_file(&temporary);
    let result = fs::copy(source, &temporary)
        .and_then(|_| fs::set_permissions(&temporary, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&temporary, target));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map(|()| true)
}

/// Makes `target` match `source` (files end up executable).
fn sync_dir(source: &Path, target: &Path) -> io::Result<()> {
    if !source.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(target)?;
    let mut names = Vec::new();
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            sync_file(&entry.path(), &target.join(entry.file_name()), 0o755)?;
            names.push(entry.file_name());
        }
    }

    for entry in fs::read_dir(target)? {
        let entry = entry?;
        if !names.contains(&entry.file_name()) && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Tells running programs the icon isn't the same: GTK (bars, menus) only looks at the date
/// of the theme's own folder (`hicolor`), three levels above, and shows the old one until
/// it restarts otherwise.
fn icons_changed(icon: &Path) {
    let theme = icon.ancestors().nth(3).and_then(|theme| fs::File::open(theme).ok());
    if let Some(theme) = theme
        && let Err(error) = theme.set_modified(std::time::SystemTime::now())
    {
        eprintln!("Last1 Panel: icon theme date: {error}");
    }
}

/// Writes `content` if it differs. True if written.
fn write_if_changed(path: &Path, content: &[u8]) -> io::Result<bool> {
    if fs::read(path).is_ok_and(|current| current == content) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, content)?;
    fs::rename(&temporary, path)?;
    Ok(true)
}

fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    if fs::metadata(a)?.len() != fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut left, mut right) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..read])?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake AppImage: the file and its mounted content.
    fn setup() -> (tempfile::TempDir, Layout, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let layout = Layout::under(&home, &home.join(".local/share"), &home.join(".config"));
        let appimage = dir.path().join("Téléchargements/Last1Panel_0.1.0.r9_amd64.AppImage");
        fs::create_dir_all(appimage.parent().unwrap()).unwrap();
        fs::write(&appimage, b"appimage v1").unwrap();

        let appdir = dir.path().join("mount");
        fs::create_dir_all(appdir.join("usr/bin")).unwrap();
        fs::create_dir_all(appdir.join("usr/lib/last1-panel/nvibrant")).unwrap();
        fs::create_dir_all(appdir.join("usr/lib/last1-panel/vkbasalt")).unwrap();
        fs::write(appdir.join("usr/lib/last1-panel/vkbasalt/libvkbasalt.so"), b"vkbasalt").unwrap();
        fs::create_dir_all(appdir.join("usr/lib/last1-panel/framegen")).unwrap();
        fs::write(appdir.join("usr/lib/last1-panel/framegen/libVkLayer_last1_framegen.so"), b"framegen").unwrap();
        fs::write(appdir.join("usr/bin/last1-panel-cli"), b"cli v1").unwrap();
        fs::write(appdir.join("usr/lib/last1-panel/nvibrant/nvibrant-570.86.16"), b"nv570").unwrap();
        (dir, layout, appimage, appdir)
    }

    #[test]
    fn installs_then_updates() {
        let (_dir, layout, appimage, appdir) = setup();
        let v1 = Some("0.1.0.r9");
        let report = integrate(&appimage, &appdir, &layout, v1).unwrap();
        assert_eq!(report, Report { outcome: Outcome::Installed, restart_service: true });
        assert_eq!(fs::read(&layout.binary).unwrap(), b"appimage v1");
        assert_eq!(fs::metadata(&layout.binary).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read(layout.cli()).unwrap(), b"cli v1");
        assert_eq!(fs::metadata(layout.cli()).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read(layout.lib.join("nvibrant/nvibrant-570.86.16")).unwrap(), b"nv570");
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(&layout.color_layer).unwrap()).unwrap();
        let library = layout.lib.join("vkbasalt/libvkbasalt.so");
        assert_eq!(manifest["layer"]["library_path"], library.display().to_string());
        assert_eq!(manifest["layer"]["enable_environment"]["LAST1_PANEL_COLOR"], "1");
        assert_eq!(fs::read(library).unwrap(), b"vkbasalt");

        // frame gen: explicit layer, off unless VK_LOADER_LAYERS_ENABLE
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(&layout.framegen_layer).unwrap()).unwrap();
        let library = layout.lib.join("framegen/libVkLayer_last1_framegen.so");
        assert_eq!(manifest["layer"]["library_path"], library.display().to_string());
        assert_eq!(manifest["layer"]["name"], "VK_LAYER_LAST1_framegen");
        assert!(manifest["layer"].get("enable_environment").is_none(), "explicit layer");
        assert_eq!(fs::read(library).unwrap(), b"framegen");
        assert_eq!(fs::read(&layout.icon).unwrap(), ICON);

        let entry = fs::read_to_string(&layout.desktop_entry).unwrap();
        assert!(entry.contains(&format!("\nExec=\"{}\"\n", layout.binary.display())));
        assert!(entry.contains("Icon=last1-panel") && entry.contains("Name=Last1 Panel"));
        let unit = fs::read_to_string(layout.unit()).unwrap();
        assert!(unit.contains(&format!("\nExecStart=\"{}\" watch\n", layout.cli().display())));
        assert!(unit.contains(&format!("\nExecStopPost=-\"{}\" give-back\n", layout.cli().display())));
        assert!(!unit.contains("/usr/bin"));
        assert_eq!(fs::read_link(layout.unit_link()).unwrap(), PathBuf::from("../last1-panel-apply.service"));
        assert_eq!(fs::read(&layout.command).unwrap(), b"cli v1", "terminal command");

        // opened again, or launched from the menu (the installed copy is its own source)
        assert_eq!(
            integrate(&appimage, &appdir, &layout, v1).unwrap(),
            Report { outcome: Outcome::UpToDate, restart_service: false }
        );
        assert_eq!(integrate(&layout.binary, &appdir, &layout, v1).unwrap().outcome, Outcome::UpToDate);

        // new version: AppImage, wrapper and nvibrant get replaced
        fs::write(&appimage, b"appimage v2").unwrap();
        fs::write(appdir.join("usr/bin/last1-panel-cli"), b"cli v2").unwrap();
        fs::remove_file(appdir.join("usr/lib/last1-panel/nvibrant/nvibrant-570.86.16")).unwrap();
        fs::write(appdir.join("usr/lib/last1-panel/nvibrant/nvibrant-580.76.05"), b"nv580").unwrap();
        assert_eq!(
            integrate(&appimage, &appdir, &layout, Some("0.1.0.r10")).unwrap(),
            Report { outcome: Outcome::Updated, restart_service: true }
        );
        assert_eq!(fs::read(&layout.binary).unwrap(), b"appimage v2");
        assert_eq!(fs::read(layout.cli()).unwrap(), b"cli v2");
        assert!(!layout.lib.join("nvibrant/nvibrant-570.86.16").exists());
        assert!(layout.lib.join("nvibrant/nvibrant-580.76.05").is_file());
    }

    /// A new logo shows in the bar without logging out: the theme's folder gets a new date,
    /// only when the icon really changed.
    #[test]
    fn a_new_icon_is_announced() {
        let (_dir, layout, appimage, appdir) = setup();
        integrate(&appimage, &appdir, &layout, None).unwrap();
        let theme = layout.icon.ancestors().nth(3).unwrap();
        assert!(theme.ends_with("icons/hicolor"));
        let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let date = || fs::metadata(theme).unwrap().modified().unwrap();
        let age = || fs::File::open(theme).unwrap().set_modified(long_ago).unwrap();

        age();
        integrate(&appimage, &appdir, &layout, None).unwrap();
        assert_eq!(date(), long_ago);

        fs::write(&layout.icon, b"old logo").unwrap();
        age();
        integrate(&appimage, &appdir, &layout, None).unwrap();
        assert!(date() > long_ago);
        assert_eq!(fs::read(&layout.icon).unwrap(), ICON);
    }

    /// An AppImage from months ago, opened again from the downloads.
    #[test]
    fn an_old_download_opens_the_installed_version() {
        let (_dir, layout, appimage, appdir) = setup();
        let outdated = |appimage: &Path, version: &str| outdated(appimage, &layout, Some(version));
        assert!(!outdated(&appimage, "0.1.0.r9"), "nothing installed yet");
        integrate(&appimage, &appdir, &layout, Some("0.1.0.r10")).unwrap();
        assert!(outdated(&appimage, "0.1.0.r9"));
        assert!(!outdated(&appimage, "0.1.0.r10") && !outdated(&appimage, "0.1.0.r11"));
        // the installed copy never sends to itself, whatever it's marked as (go-to-linux swaps it too)
        assert!(!outdated(&layout.binary, "0.1.0.r9"));

        // installed by a version that didn't say which, or built here: replaced as before
        fs::remove_file(layout.version()).unwrap();
        assert!(!outdated(&appimage, "0.1.0.r9"));
        integrate(&appimage, &appdir, &layout, None).unwrap();
        assert!(!outdated(&appimage, "0.1.0.r9"));
        assert!(!super::outdated(&appimage, &layout, None));
    }

    #[test]
    fn package_takes_over() {
        let (_dir, layout, appimage, appdir) = setup();
        integrate(&appimage, &appdir, &layout, None).unwrap();
        assert!(yield_to_package(&layout).unwrap());
        for path in [
            &layout.binary,
            &layout.command,
            &layout.desktop_entry,
            &layout.icon,
            &layout.unit(),
            &layout.unit_link(),
            &layout.color_layer,
        ] {
            assert!(fs::symlink_metadata(path).is_err(), "{} still there", path.display());
        }
        // wrapper stays for Steam launch options already written
        assert!(layout.cli().is_file());
        assert!(appimage.is_file(), "downloaded file is left alone");
        assert!(!yield_to_package(&layout).unwrap());
    }

    #[test]
    fn paths_are_quoted() {
        let entry = desktop_entry(Path::new("/home/a b/$x/last1\"panel"));
        assert!(entry.contains(r#"Exec="/home/a b/\$x/last1\"panel""#));
        let unit = service_unit(Path::new("/home/a b/100%/last1-panel-cli"));
        assert!(unit.contains(r#"ExecStart="/home/a b/100%%/last1-panel-cli" watch"#));
        assert!(
            layer_manifest(COLOR_LAYER, Path::new("/home/a\"b/libvkbasalt.so"))
                .contains(r#""library_path": "/home/a\"b/libvkbasalt.so""#)
        );
    }
}
