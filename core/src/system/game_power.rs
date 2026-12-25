//! Extra power during a game on AC, like the vendor apps on Windows: cpu power limit
//! (power_limit.rs), and cpu Boost, gpu High and max fans on Razer laptops (razer.rs).
//! Decided when a game starts, then again when the charger comes or goes. What was there
//! before is kept in files, so it comes back even if the service died mid-game.

use crate::system::{game_context, power_limit, razer};
use std::fs;
use std::path::{Path, PathBuf};

pub struct GamePower {
    sys: PathBuf,
    /// Match contexts (game_context.rs).
    logs: PathBuf,
    /// Cpu limits and Razer mode from before the game.
    limits: PathBuf,
    razer_mode: PathBuf,
    pub laptop: Option<razer::Laptop>,
    /// Why the Razer controller refused, for the match report.
    pub razer_error: Option<String>,
    /// What the running game got: plugged in or not. None between games.
    plugged: Option<bool>,
}

impl GamePower {
    /// Puts back what a service stopped mid-game left behind.
    pub fn new(sys: &Path, dev: &Path, logs: &Path, limits: &Path, razer_mode: &Path) -> Self {
        let mut power = Self {
            sys: sys.into(),
            logs: logs.into(),
            limits: limits.into(),
            razer_mode: razer_mode.into(),
            laptop: razer::find(sys, dev),
            razer_error: None,
            plugged: None,
        };
        power.give_back();
        power
    }

    /// Called all along a game. Only does something when it starts and when the charger
    /// comes or goes.
    pub fn follow(&mut self) {
        let plugged = !game_context::on_battery(&self.sys);
        if self.plugged == Some(plugged) {
            return;
        }
        self.give_back();
        self.plugged = Some(plugged);
        if !plugged {
            return;
        }

        // no extra power for a cpu that was already overheating last match, it'd just
        // throttle harder
        if !game_context::overheated_last_time(&self.logs) {
            power_limit::lift(&self.sys, &self.limits);
        }
        if let Some(laptop) = self.laptop.as_ref().filter(|laptop| razer::writable(laptop)) {
            // still there: the old mode didn't come back last time, that's the one to keep
            if !self.razer_mode.exists() {
                let before = razer::mode(laptop).unwrap_or(razer::BALANCED);
                let _ = fs::write(&self.razer_mode, before.to_string());
            }
            self.razer_error = razer::boost(laptop).err().map(|error| error.to_string());
        }
    }

    /// Everything back like before the game.
    pub fn give_back(&mut self) {
        self.plugged = None;
        self.razer_error = None;
        power_limit::restore(&self.limits);
        if let (Some(laptop), Ok(text)) = (&self.laptop, fs::read_to_string(&self.razer_mode)) {
            let mode = text.trim().parse().unwrap_or(razer::BALANCED);
            if razer::restore(laptop, mode).is_ok() {
                let _ = fs::remove_file(&self.razer_mode);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::game_context::GameContext;

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    const LIMIT: &str = "sys/class/powercap/intel-rapl:0/constraint_0_power_limit_uw";

    /// Laptop capped at 45 W, 90 W peak, on its charger.
    fn laptop() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let zone = dir.path().join("sys/class/powercap/intel-rapl:0");
        write(zone.join("constraint_0_name"), "long_term\n");
        write(dir.path().join(LIMIT), "45000000\n");
        write(zone.join("constraint_1_name"), "short_term\n");
        write(zone.join("constraint_1_power_limit_uw"), "90000000\n");
        write(dir.path().join("sys/class/power_supply/BAT0/type"), "Battery\n");
        charger(dir.path(), true);
        fs::create_dir_all(dir.path().join("logs")).unwrap();
        dir
    }

    fn charger(dir: &Path, online: bool) {
        write(dir.join("sys/class/power_supply/ACAD/type"), "Mains\n");
        write(dir.join("sys/class/power_supply/ACAD/online"), if online { "1\n" } else { "0\n" });
    }

    /// The session service starting on this PC.
    fn service(dir: &Path) -> GamePower {
        let state = dir.join("state");
        GamePower::new(
            &dir.join("sys"),
            &dir.join("dev"),
            &dir.join("logs"),
            &state.join("limits.txt"),
            &state.join("razer.txt"),
        )
    }

    /// Cpu limit right now (W).
    fn limit(dir: &Path) -> u32 {
        fs::read_to_string(dir.join(LIMIT)).unwrap().trim().parse::<u32>().unwrap() / 1_000_000
    }

    #[test]
    fn full_power_follows_the_game_and_the_charger() {
        let pc = laptop();
        let mut power = service(pc.path());
        assert_eq!(limit(pc.path()), 45);
        power.follow();
        assert_eq!(limit(pc.path()), 90);
        // charger out mid-game, then back
        charger(pc.path(), false);
        power.follow();
        assert_eq!(limit(pc.path()), 45);
        charger(pc.path(), true);
        power.follow();
        assert_eq!(limit(pc.path()), 90);
        power.give_back();
        assert_eq!(limit(pc.path()), 45);

        // service killed mid-game: the next one puts it back
        power.follow();
        assert_eq!(limit(pc.path()), 90);
        service(pc.path());
        assert_eq!(limit(pc.path()), 45);
    }

    #[test]
    fn cpu_overheating_last_match_gets_no_extra_power() {
        let pc = laptop();
        let logs = pc.path().join("logs");
        let hot = GameContext { samples: 40, cpu_thermal_throttles: 812, ..Default::default() };
        game_context::save(&logs.join("ARC_2026-12-24_21-04-33.csv"), &hot);
        let mut power = service(pc.path());
        power.follow();
        assert_eq!(limit(pc.path()), 45);
        // the running match has its own context after a minute, still cool: nothing moves
        // mid-game
        let cool = GameContext { samples: 60, ..Default::default() };
        game_context::save(&logs.join("ARC_2026-12-25_20-00-00.csv"), &cool);
        power.follow();
        assert_eq!(limit(pc.path()), 45);
        // it stayed cool to the end: full power for the next one
        power.give_back();
        power.follow();
        assert_eq!(limit(pc.path()), 90);
    }
}
