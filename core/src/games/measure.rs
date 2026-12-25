//! MangoHud logging of game runs: every run, except where it costs
//! the game something, then one in five.
//!
//! MangoHud up to 0.8.4 spawns a "mangohud-nvidia" thread per NVIDIA card NVML
//! sees (gpu.h, nvidia.cpp) and polls it every 25 ms (gpu_metrics_util.h,
//! METRICS_POLLING_PERIOD_MS), around ten calls each time once logging runs.
//! Seen on a tester's PC (i5-10400, RTX 2060, ARC Raiders CPU bound): 25.5% of
//! a core eaten inside the game process. No option for that period, fixed in
//! 0.8.5 (065cc9f, "nvidia: reduce polling frequency for slow metrics", in
//! v0.8.5-rc1). Those PCs only pay for it one run in five, and a game's
//! first run is always measured.

use crate::exec::Exec;
use crate::system::gpu::{Gpu, Vendor};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// MangoHud version, like (0, 8, 5).
pub type Version = (u32, u32, u32);

/// First version that polls NVIDIA cards without slowing the game, and logs
/// while hidden (no_display). See overlay.cpp, update_hud_info: it keeps going
/// until autostart_log has started the log.
pub const FIXED: Version = (0, 8, 5);

/// One run measured out of `EVERY` where measuring costs.
pub const EVERY: u32 = 5;

/// Line in the last launch file (paths::last_launch_file): "every", "1-in-5"
/// or "skipped" (run left out on purpose), then the MangoHud version.
pub const LAUNCH_KEY: &str = "LAST1_MEASURE";

/// The last launch was left out on purpose.
pub fn skipped_in_launch(text: &str) -> bool {
    text.lines().any(|line| {
        line.strip_prefix(LAUNCH_KEY)
            .and_then(|rest| rest.strip_prefix('='))
            .is_some_and(|value| value.starts_with("skipped"))
    })
}

/// "0.8.4", "v0.8.5-rc1", "0.8.5rc1", "v0.8.4-12-gabc": the first three
/// numbers (0.8.5-rc1 counts as 0.8.5).
pub fn parse_version(text: &str) -> Option<Version> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let mut parts = text[start..].split('.').map(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u32>().ok()
    });
    let major = parts.next()??;
    let minor = parts.next()??;
    Some((major, minor, parts.next().flatten().unwrap_or(0)))
}

/// Installed version. From the packages first (mangohud and lib32-mangohud,
/// oldest wins since a 32-bit game loads the lib32 one), else `mangohud --version`
/// (not Arch, or a -git build). Unknown: `None`.
pub fn installed_version(exec: &dyn Exec) -> Option<Version> {
    let mut versions: Vec<Version> = Vec::new();
    let mut package = false;
    // pacman -Q errors out if one is missing but still lists the others
    if let Ok(output) = exec.run("pacman", &["-Q".into(), "mangohud".into(), "lib32-mangohud".into()]) {
        for line in output.stdout.lines() {
            let mut words = line.split_whitespace();
            let (Some(name), Some(version)) = (words.next(), words.next()) else { continue };
            if name != "mangohud" && name != "lib32-mangohud" {
                continue;
            }
            // might have an epoch, like "1:0.8.4-1"
            let version = version.rsplit_once(':').map_or(version, |(_, v)| v);
            if let Some(version) = parse_version(version) {
                package |= name == "mangohud";
                versions.push(version);
            }
        }
    }
    if !package
        && let Ok(output) = exec.run("mangohud", &["--version".into()]).map(|o| o.stdout)
        && let Some(version) = output.lines().find_map(parse_version)
    {
        versions.push(version);
    }
    versions.into_iter().min()
}

/// Does this version log while hidden with no_display? Unknown: no.
pub fn hides_while_logging(version: Option<Version>) -> bool {
    version.is_some_and(|v| v >= FIXED)
}

