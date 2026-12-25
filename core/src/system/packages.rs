//! System packages (pacman: Arch, CachyOS): the ones with a newer version in the repos,
//! and the gpu drivers games need. The session service asks `checkupdates`
//! (pacman-contrib, no password, works on a copy of the package lists) every 6h and
//! keeps the result here. The diagnostic reads it right away, or falls back to
//! `pacman -Qu` (local lists, fresh after a `pacman -Syu`).

use crate::exec::Exec;
use crate::system::gpu::{Gpu, Vendor};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// Past this the kept list is too old, use `pacman -Qu`.
const FRESH: Duration = Duration::from_secs(24 * 3600);

/// Package names from `name old -> new` output.
fn names(output: &str) -> Vec<String> {
    output.lines().filter_map(|line| line.split_whitespace().next()).map(str::to_string).collect()
}

/// Packages with a newer version: the kept list if it's fresh, else rebuilt right now
/// with `checkupdates` (a few seconds, the service hasn't done it yet), else `pacman -Qu`.
pub fn upgradable(exec: &dyn Exec, cache: &Path) -> Vec<String> {
    let fresh = |cache: &Path| {
        fs::metadata(cache)
            .and_then(|m| m.modified())
            .is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() < FRESH)
    };

    if !fresh(cache) && exec.which("checkupdates").is_some() {
        refresh(exec, cache);
    }
    if fresh(cache)
        && let Ok(text) = fs::read_to_string(cache)
    {
        return names(&text);
    }
    exec.run("pacman", &["-Qu".into()]).map(|output| names(&output.stdout)).unwrap_or_default()
}

/// Rebuilds the kept list with `checkupdates` (exit 0: updates, 2: none,
/// anything else: failed, nothing kept).
pub fn refresh(exec: &dyn Exec, cache: &Path) {
    let Ok(output) = exec.run("checkupdates", &[]) else { return };
    if output.status == 0 || output.status == 2 {
        if let Some(dir) = cache.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(cache, if output.status == 0 { output.stdout.as_str() } else { "" });
    }
}

/// Gpu driver package (NVIDIA, or Mesa for AMD and Intel). Not firmware,
/// linux-firmware-nvidia isn't the driver.
pub fn is_driver(name: &str) -> bool {
    !name.starts_with("linux-firmware")
        && (name.starts_with("nvidia")
            || name.starts_with("lib32-nvidia")
            || name.contains("-nvidia")
            || ["mesa", "lib32-mesa", "vulkan-radeon", "lib32-vulkan-radeon", "vulkan-intel", "lib32-vulkan-intel"]
                .contains(&name))
}

/// Packages that change the desktop, kernel or driver, shown before a full update.
pub fn is_sensitive(name: &str) -> bool {
    (is_driver(name) && !name.starts_with("lib32-"))
        || ["hyprland", "plasma-desktop", "plasma-workspace", "kwin", "gnome-shell", "mutter", "systemd", "glibc"]
            .contains(&name)
        || (name.starts_with("linux") && !name.starts_with("linux-firmware") && !name.starts_with("linux-api"))
}

/// First NVIDIA chip the current driver runs (Turing, TU102); below it, the 580 branch or older.
const FIRST_TURING: u32 = 0x1e00;

/// Vulkan drivers games need (DXVK, VKD3D-Proton), 64 and 32 bit (Steam, 32-bit games),
/// for the cards actually in use. An igpu with no screen next to a dedicated card serves
/// neither desktop nor games (Ryzen 7000 Radeon that comes back on when CSM is off):
/// its driver wouldn't help and would just give games one more card to pick.
///
/// NVIDIA: only for a card the current driver runs (GTX 16, RTX 20 and later). Older ones
/// get theirs from CachyOS (the 580 branch, or the free driver): on them `nvidia-utils`
/// drives nothing, and keeps the free driver from loading, so no picture at the next start.
pub fn vulkan_packages(gpus: &[Gpu]) -> Vec<&'static str> {
    let dedicated = gpus.iter().any(|g| !g.integrated);
    let used: Vec<&Gpu> =
        gpus.iter().filter(|g| !dedicated || !g.integrated || g.connectors.iter().any(|c| c.connected)).collect();

    let mut packages = Vec::new();
    if used.iter().any(|g| g.vendor == Vendor::Nvidia && g.device_id >= FIRST_TURING) {
        packages.extend(["nvidia-utils", "lib32-nvidia-utils"]);
    }
    if used.iter().any(|g| g.vendor == Vendor::Amd) {
        packages.extend(["vulkan-radeon", "lib32-vulkan-radeon"]);
    }
    packages
}

/// The ones from `packages` that are missing: `pacman -T` (a package that provides
/// them counts, like a -git version or NVIDIA's 580 branch).
pub fn missing(exec: &dyn Exec, packages: &[&str]) -> Vec<String> {
    if packages.is_empty() {
        return Vec::new();
    }
    let args: Vec<String> = std::iter::once("-T".to_string()).chain(packages.iter().map(|p| p.to_string())).collect();
    exec.run("pacman", &args).map(|output| names(&output.stdout)).unwrap_or_default()
}

