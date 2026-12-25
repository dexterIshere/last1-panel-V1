//! Everything around a match that MangoHud can't see: plugged in or on battery, laptop
//! power mode, cpu energy preference, games gpu power limit and what's holding it back,
//! RTX laptop Dynamic Boost (nvidia-powerd), frames going through another chip to reach
//! the screen. Sampled by the session service during the match (cli.rs, watch_game) and
//! saved next to the MangoHud log (`<match>.context.json`). On laptops especially, this
//! is what tells why a game runs slower than on Windows.

use crate::exec::Exec;
use crate::system::gpu::{self, Gpu, Vendor};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameContext {
    /// Samples taken during the match.
    pub samples: u32,
    /// On battery at least once (charger unplugged).
    pub on_battery: bool,
    /// Power modes seen (ACPI platform_profile: quiet, balanced, performance...), the ones
    /// the vendor app sets on Windows.
    pub platform_profiles: Vec<String>,
    /// CPU energy preferences seen (energy_performance_preference).
    pub cpu_preferences: Vec<String>,
    /// Games gpu power limit in use (highest seen) and the highest it accepts (W).
    pub gpu_power_limit: Option<f64>,
    pub gpu_power_limit_max: Option<f64>,
    /// GPU brakes seen: `power` (power limit), `thermal` (heat), `power-brake` (charger too
    /// weak, battery), `hw-slowdown`.
    pub gpu_throttle: Vec<String>,
    /// nvidia-powerd running (RTX laptop Dynamic Boost).
    pub nvidia_powerd: Option<bool>,
    /// The games gpu doesn't draw the desktop, frames go through another chip to reach the
    /// screen (hybrid laptop).
    pub through_other_gpu: bool,
    /// CPU power limits (W, RAPL): long term (PL1) and short term (PL2). On laptops that's
    /// often what the vendor app raises on Windows.
    pub cpu_power_limit: Option<f64>,
    pub cpu_power_limit_short: Option<f64>,
    /// Times the cpu throttled from heat during the match (kernel counters), and the counter
    /// at the first sample.
    pub cpu_thermal_throttles: u64,
    pub cpu_throttle_count_start: Option<u64>,
    /// Mice, keyboards and gamepads plugged or unplugged during the match, with the minute
    /// (20 max).
    pub input_changes: Vec<String>,
    /// Average games gpu load (%) read by the service (driver or nvidia-smi) and how many
    /// samples. MangoHud's number can be missing (card too new for it, wrong card read).
    pub gpu_busy: Option<f64>,
    pub gpu_busy_samples: u32,
    /// What the AMD driver says about the card during the match: average and peak power (W),
    /// peak temp (°C), average clock (MHz). MangoHud misreads cards that are too new for it
    /// (RX 9070: 0 %, 600 MHz, 33 W mid-game).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_power_average: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_power_peak: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_temp_peak: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_clock_average: Option<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub gpu_card_samples: u32,
    /// Games gpu memory (GB).
    pub gpu_vram_total: Option<f64>,
    /// Razer laptop: what its controller says during the match (razer::state), or why it
    /// refuses the gaming setting.
    pub razer: Option<String>,
    /// Top cpu users during the match (peak over 20 s, in % of one core), like
    /// `PioneerGame.exe 520 %` (cpu_users.rs).
    pub cpu_users: Vec<String>,
    /// Steam was compiling shaders during the match (pushed back).
    pub steam_shaders: bool,
    /// Background apps moved to compressed memory during the match (background_memory.rs),
    /// like `discord 1.2 Go`.
    pub background_compressed: Vec<String>,
    /// Peak swap use during the match (GB), zram and disk, read every minute.
    pub zram_used_max: Option<f64>,
    pub swap_disk_max: Option<f64>,
    /// Top memory users during the match (peak, ram plus swap), like `PioneerGame.exe 9.8 Go`.
    pub memory_users: Vec<String>,
    /// Pages read back from swap since boot (pswpin), every minute: (match minute, counter).
    /// Over a long match this shows whether the game is waiting on swap.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub swap_in: Vec<(f64, u64)>,
    /// Game memory every minute: (minute, ram, swap) in GB. MangoHud only logs it when it
    /// shows it (procmem).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub game_memory: Vec<(f64, f64, f64)>,
    /// Steam app id (read from the game process).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steam_app_id: Option<u32>,
    /// Frame generation the launcher planned (`LAST1_FRAMEGEN`, read from the game process):
    /// `smooth-motion@<driver>` or `smooth-motion-off:<reason>` (games/smooth_motion.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_generation_planned: Option<String>,
    /// Frame generators loaded in the game (`Smooth Motion`, `lsfg-vk`, `Last1`). None when
    /// there was nothing we know how to look at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_generation_loaded: Option<Vec<String>>,
    /// lsfg-vk settings the player put in the launch options (multiplier, flow scale, mode,
    /// pacing).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lsfg_settings: Option<String>,
}