/// Does measuring slow down games on this PC? Any NVIDIA card on the nvidia
/// driver (NVML), with MangoHud older than 0.8.5 or unknown.
pub fn costly(gpus: &[Gpu], version: Option<Version>) -> bool {
    !hides_while_logging(version)
        && gpus.iter().any(|gpu| gpu.vendor == Vendor::Nvidia && gpu.driver.as_deref().is_none_or(|d| d == "nvidia"))
}

/// What a game's turn goes by: its Steam id, else its own file. Not the
/// launcher, every game started through Proton, Wine or umu would share a turn.
pub fn turn_name(app_id: Option<u32>, command: &[String]) -> String {
    let game = command.iter().rfind(|arg| arg.to_lowercase().ends_with(".exe")).or(command.first());
    match app_id {
        Some(id) => id.to_string(),
        None => game.and_then(|path| path.rsplit(['/', '\\']).next()).unwrap_or_default().to_string(),
    }
}

/// Is this run of `game` measured? One in [`EVERY`], and always the first
/// one of a new game. Per-game counter lives in `file`.
pub fn take_turn(file: &Path, game: &str) -> bool {
    let mut counts: BTreeMap<String, u32> =
        fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let skipped = counts.get(game).copied();
    let measured = skipped.is_none_or(|n| n + 1 >= EVERY);
    counts.insert(game.to_string(), if measured { 0 } else { skipped.unwrap_or(0) + 1 });
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    // two games launched at once: each one writes a whole file
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    if let Ok(text) = serde_json::to_string(&counts)
        && fs::write(&temporary, text).is_ok()
        && fs::rename(&temporary, file).is_err()
    {
        let _ = fs::remove_file(&temporary);
    }
    measured
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};

    fn card(vendor: Vendor, driver: Option<&str>) -> Gpu {
        Gpu {
            card: "card1".into(),
            pci_slot: "0000:01:00.0".into(),
            vendor,
            vendor_id: 0,
            device_id: 0,
            name: None,
            driver: driver.map(str::to_string),
            driver_version: None,
            boot_vga: true,
            integrated: false,
            games: true,
            connectors: vec![],
        }
    }

    #[test]
    fn each_game_has_its_own_turn() {
        let name = |id, command: &str| turn_name(id, &command.split(' ').map(str::to_string).collect::<Vec<_>>());
        assert_eq!(name(Some(1091500), "/steam/proton waitforexitandrun /jeu/Cyberpunk2077.exe"), "1091500");
        assert_eq!(name(None, "/usr/share/proton waitforexitandrun /jeux/Alan/AlanWake2.EXE -dx12"), "AlanWake2.EXE");
        assert_eq!(name(None, r"umu-run C:\\Jeux\\Fortnite.exe"), "Fortnite.exe");
        assert_eq!(name(None, "/usr/bin/supertuxkart --fullscreen"), "supertuxkart");
    }

    #[test]
    fn versions_compare_with_release_candidates() {
        assert_eq!(parse_version("0.8.4"), Some((0, 8, 4)));
        assert_eq!(parse_version("v0.8.5-rc1"), Some((0, 8, 5)));
        assert_eq!(parse_version("0.8.5rc1"), Some((0, 8, 5)));
        assert_eq!(parse_version("v0.8.4-12-gabcdef"), Some((0, 8, 4)));
        assert_eq!(parse_version("0.8.4.r45.gabcdef"), Some((0, 8, 4)));
        assert_eq!(parse_version("0.9"), Some((0, 9, 0)));
        assert_eq!(parse_version("mangohud"), None);
        assert_eq!(parse_version("1"), None);
        assert!(!hides_while_logging(Some((0, 8, 4))));
        assert!(hides_while_logging(parse_version("v0.8.5-rc1")));
        assert!(hides_while_logging(Some((0, 10, 0))));
        assert!(hides_while_logging(Some((1, 0, 0))));
        // unknown: same as before 0.8.5
        assert!(!hides_while_logging(None));
    }

    #[test]
    fn installed_version_reads_the_packages_then_mangohud() {
        let found = |stdout: &str| Output { status: 0, stdout: stdout.into(), stderr: String::new() };
        let missing = |stdout: &str| Output { status: 1, stdout: stdout.into(), stderr: "absent".into() };
        // Arch, CachyOS
        let exec = FakeExec::new().on_output("pacman", found("mangohud 0.8.4-1\nlib32-mangohud 0.8.4-1\n"));
        assert_eq!(installed_version(&exec), Some((0, 8, 4)));
        assert_eq!(exec.calls()[0].1, ["-Q", "mangohud", "lib32-mangohud"]);
        assert!(!exec.calls().iter().any(|(program, _)| program == "mangohud"));
        // older 32-bit package: that's the one that counts
        let exec = FakeExec::new().on_output("pacman", found("mangohud 1:0.8.5-1\nlib32-mangohud 0.8.4-2\n"));
        assert_eq!(installed_version(&exec), Some((0, 8, 4)));
        // -git build (other package name) or not Arch: ask mangohud itself
        let exec =
            FakeExec::new().on_output("pacman", missing("")).on_output("mangohud", found("v0.8.5-rc1-23-g1234567\n"));
        assert_eq!(installed_version(&exec), Some((0, 8, 5)));
        // nothing readable: unknown
        let exec = FakeExec::new().without("pacman").on_output("mangohud", found("\n"));
        assert_eq!(installed_version(&exec), None);
    }

    #[test]
    fn skipped_launch_is_read_back() {
        assert!(skipped_in_launch("SteamAppId=1808500\nLAST1_MEASURE=skipped (MangoHud 0.8.4)\nmangohud jeu\n"));
        assert!(!skipped_in_launch("SteamAppId=1808500\nLAST1_MEASURE=1-in-5 (MangoHud 0.8.4)\n"));
        assert!(!skipped_in_launch("SteamAppId=1808500\nLAST1_MEASURE_X=skipped\n"));
        assert!(!skipped_in_launch("SteamAppId=1808500\n"));
    }

    #[test]
    fn measuring_costs_only_with_an_nvidia_card_and_an_old_mangohud() {
        let nvidia = [card(Vendor::Nvidia, Some("nvidia"))];
        assert!(costly(&nvidia, Some((0, 8, 4))));
        assert!(costly(&nvidia, None));
        assert!(!costly(&nvidia, Some((0, 8, 5))));
        // any NVIDIA card: MangoHud spawns a thread for each one
        let laptop = [card(Vendor::Amd, Some("amdgpu")), card(Vendor::Nvidia, Some("nvidia"))];
        assert!(costly(&laptop, Some((0, 8, 4))));
        let unknown_driver = [card(Vendor::Intel, Some("i915")), card(Vendor::Nvidia, None)];
        assert!(costly(&unknown_driver, Some((0, 8, 4))));
        // no NVML (nouveau): no thread, nothing changes
        assert!(!costly(&[card(Vendor::Nvidia, Some("nouveau"))], Some((0, 8, 4))));
        assert!(!costly(&[card(Vendor::Amd, Some("amdgpu"))], Some((0, 8, 4))));
        assert!(!costly(&[card(Vendor::Amd, Some("amdgpu"))], None));
    }

    #[test]
    fn one_game_in_five_measured_first_one_always() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("last1-panel/mesures.json");
        let turns: Vec<bool> = (0..11).map(|_| take_turn(&file, "1808500")).collect();
        assert_eq!(turns, [true, false, false, false, false, true, false, false, false, false, true]);
        // another game, never measured: its first run is
        assert!(take_turn(&file, "Cyberpunk2077.exe"));
        assert!(!take_turn(&file, "Cyberpunk2077.exe"));
        // first game's counter didn't move
        assert!(!take_turn(&file, "1808500"));
        assert!(
            !dir.path()
                .join("last1-panel")
                .read_dir()
                .unwrap()
                .flatten()
                .any(|e| { e.file_name().to_string_lossy().ends_with(".tmp") })
        );
        // unreadable state: start over, run measured
        fs::write(&file, "pas du json").unwrap();
        assert!(take_turn(&file, "1808500"));
    }
}