/// Installed version of a package (`595.58.03`, without the `-1` pkgrel).
pub fn installed_version(exec: &dyn Exec, package: &str) -> Option<String> {
    let output = exec.run("pacman", &["-Q".into(), package.into()]).ok().filter(|o| o.success())?;
    let version = output.stdout.split_whitespace().nth(1)?;
    let version = version.rsplit_once('-').map_or(version, |(v, _)| v);
    // maybe an epoch: `1:25.2.4`
    Some(version.rsplit_once(':').map_or(version, |(_, v)| v).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};

    fn card(vendor: Vendor, integrated: bool, screen: bool) -> Gpu {
        Gpu {
            card: "card1".into(),
            pci_slot: "0000:01:00.0".into(),
            vendor,
            vendor_id: 0,
            device_id: if vendor == Vendor::Nvidia { 0x2684 } else { 0 },
            name: None,
            driver: None,
            driver_version: None,
            boot_vga: screen,
            integrated,
            games: !integrated,
            connectors: vec![crate::system::gpu::Connector { name: "DP-1".into(), connected: screen }],
        }
    }

    #[test]
    fn vulkan_for_the_cards_in_use() {
        // Ryzen 7000 + RTX, CSM off: the integrated Radeon with no screen doesn't count
        let rtx = card(Vendor::Nvidia, false, true);
        assert_eq!(
            vulkan_packages(&[card(Vendor::Amd, true, false), rtx.clone()]),
            ["nvidia-utils", "lib32-nvidia-utils"]
        );
        // a screen on the igpu: it's in use, so is its driver
        assert_eq!(vulkan_packages(&[card(Vendor::Amd, true, true), rtx]).len(), 4);
        // only card in the PC (AMD laptop, panel off): always
        assert_eq!(vulkan_packages(&[card(Vendor::Amd, true, false)]), ["vulkan-radeon", "lib32-vulkan-radeon"]);
        // dedicated Radeon with no screen (compute, second screen unplugged): kept
        assert_eq!(vulkan_packages(&[card(Vendor::Amd, false, false), card(Vendor::Nvidia, false, true)]).len(), 4);
    }

    #[test]
    fn no_current_nvidia_driver_for_an_older_card() {
        let nvidia = |device_id| Gpu { device_id, ..card(Vendor::Nvidia, false, true) };
        // GTX 680, GTX 1080 Ti: the current driver would leave them without a picture
        for older in [0x1180, 0x1b06] {
            assert!(vulkan_packages(&[nvidia(older)]).is_empty(), "{older:#x}");
            assert_eq!(
                vulkan_packages(&[card(Vendor::Amd, true, true), nvidia(older)]),
                ["vulkan-radeon", "lib32-vulkan-radeon"]
            );
        }
        // GTX 1650, RTX 2080 Ti, RTX 5090, and an old card next to a recent one
        for recent in [0x1f82, 0x1e04, 0x2b85] {
            assert_eq!(vulkan_packages(&[nvidia(0x1b06), nvidia(recent)]).len(), 2, "{recent:#x}");
        }
    }

    #[test]
    fn upgradable_from_the_kept_list_or_pacman() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("updates.txt");
        let pacman = FakeExec::new().without("checkupdates").on("pacman", "mesa 1:25.2.3-1 -> 1:25.2.4-1\n");
        assert_eq!(upgradable(&pacman, &cache), ["mesa"]);
        // checkupdates: kept, then read back without pacman
        let check = FakeExec::new().on("checkupdates", "nvidia-utils 595.58.03-1 -> 600.10-1\nfirefox 1 -> 2\n");
        refresh(&check, &cache);
        assert_eq!(upgradable(&FakeExec::new().without("checkupdates"), &cache), ["nvidia-utils", "firefox"]);
        // no kept list: checkupdates right away
        let fresh = dir.path().join("fresh.txt");
        let check = FakeExec::new().on("checkupdates", "mesa 1 -> 2\n");
        assert_eq!(upgradable(&check, &fresh), ["mesa"]);
        // no updates (exit 2): empty list kept
        let none = FakeExec::new().on_args("checkupdates", &[], Output { status: 2, ..Default::default() });
        refresh(&none, &cache);
        assert!(upgradable(&FakeExec::new(), &cache).is_empty());
        // failed (no internet): old list stays
        let failed = FakeExec::new().on_args("checkupdates", &[], Output { status: 1, ..Default::default() });
        refresh(&failed, &cache);
        assert!(cache.exists());
    }

    #[test]
    fn driver_packages_and_versions() {
        assert!(is_driver("nvidia-utils") && is_driver("lib32-nvidia-utils") && is_driver("linux-cachyos-nvidia-open"));
        assert!(is_driver("mesa") && is_driver("lib32-vulkan-radeon"));
        assert!(!is_driver("firefox") && !is_driver("mesa-demos"));
        // firmware isn't the driver
        assert!(!is_driver("linux-firmware-nvidia") && !is_driver("linux-firmware"));
        assert!(is_sensitive("hyprland") && is_sensitive("linux") && is_sensitive("linux-zen"));
        assert!(is_sensitive("nvidia-utils") && !is_sensitive("lib32-nvidia-utils"));
        assert!(!is_sensitive("linux-firmware-nvidia") && !is_sensitive("firefox"));
        let exec = FakeExec::new()
            .on_args(
                "pacman",
                &["-Q", "nvidia-utils"],
                Output { status: 0, stdout: "nvidia-utils 595.58.03-2\n".into(), ..Default::default() },
            )
            .on_args(
                "pacman",
                &["-Q", "mesa"],
                Output { status: 0, stdout: "mesa 1:25.2.4-1\n".into(), ..Default::default() },
            )
            .on_args(
                "pacman",
                &["-T", "vulkan-radeon", "lib32-vulkan-radeon"],
                Output { status: 127, stdout: "lib32-vulkan-radeon\n".into(), ..Default::default() },
            );
        assert_eq!(installed_version(&exec, "nvidia-utils").as_deref(), Some("595.58.03"));
        assert_eq!(installed_version(&exec, "mesa").as_deref(), Some("25.2.4"));
        assert_eq!(missing(&exec, &["vulkan-radeon", "lib32-vulkan-radeon"]), ["lib32-vulkan-radeon"]);
    }
}