/// Samples kept: a full day of play, past that every other one.
const SWAP_IN_KEPT: usize = 1440;

fn keep<T: Copy>(list: &mut Vec<T>, item: T) {
    if list.len() >= SWAP_IN_KEPT {
        *list = list.iter().step_by(2).copied().collect();
    }
    list.push(item);
}

impl GameContext {
    pub fn add_swap_in(&mut self, minute: f64, pages: u64) {
        keep(&mut self.swap_in, ((minute * 10.0).round() / 10.0, pages));
    }

    pub fn add_game_memory(&mut self, minute: f64, rss: f64, swap: f64) {
        let round = |v: f64| (v * 10.0).round() / 10.0;
        keep(&mut self.game_memory, (round(minute), (rss * 100.0).round() / 100.0, (swap * 100.0).round() / 100.0));
    }
}

/// The game process (`/proc/<pid>`), i.e. the one writing the match log since MangoHud
/// lives inside the game. Only processes over 256 MB are checked.
pub fn game_process(proc_dir: &Path, log: &Path) -> Option<PathBuf> {
    let log = fs::canonicalize(log).ok()?;
    for entry in fs::read_dir(proc_dir).ok()?.flatten() {
        if !entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(status) = fs::read_to_string(entry.path().join("status")) else { continue };
        if vm_kib(&status, "VmRSS:").is_none_or(|kib| kib < 256.0 * 1024.0) {
            continue;
        }
        let writes_log = fs::read_dir(entry.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|fd| fs::read_link(fd.path()).is_ok_and(|target| target == log));
        if writes_log {
            return Some(entry.path());
        }
    }
    None
}

fn vm_kib(status: &str, key: &str) -> Option<f64> {
    status.lines().find_map(|line| line.strip_prefix(key)?.split_whitespace().next()?.parse::<f64>().ok())
}

/// Game memory in GB, ram and swap (VmRSS, VmSwap).
pub fn game_memory(process: &Path) -> Option<(f64, f64)> {
    let status = fs::read_to_string(process.join("status")).ok()?;
    let go = |kib: f64| kib * 1024.0 / 1e9;
    Some((go(vm_kib(&status, "VmRSS:")?), go(vm_kib(&status, "VmSwap:").unwrap_or(0.0))))
}

/// Pages read back from swap since boot (/proc/vmstat).
pub fn swap_ins(vmstat: &str) -> Option<u64> {
    vmstat.lines().find_map(|line| line.strip_prefix("pswpin ")?.trim().parse().ok())
}

/// Minutes since the log was created, the clock for its graph.
pub fn minute_in(log: &Path) -> Option<f64> {
    let created = fs::metadata(log).and_then(|m| m.created()).ok()?;
    Some(SystemTime::now().duration_since(created).ok()?.as_secs_f64() / 60.0)
}

/// Swap in use right now in GB, zram and disk (/proc/swaps).
pub fn swap_used(swaps: &str) -> (f64, f64) {
    let (mut zram, mut disk) = (0u64, 0u64);
    for line in swaps.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let used = fields.get(3).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if fields.first().is_some_and(|name| name.starts_with("/dev/zram")) {
            zram += used;
        } else {
            disk += used;
        }
    }
    let gb = |kib: u64| (kib as f64 / 1_048_576.0 * 10.0).round() / 10.0;
    (gb(zram), gb(disk))
}

