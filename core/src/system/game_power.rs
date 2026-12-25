//! What the running game gets from the pc, measured or not:
//! - on AC, extra power, like the vendor apps on Windows: cpu power limit
//!   (power_limit.rs), and cpu Boost, gpu High and max fans on Razer laptops (razer.rs).
//!   Decided when a game starts, then again when the charger comes or goes;
//! - ahead of the apps next to it, Discord, the browser: more cpu than them
//!   (background_cpu.rs), and their memory when the pc runs out (background_memory.rs).
//!
//! What was there before is kept in files, so it comes back even if the service stops
//! mid-game (`last1-panel-cli give-back`, last1-panel-apply.service).

use crate::system::{background_cpu, background_memory, game_context, power_limit, razer};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Apps come and go during a game.
const APPS_EVERY: Duration = Duration::from_secs(60);
/// Squeezing their memory costs a bit of cpu.
const SQUEEZE_EVERY: Duration = Duration::from_secs(600);

pub struct GamePower {
    sys: PathBuf,
    proc_dir: PathBuf,
    /// Match contexts (game_context.rs).
    logs: PathBuf,
    /// Cpu limits, Razer mode and apps' cpu shares from before the game.
    limits: PathBuf,
    razer_mode: PathBuf,
    shares: PathBuf,
    /// The player's apps in systemd (`user@1000.service`).
    user_group: Option<PathBuf>,
    pub laptop: Option<razer::Laptop>,
    /// Why the Razer controller refused, for the match report.
    pub razer_error: Option<String>,
    /// What the running game got: plugged in or not. None between games.
    plugged: Option<bool>,
    apps_at: Option<Instant>,
    squeezed_at: Option<Instant>,
    /// Memory taken from each app during this game (bytes), for the match report.
    pub squeezed: BTreeMap<&'static str, u64>,
}

impl GamePower {
    /// Puts back what a service stopped mid-game left behind. `root`: `/`, a fake pc in
    /// tests. `state`: where what was there before is kept.
    pub fn new(root: &Path, logs: &Path, state: &Path) -> Self {
        let (sys, proc_dir) = (root.join("sys"), root.join("proc"));
        let our_group = fs::read_to_string(proc_dir.join("self/cgroup")).unwrap_or_default();
        let mut power = Self {
            logs: logs.into(),
            limits: state.join("power-limit.txt"),
            razer_mode: state.join("razer-mode.txt"),
            shares: state.join("background-cpu.txt"),
            user_group: background_memory::user_root(&our_group, &sys.join("fs/cgroup")),
            laptop: razer::find(&sys, &root.join("dev")),
            razer_error: None,
            plugged: None,
            apps_at: None,
            squeezed_at: None,
            squeezed: BTreeMap::new(),
            sys,
            proc_dir,
        };
        power.give_back();
        power
    }

    /// Called all along a game, every few seconds.
    pub fn follow(&mut self) {
        self.follow_charger();
        if self.apps_at.is_none_or(|at| at.elapsed() >= APPS_EVERY) {
            self.apps_at = Some(Instant::now());
            self.put_apps_behind();
        }
    }

    fn follow_charger(&mut self) {
        let plugged = !game_context::on_battery(&self.sys);
        if self.plugged == Some(plugged) {
            return;
        }
        self.give_power_back();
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

    fn put_apps_behind(&mut self) {
        let Some(user) = &self.user_group else { return };
        let apps = background_memory::groups(user, &self.proc_dir);
        let meminfo = fs::read_to_string(self.proc_dir.join("meminfo")).unwrap_or_default();
        if background_memory::memory_tight(&meminfo) && self.squeezed_at.is_none_or(|at| at.elapsed() >= SQUEEZE_EVERY)
        {
            self.squeezed_at = Some(Instant::now());
            for (app, bytes) in background_memory::compress(&apps) {
                *self.squeezed.entry(app).or_default() += bytes;
            }
        }
        if let Some(game) = background_cpu::game_group(&self.proc_dir, &self.sys.join("fs/cgroup")) {
            background_cpu::yield_to_game(user, &game, &apps, &self.shares);
        }
    }

    /// Everything back like before the game.
    pub fn give_back(&mut self) {
        self.give_power_back();
        background_cpu::restore(&self.shares);
        self.apps_at = None;
        self.squeezed_at = None;
        self.squeezed.clear();
    }

    fn give_power_back(&mut self) {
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
    use crate::games::running::tests::process;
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
        GamePower::new(dir, &dir.join("logs"), &dir.join("state"))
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

    const APPS: &str = "user.slice/user-1000.slice/user@1000.service/app.slice";

    /// App running in its own systemd group, like on Plasma.
    fn app(pc: &Path, pid: u32, group: &str, comm: &str, args: &[&str]) {
        write(process(&pc.join("proc"), pid, comm, args).join("cgroup"), &format!("0::/{APPS}/{group}\n"));
        let group = pc.join("sys/fs/cgroup").join(APPS).join(group);
        write(group.join("cgroup.procs"), &format!("{pid}\n"));
        write(group.join("cpu.weight"), "100\n");
        write(group.join("memory.current"), "1073741824\n");
        write(group.join("memory.reclaim"), "");
    }

    #[test]
    fn the_game_comes_first_measured_or_not() {
        let pc = tempfile::tempdir().unwrap();
        let pc = pc.path();
        write(pc.join("proc/self/cgroup"), &format!("0::/{APPS}/last1-panel-apply.service\n"));
        write(pc.join("proc/meminfo"), "MemTotal: 16000000 kB\nMemAvailable: 12000000 kB\n");
        app(pc, 900, "app-discord@autostart.service", "Discord", &["/opt/discord/Discord"]);
        let read = |group: &str, file: &str| {
            fs::read_to_string(pc.join("sys/fs/cgroup").join(APPS).join(group).join(file)).unwrap().trim().to_string()
        };
        // no MangoHud log anywhere: this match isn't measured
        for (group, comm, args) in [
            ("app-steam-app570-990.scope", "reaper", &["reaper", "SteamLaunch", "AppId=570", "--", "dota2"][..]),
            ("app-heroic@autostart.service", "wineserver", &["/tools/proton/files/bin/wineserver"][..]),
        ] {
            app(pc, 990, group, comm, args);
            let mut power = service(pc);
            power.follow();
            assert_eq!(read(group, "cpu.weight"), background_cpu::GAME_WEIGHT.to_string());
            assert_eq!(read("app-discord@autostart.service", "cpu.weight"), "20");
            assert_eq!(read("app-discord@autostart.service", "memory.reclaim"), "", "there's room");
            power.give_back();
            assert_eq!(read(group, "cpu.weight"), "100");
            assert_eq!(read("app-discord@autostart.service", "cpu.weight"), "100");
        }

        // memory running out: Discord's goes to zram first
        write(pc.join("proc/meminfo"), "MemTotal: 16000000 kB\nMemAvailable: 3000000 kB\n");
        service(pc).follow();
        assert_eq!(read("app-discord@autostart.service", "memory.reclaim"), "536870912");
        assert_eq!(read("app-heroic@autostart.service", "memory.reclaim"), "", "never the game's");
        // service stopped right there: `give-back` does the same as the next one starting
        assert_eq!(read("app-discord@autostart.service", "cpu.weight"), "20");
        service(pc);
        assert_eq!(read("app-discord@autostart.service", "cpu.weight"), "100");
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
