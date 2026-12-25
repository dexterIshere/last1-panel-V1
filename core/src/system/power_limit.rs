//! Cpu power limit while gaming on AC: the long-term limit (PL1, RAPL) goes up to the
//! short one (PL2), like the Performance mode in vendor apps on Windows, and comes back
//! when the match ends. The cpu protects itself from heat anyway (it throttles at its
//! temp limit).
//!
//! RAPL files belong to root: the diagnostic button (Fix::CpuPowerLimit) hands them to
//! the player's account for good (tmpfiles, every boot), the session service does the rest.

use std::fs;
use std::path::{Path, PathBuf};

/// Cpu RAPL zones: MSR and MMIO, the lower of the two wins.
pub const ZONES: [&str; 2] = ["intel-rapl:0", "intel-rapl-mmio:0"];

fn read(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// A constraint's file by name (long_term, short_term).
fn constraint(zone: &Path, name: &str) -> Option<PathBuf> {
    (0..4).find_map(|i| {
        (fs::read_to_string(zone.join(format!("constraint_{i}_name"))).ok()?.trim() == name)
            .then(|| zone.join(format!("constraint_{i}_power_limit_uw")))
    })
}

/// A lifted limit: its file and old value (µW).
#[derive(Debug, Clone, PartialEq)]
pub struct Lifted {
    pub file: PathBuf,
    pub before: u64,
}

/// Long-term limits below the short one that this user can write.
fn liftable(sys: &Path) -> Vec<(PathBuf, u64, u64)> {
    ZONES
        .iter()
        .filter_map(|zone| {
            let zone = sys.join("class/powercap").join(zone);
            let long = constraint(&zone, "long_term")?;
            let short = read(&constraint(&zone, "short_term")?)?;
            let before = read(&long)?;
            let writable = fs::OpenOptions::new().write(true).open(&long).is_ok();
            (writable && before > 0 && short > before).then_some((long, before, short))
        })
        .collect()
}

/// A long-term limit sits below the short one, worth lifting for games.
pub fn held_back(sys: &Path) -> bool {
    ZONES.iter().any(|zone| {
        let zone = sys.join("class/powercap").join(zone);
        let long = constraint(&zone, "long_term").and_then(|f| read(&f));
        let short = constraint(&zone, "short_term").and_then(|f| read(&f));
        matches!((long, short), (Some(long), Some(short)) if long > 0 && short > long)
    })
}

/// Can this user write them (button already done)?
pub fn writable(sys: &Path) -> bool {
    ZONES.iter().any(|zone| {
        constraint(&sys.join("class/powercap").join(zone), "long_term")
            .is_some_and(|file| fs::OpenOptions::new().write(true).open(file).is_ok())
    })
}

/// Lifts the limits. Returns what to put back, saved in `state` first: if it can't be, the
/// limits don't move, nothing would bring them back once the service is gone.
pub fn lift(sys: &Path, state: &Path) -> Vec<Lifted> {
    let limits = liftable(sys);
    let text: String = limits.iter().map(|(file, before, _)| format!("{} {before}\n", file.display())).collect();
    if let Some(dir) = state.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if limits.is_empty() || fs::write(state, text).is_err() {
        return Vec::new();
    }
    limits
        .into_iter()
        .filter(|(file, _, short)| fs::write(file, short.to_string()).is_ok())
        .map(|(file, before, _)| Lifted { file, before })
        .collect()
}

/// Puts the old limits back (from `state`, after the service stopped).
pub fn restore(state: &Path) {
    let Ok(text) = fs::read_to_string(state) else { return };
    for line in text.lines() {
        if let Some((file, before)) = line.rsplit_once(' ') {
            let _ = fs::write(file, before);
        }
    }
    let _ = fs::remove_file(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(sys: &Path, name: &str, long: u64, short: u64) -> PathBuf {
        let zone = sys.join("class/powercap").join(name);
        fs::create_dir_all(&zone).unwrap();
        fs::write(zone.join("constraint_0_name"), "long_term\n").unwrap();
        fs::write(zone.join("constraint_0_power_limit_uw"), format!("{long}\n")).unwrap();
        fs::write(zone.join("constraint_1_name"), "short_term\n").unwrap();
        fs::write(zone.join("constraint_1_power_limit_uw"), format!("{short}\n")).unwrap();
        zone
    }

    #[test]
    fn long_term_limit_rises_to_the_short_one_then_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        let state = dir.path().join("state/power-limit.txt");
        assert!(!held_back(sys));
        // capped laptop: 45 W long term, 90 W peak, MMIO already high
        let msr = zone(sys, "intel-rapl:0", 45_000_000, 90_000_000);
        zone(sys, "intel-rapl-mmio:0", 90_000_000, 90_000_000);
        assert!(held_back(sys) && writable(sys));
        let lifted = lift(sys, &state);
        assert_eq!(lifted, [Lifted { file: msr.join("constraint_0_power_limit_uw"), before: 45_000_000 }]);
        assert_eq!(read(&msr.join("constraint_0_power_limit_uw")), Some(90_000_000));
        assert!(!held_back(sys));
        // match over (or service restarted): old limit comes back
        restore(&state);
        assert_eq!(read(&msr.join("constraint_0_power_limit_uw")), Some(45_000_000));
        assert!(!state.exists());
        restore(&state);
    }
}