/// One sample.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    pub on_battery: bool,
    pub platform_profile: Option<String>,
    pub cpu_preference: Option<String>,
    pub gpu_power_limit: Option<f64>,
    pub gpu_power_limit_max: Option<f64>,
    pub gpu_throttle: Vec<String>,
    pub nvidia_powerd: Option<bool>,
    pub through_other_gpu: bool,
    pub cpu_power_limit: Option<f64>,
    pub cpu_power_limit_short: Option<f64>,
    /// CPU thermal throttle counters (cores and package), summed.
    pub cpu_throttle_count: Option<u64>,
    /// Games gpu load (%) and memory (GB).
    pub gpu_busy: Option<f64>,
    pub gpu_vram_total: Option<f64>,
    /// AMD card, from the driver: power (W), temp (°C), clock (MHz).
    pub gpu_power: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_clock: Option<f64>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl GameContext {
    pub fn add(&mut self, sample: &Sample) {
        let push = |list: &mut Vec<String>, value: &str| {
            if !list.iter().any(|v| v == value) {
                list.push(value.to_string());
            }
        };

        self.samples += 1;
        self.gpu_vram_total = sample.gpu_vram_total.or(self.gpu_vram_total);
        if let Some(busy) = sample.gpu_busy {
            let n = f64::from(self.gpu_busy_samples);
            self.gpu_busy = Some((self.gpu_busy.unwrap_or(0.0) * n + busy) / (n + 1.0));
            self.gpu_busy_samples += 1;
        }

        // a card sample only counts when its power was read
        if let Some(power) = sample.gpu_power {
            let n = f64::from(self.gpu_card_samples);
            let average = |old: Option<f64>, new: Option<f64>| match (old, new) {
                (old, Some(new)) => Some((old.unwrap_or(new) * n + new) / (n + 1.0)),
                (old, None) => old,
            };
            self.gpu_power_average = average(self.gpu_power_average, Some(power));
            self.gpu_clock_average = average(self.gpu_clock_average, sample.gpu_clock);
            self.gpu_power_peak = Some(self.gpu_power_peak.unwrap_or(0.0).max(power));
            if let Some(temp) = sample.gpu_temp {
                self.gpu_temp_peak = Some(self.gpu_temp_peak.unwrap_or(0.0).max(temp));
            }
            self.gpu_card_samples += 1;
        }

        self.on_battery |= sample.on_battery;
        if let Some(profile) = &sample.platform_profile {
            push(&mut self.platform_profiles, profile);
        }
        if let Some(preference) = &sample.cpu_preference {
            push(&mut self.cpu_preferences, preference);
        }

        let highest = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.gpu_power_limit = highest(self.gpu_power_limit, sample.gpu_power_limit);
        self.gpu_power_limit_max = highest(self.gpu_power_limit_max, sample.gpu_power_limit_max);
        for reason in &sample.gpu_throttle {
            push(&mut self.gpu_throttle, reason);
        }
        self.nvidia_powerd = sample.nvidia_powerd.or(self.nvidia_powerd);
        self.through_other_gpu |= sample.through_other_gpu;
        self.cpu_power_limit = sample.cpu_power_limit.or(self.cpu_power_limit);
        self.cpu_power_limit_short = sample.cpu_power_limit_short.or(self.cpu_power_limit_short);
        if let Some(count) = sample.cpu_throttle_count {
            let start = *self.cpu_throttle_count_start.get_or_insert(count);
            self.cpu_thermal_throttles = count.saturating_sub(start);
        }
    }
}

/// A match's context file, next to its MangoHud log.
pub fn file_for(log: &Path) -> PathBuf {
    log.with_extension("context.json")
}

pub fn load(log: &Path) -> Option<GameContext> {
    serde_json::from_str(&fs::read_to_string(file_for(log)).ok()?).ok()
}

pub fn save(log: &Path, context: &GameContext) {
    if let Ok(text) = serde_json::to_string(context) {
        let _ = fs::write(file_for(log), text);
    }
}

/// Was the cpu overheating in the last match? Asked when a game starts, before it has a
/// context of its own. Only reads these small files, never the logs next to them: 100 MB
/// per hour of play, rereading one mid-game made the game stutter.
pub fn overheated_last_time(dir: &Path) -> bool {
    let mut contexts: Vec<(SystemTime, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".context.json"))
        .filter_map(|path| Some((fs::metadata(&path).and_then(|m| m.modified()).ok()?, path)))
        .collect();
    contexts.sort();
    contexts
        .iter()
        .rev()
        .filter_map(|(_, path)| serde_json::from_str::<GameContext>(&fs::read_to_string(path).ok()?).ok())
        // throttles are counted from the first sample, a single one tells nothing
        .find(|context| context.samples > 1)
        .is_some_and(|context| context.cpu_thermal_throttles > 0)
}

/// Log of the match in progress: the newest one, written to in the last 2 min (MangoHud
/// keeps writing it the whole match).
pub fn current_log(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "csv")
                && !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_summary.csv"))
        })
        .filter_map(|path| Some((fs::metadata(&path).and_then(|m| m.modified()).ok()?, path)))
        .filter(|(at, _)| SystemTime::now().duration_since(*at).unwrap_or_default() < Duration::from_secs(120))
        .max_by_key(|(at, _)| *at)
        .map(|(_, path)| path)
}

fn read(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Laptop running on its battery, same rule as go-to-linux (gtl_on_battery). The charger
/// decides, not the battery status: a plugged laptop drawing more than its charger drains it
/// too. Never without a battery of its own: a desktop's USB-C port is a `USB` supply that's
/// offline (ucsi-source-psy-*), and a wireless mouse has a battery too (scope `Device`).
/// Charger unknown to the kernel: a draining battery.
pub fn on_battery(sys: &Path) -> bool {
    let (mut battery, mut mains, mut draining) = (false, false, false);
    for entry in fs::read_dir(sys.join("class/power_supply")).into_iter().flatten().flatten() {
        let value = |name: &str| read(&entry.path().join(name)).unwrap_or_default();
        let kind = value("type");
        if kind == "Battery" && value("scope") != "Device" {
            battery = true;
            draining |= value("status") == "Discharging";
        } else if kind == "Mains" || kind.starts_with("USB") {
            if value("online") == "1" {
                return false;
            }
            mains |= kind == "Mains";
        }
    }
    battery && (mains || draining)
}

/// One sample, right now. `sys` is /sys. nvidia-smi only runs for an NVIDIA games gpu.
pub fn sample(sys: &Path, exec: &dyn Exec, gpus: &[Gpu]) -> Sample {
    let games = gpu::games_gpu(gpus);
    let mut sample = Sample {
        on_battery: on_battery(sys),
        platform_profile: read(&sys.join("firmware/acpi/platform_profile")),
        cpu_preference: read(&sys.join("devices/system/cpu/cpu0/cpufreq/energy_performance_preference")),
        through_other_gpu: gpu::offload(gpus).is_some(),
        ..Sample::default()
    };

    // cpu power limits (RAPL), by constraint name
    let rapl = sys.join("class/powercap/intel-rapl:0");
    let limit = |name: &str| {
        (0..4).find_map(|i| {
            (read(&rapl.join(format!("constraint_{i}_name"))).as_deref() == Some(name))
                .then(|| read(&rapl.join(format!("constraint_{i}_power_limit_uw"))))
                .flatten()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|uw| *uw > 0.0)
                .map(|uw| (uw / 1e5).round() / 10.0)
        })
    };
    sample.cpu_power_limit = limit("long_term");
    sample.cpu_power_limit_short = limit("short_term");

    // thermal throttling: one counter per core, plus the package one
    let counts: Vec<u64> = fs::read_dir(sys.join("devices/system/cpu"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|n| n.starts_with("cpu") && n[3..].parse::<u32>().is_ok())
        })
        .flat_map(|entry| {
            let dir = entry.path().join("thermal_throttle");
            let core = read(&dir.join("core_throttle_count")).and_then(|v| v.parse::<u64>().ok());
            let package = (entry.file_name() == "cpu0")
                .then(|| read(&dir.join("package_throttle_count")).and_then(|v| v.parse::<u64>().ok()))
                .flatten();
            [core, package]
        })
        .flatten()
        .collect();
    sample.cpu_throttle_count = (!counts.is_empty()).then(|| counts.iter().sum());

    match games.map(|g| (g.vendor, g.pci_slot.as_str())) {
        Some((Vendor::Nvidia, slot)) => {
            let busy = exec
                .run(
                    "nvidia-smi",
                    &[
                        "--query-gpu=pci.bus_id,utilization.gpu,memory.total".into(),
                        "--format=csv,noheader,nounits".into(),
                    ],
                )
                .ok()
                .and_then(|output| parse_nvidia_busy(&output.stdout, slot));
            sample.gpu_busy = busy.map(|(busy, _)| busy);
            sample.gpu_vram_total = busy.and_then(|(_, mib)| mib).map(|mib| (mib / 102.4).round() / 10.0);
            if let Some((limit, max, reasons)) = nvidia_power(exec, slot) {
                sample.gpu_power_limit = limit;
                sample.gpu_power_limit_max = max;
                sample.gpu_throttle = reasons;
            }
            sample.nvidia_powerd = exec
                .run("systemctl", &["is-active".into(), "nvidia-powerd.service".into()])
                .ok()
                .map(|output| output.stdout.trim() == "active");
        }
        // AMD card: load (amdgpu) and power limit (hwmon, in µW)
        Some((Vendor::Amd, slot)) => {
            sample.gpu_busy = read(&sys.join("bus/pci/devices").join(slot).join("gpu_busy_percent"))
                .and_then(|v| v.parse::<f64>().ok());
            sample.gpu_vram_total = read(&sys.join("bus/pci/devices").join(slot).join("mem_info_vram_total"))
                .and_then(|v| v.parse::<f64>().ok())
                .map(|bytes| (bytes / 1e8 / 1.073_741_824).round() / 10.0);
            let hwmon = fs::read_dir(sys.join("bus/pci/devices").join(slot).join("hwmon"))
                .into_iter()
                .flatten()
                .flatten()
                .next()
                .map(|entry| entry.path());
            // hwmon: µW, m°C and Hz
            let value = |name: &str, unit: f64| {
                hwmon
                    .as_ref()
                    .and_then(|dir| read(&dir.join(name)))
                    .and_then(|v| v.parse::<f64>().ok())
                    .map(|v| v / unit)
            };
            sample.gpu_power_limit = value("power1_cap", 1e6);
            sample.gpu_power_limit_max = value("power1_cap_max", 1e6);
            // power1_average on older cards, power1_input on newer ones. temp1 is the edge
            // temp like MangoHud shows, freq1 the core clock
            let round = |v: f64| (v * 10.0).round() / 10.0;
            sample.gpu_power =
                value("power1_average", 1e6).or_else(|| value("power1_input", 1e6)).filter(|w| *w > 0.0).map(round);
            sample.gpu_temp = value("temp1_input", 1e3).map(f64::round);
            sample.gpu_clock = value("freq1_input", 1e6).map(f64::round).filter(|mhz| *mhz > 0.0);
        }
        _ => {}
    }
    sample
}

/// Power limit in use, highest accepted, and active brakes of the NVIDIA card at `slot`.
fn nvidia_power(exec: &dyn Exec, slot: &str) -> Option<(Option<f64>, Option<f64>, Vec<String>)> {
    // clocks_event_reasons is the current name, clocks_throttle_reasons on older drivers
    ["clocks_event_reasons.active", "clocks_throttle_reasons.active"].iter().find_map(|reasons| {
        let output = exec
            .run(
                "nvidia-smi",
                &[
                    format!("--query-gpu=pci.bus_id,enforced.power.limit,power.max_limit,{reasons}"),
                    "--format=csv,noheader,nounits".into(),
                ],
            )
            .ok()
            .filter(|output| output.success())?;
        parse_nvidia_power(&output.stdout, slot)
    })
}

/// `00000000:01:00.0, 97, 8192`: load (%) and memory (MiB) of the card at `slot`.
fn parse_nvidia_busy(stdout: &str, slot: &str) -> Option<(f64, Option<f64>)> {
    let tail = slot.split_once(':').map_or(slot, |(_, rest)| rest).to_ascii_lowercase();
    stdout.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if !fields.first()?.to_ascii_lowercase().ends_with(&tail) {
            return None;
        }
        Some((fields.get(1)?.parse().ok()?, fields.get(2).and_then(|v| v.parse().ok())))
    })
}

/// `00000000:01:00.0, 80.00, 140.00, 0x0000000000000004` for the card at `slot`
/// (`0000:01:00.0`).
fn parse_nvidia_power(stdout: &str, slot: &str) -> Option<(Option<f64>, Option<f64>, Vec<String>)> {
    let tail = slot.split_once(':').map_or(slot, |(_, rest)| rest).to_ascii_lowercase();
    let line = stdout
        .lines()
        .find(|line| line.split(',').next().is_some_and(|bus| bus.trim().to_ascii_lowercase().ends_with(&tail)))?;
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let watts = |i: usize| fields.get(i).and_then(|v| v.parse::<f64>().ok());
    let mask = fields.get(3).and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
    // NVML mask: 0x4 power limit, 0x8 hw slowdown, 0x20 and 0x40 heat, 0x80 power brake
    // (charger, battery)
    let reasons = [(0x4, "power"), (0x8, "hw-slowdown"), (0x20, "thermal"), (0x40, "thermal"), (0x80, "power-brake")]
        .iter()
        .filter(|(bit, _)| mask & bit != 0)
        .map(|(_, name)| name.to_string())
        .fold(Vec::new(), |mut list: Vec<String>, name| {
            if !list.contains(&name) {
                list.push(name);
            }
            list
        });
    Some((watts(1), watts(2), reasons))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_is_split_between_zram_and_disk() {
        let swaps = "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition\t15728636\t14680064\t100\n/swapfile file\t25165820\t1048576\t-1\n";
        assert_eq!(swap_used(swaps), (14.0, 1.0));
    }
    use crate::exec::FakeExec;

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn gpu(vendor: Vendor, slot: &str, boot_vga: bool, integrated: bool, games: bool) -> Gpu {
        Gpu {
            card: "card".into(),
            pci_slot: slot.into(),
            vendor,
            vendor_id: 0,
            device_id: 0,
            name: None,
            driver: None,
            driver_version: None,
            boot_vga,
            integrated,
            games,
            connectors: vec![],
        }
    }

    #[test]
    fn nvidia_brakes_are_read() {
        let stdout = "00000000:01:00.0, 80.00, 140.00, 0x00000000000000A4\n";
        let (limit, max, reasons) = parse_nvidia_power(stdout, "0000:01:00.0").unwrap();
        assert_eq!((limit, max), (Some(80.0), Some(140.0)));
        assert_eq!(reasons, ["power", "thermal", "power-brake"]);
        // unknown value (`[N/A]`): nothing made up
        let (limit, _, reasons) = parse_nvidia_power("00000000:01:00.0, [N/A], 140.00, 0x0\n", "0000:01:00.0").unwrap();
        assert_eq!((limit, reasons.len()), (None, 0));
        assert!(parse_nvidia_power(stdout, "0000:02:00.0").is_none());
    }

    #[test]
    fn only_a_laptop_without_its_charger_is_on_battery() {
        let pc = |supplies: &[(&str, &[(&str, &str)])]| {
            let dir = tempfile::tempdir().unwrap();
            for (name, values) in supplies {
                for (file, value) in *values {
                    write(dir.path().join("class/power_supply").join(name).join(file), &format!("{value}\n"));
                }
            }
            on_battery(dir.path())
        };
        // desktop: USB-C ports only (nothing plugged there), a gamepad's own battery
        let port = ("ucsi-source-psy-USBC000:001", [("type", "USB"), ("online", "0")].as_slice());
        let gamepad =
            ("ps-controller-battery", [("type", "Battery"), ("scope", "Device"), ("status", "Discharging")].as_slice());
        assert!(!pc(&[]));
        assert!(!pc(&[port]));
        assert!(!pc(&[port, gamepad]));

        // laptop: the charger decides, a battery draining while plugged in changes nothing
        let battery = |status: &'static str| -> [(&str, &str); 2] { [("type", "Battery"), ("status", status)] };
        let (draining, full) = (battery("Discharging"), battery("Full"));
        let charger = |online: &'static str| -> [(&str, &str); 2] { [("type", "Mains"), ("online", online)] };
        let (unplugged, plugged) = (charger("0"), charger("1"));
        assert!(pc(&[("BAT0", &full), ("ACAD", &unplugged)]));
        assert!(!pc(&[("BAT0", &draining), ("ACAD", &plugged)]));
        assert!(!pc(&[("BAT0", &draining), ("ACAD", &unplugged), ("usbc", &[("type", "USB_PD"), ("online", "1")])]));

        // charger unknown to the kernel: the battery tells
        assert!(pc(&[("BAT0", &draining), port]));
        assert!(!pc(&[("BAT0", &full), port]));
    }

    #[test]
    fn laptop_on_battery_with_dynamic_boost_off() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        write(sys.join("class/power_supply/ACAD/type"), "Mains\n");
        write(sys.join("class/power_supply/ACAD/online"), "0\n");
        write(sys.join("class/power_supply/BAT1/type"), "Battery\n");
        write(sys.join("firmware/acpi/platform_profile"), "balanced\n");
        write(sys.join("devices/system/cpu/cpu0/cpufreq/energy_performance_preference"), "balance_power\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_0_name"), "long_term\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_0_power_limit_uw"), "35000000\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_1_name"), "short_term\n");
        write(sys.join("class/powercap/intel-rapl:0/constraint_1_power_limit_uw"), "90000000\n");
        write(sys.join("devices/system/cpu/cpu0/thermal_throttle/core_throttle_count"), "3\n");
        write(sys.join("devices/system/cpu/cpu0/thermal_throttle/package_throttle_count"), "10\n");
        write(sys.join("devices/system/cpu/cpu1/thermal_throttle/core_throttle_count"), "2\n");
        let exec = FakeExec::new()
            .on("nvidia-smi", "00000000:01:00.0, 60.00, 140.00, 0x0000000000000084\n")
            .on_args(
                "nvidia-smi",
                &["--query-gpu=pci.bus_id,utilization.gpu,memory.total", "--format=csv,noheader,nounits"],
                crate::exec::Output { status: 0, stdout: "00000000:01:00.0, 97, 8192\n".into(), stderr: String::new() },
            )
            .on("systemctl", "inactive\n");
        let gpus = [
            gpu(Vendor::Intel, "0000:00:02.0", true, true, false),
            gpu(Vendor::Nvidia, "0000:01:00.0", false, false, true),
        ];
        let sample = sample(sys, &exec, &gpus);
        assert_eq!(
            sample,
            Sample {
                on_battery: true,
                platform_profile: Some("balanced".into()),
                cpu_preference: Some("balance_power".into()),
                gpu_power_limit: Some(60.0),
                gpu_power_limit_max: Some(140.0),
                gpu_throttle: vec!["power".into(), "power-brake".into()],
                nvidia_powerd: Some(false),
                through_other_gpu: true,
                cpu_power_limit: Some(35.0),
                cpu_power_limit_short: Some(90.0),
                cpu_throttle_count: Some(15),
                gpu_busy: Some(97.0),
                gpu_vram_total: Some(8.0),
                ..Sample::default()
            }
        );
        // two samples: no duplicates, highest limit kept
        let mut context = GameContext::default();
        context.add(&sample);
        context.add(&Sample { on_battery: false, gpu_power_limit: Some(95.0), ..sample.clone() });
        assert_eq!(context.samples, 2);
        assert!(context.on_battery);
        assert_eq!(context.gpu_power_limit, Some(95.0));
        assert_eq!(context.platform_profiles, ["balanced"]);
        // throttles counted from the first sample
        context.add(&Sample { cpu_throttle_count: Some(27), ..sample.clone() });
        assert_eq!(context.cpu_thermal_throttles, 12);
        assert_eq!(context.cpu_power_limit, Some(35.0));
        // plugged in or desktop: never on battery.
        // USB-C charger plugged, stock charger port empty
        write(sys.join("class/power_supply/ucsi-source-psy-USBC000:001/type"), "USB\n");
        write(sys.join("class/power_supply/ucsi-source-psy-USBC000:001/online"), "1\n");
        assert!(!super::sample(sys, &exec, &gpus).on_battery);
        write(sys.join("class/power_supply/ucsi-source-psy-USBC000:001/online"), "0\n");
        assert!(super::sample(sys, &exec, &gpus).on_battery);
        write(sys.join("class/power_supply/ACAD/online"), "1\n");
        assert!(!super::sample(sys, &exec, &gpus).on_battery);
        let desktop = tempfile::tempdir().unwrap();
        assert!(!super::sample(desktop.path(), &FakeExec::new(), &[]).on_battery);
    }

    #[test]
    fn amd_card_is_read_from_its_driver() {
        // RX 9070 XT (card1) next to the cpu's igpu (card0)
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path();
        let card = sys.join("bus/pci/devices/0000:03:00.0");
        write(card.join("gpu_busy_percent"), "68\n");
        write(card.join("hwmon/hwmon3/power1_cap"), "340000000\n");
        write(card.join("hwmon/hwmon3/power1_cap_max"), "374000000\n");
        write(card.join("hwmon/hwmon3/power1_input"), "251000000\n");
        write(card.join("hwmon/hwmon3/temp1_input"), "61000\n");
        write(card.join("hwmon/hwmon3/freq1_input"), "2910000000\n");
        let gpus =
            [gpu(Vendor::Amd, "0000:7c:00.0", true, true, false), gpu(Vendor::Amd, "0000:03:00.0", false, false, true)];
        let sample = sample(sys, &FakeExec::new(), &gpus);
        assert_eq!(
            (sample.gpu_busy, sample.gpu_power_limit, sample.gpu_power_limit_max),
            (Some(68.0), Some(340.0), Some(374.0))
        );
        assert_eq!((sample.gpu_power, sample.gpu_temp, sample.gpu_clock), (Some(251.0), Some(61.0), Some(2910.0)));
        let mut context = GameContext::default();
        context.add(&sample);
        context.add(&Sample {
            gpu_power: Some(231.0),
            gpu_temp: Some(64.0),
            gpu_clock: Some(2810.0),
            ..sample.clone()
        });
        assert_eq!(
            (context.gpu_power_average, context.gpu_power_peak, context.gpu_temp_peak, context.gpu_clock_average),
            (Some(241.0), Some(251.0), Some(64.0), Some(2860.0))
        );
    }

    #[test]
    fn swap_read_back_is_counted_and_kept_for_a_whole_day() {
        assert_eq!(swap_ins("pgpgout 12\npswpin 4521\npswpout 9000\n"), Some(4521));
        assert_eq!(swap_ins("pgpgin 1\n"), None);
        let mut context = GameContext::default();
        for minute in 0..3000 {
            context.add_swap_in(f64::from(minute), u64::from(minute as u32));
        }
        assert!(context.swap_in.len() <= SWAP_IN_KEPT);
        assert_eq!(context.swap_in.first().unwrap().0, 0.0);
        assert_eq!(context.swap_in.last().unwrap().0, 2999.0);
    }

    #[test]
    fn game_memory_is_read_from_the_process_writing_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("PioneerGame_2026-12-04_12-00-00.csv");
        fs::write(&log, "fps\n").unwrap();
        let proc_dir = dir.path().join("proc");
        let process = |pid: &str, rss: u64, swap: u64, writes: bool| {
            let fd = proc_dir.join(pid).join("fd");
            fs::create_dir_all(&fd).unwrap();
            fs::write(proc_dir.join(pid).join("status"), format!("Name:\tx\nVmRSS:\t{rss} kB\nVmSwap:\t{swap} kB\n"))
                .unwrap();
            std::os::unix::fs::symlink(if writes { &log } else { dir.path() }, fd.join("3")).unwrap();
        };
        process("10", 9_000_000, 0, false);
        process("20", 100_000, 0, true);
        process("30", 11_718_750, 3_906_250, true);
        let game = game_process(&proc_dir, &log).unwrap();
        assert!(game.ends_with("30"));
        let (rss, swap) = game_memory(&game).unwrap();
        assert_eq!(((rss * 10.0).round() / 10.0, swap), (12.0, 4.0));
    }

    #[test]
    fn overheating_is_read_from_the_last_followed_match() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path();
        assert!(!overheated_last_time(logs));
        let add = |name: &str, samples: u32, throttles: u64, age: u64| {
            let log = logs.join(name);
            save(&log, &GameContext { samples, cpu_thermal_throttles: throttles, ..Default::default() });
            let file = fs::File::options().write(true).open(file_for(&log)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        };
        add("ARC_2026-12-23_21-04-33.csv", 50, 0, 7200);
        assert!(!overheated_last_time(logs));
        // whatever the name, the newest one
        add("Zelda_2026-12-24_21-04-33.csv", 40, 812, 3600);
        assert!(overheated_last_time(logs));
        // game closed after a minute: it says nothing about heat
        add("ARC_2026-12-24_23-04-33.csv", 1, 0, 60);
        assert!(overheated_last_time(logs));
        fs::write(logs.join("half.context.json"), "{\"samples\":").unwrap();
        assert!(overheated_last_time(logs));
        add("ARC_2026-12-25_10-04-33.csv", 30, 0, 0);
        assert!(!overheated_last_time(logs));
    }

    #[test]
    fn context_lives_next_to_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("PioneerGame_2026-10-19_15-38-00.csv");
        fs::write(&log, "fps\n").unwrap();
        assert_eq!(current_log(dir.path()).as_deref(), Some(log.as_path()));
        let context = GameContext { samples: 3, on_battery: true, ..Default::default() };
        save(&log, &context);
        assert_eq!(file_for(&log), dir.path().join("PioneerGame_2026-10-19_15-38-00.context.json"));
        assert_eq!(load(&log), Some(context));
    }

    #[test]
    fn games_card_load_is_read_by_the_service() {
        assert_eq!(
            super::parse_nvidia_busy("00000000:01:00.0, 97, 8192\n00000000:02:00.0, 3, 4096\n", "0000:01:00.0"),
            Some((97.0, Some(8192.0)))
        );
        let mut context = GameContext::default();
        context.add(&Sample { gpu_busy: Some(90.0), ..Sample::default() });
        context.add(&Sample { gpu_busy: Some(80.0), ..Sample::default() });
        context.add(&Sample::default());
        assert_eq!((context.gpu_busy, context.gpu_busy_samples), (Some(85.0), 2));
    }
}
