//! GPU tuning through the LACT daemon (`lactd`, `lact` package): power limit,
//! fans, clocks, stats. NVIDIA (NVML), AMD and Intel.
//!
//! Protocol: one JSON request per line on /run/lactd.sock (wheel group can
//! access it), one answer per line, `{"status":"ok","data":...}` or
//! `{"status":"error","data":{"description":...}}`. LACT rolls a config change
//! back if it's not confirmed in time (5 s by default), so a card that crashes
//! goes back to its old settings on its own.

use crate::error::{CoreError, CoreResult};
use crate::i18n::t;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// LACT id: "10DE:2704-1462:5110-0000:09:00.0".
    pub id: String,
    pub name: String,
    pub integrated: bool,
    /// PCI address, the tail of the id.
    pub pci_slot: String,
}

/// Card stats, what the window shows.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    /// Temps in °C ("GPU", "GPU Hotspot", "VRAM"... or edge/junction/mem).
    pub temperatures: BTreeMap<String, f64>,
    /// Fans in % (0 to 100) and RPM.
    pub fan_percent: Option<f64>,
    pub fan_rpm: Option<u64>,
    pub fan_auto: bool,
    /// Power in W: current, limit, bounds and stock value.
    pub power: Option<f64>,
    pub power_cap: Option<f64>,
    pub power_cap_min: Option<f64>,
    pub power_cap_max: Option<f64>,
    pub power_cap_default: Option<f64>,
    /// Clocks in MHz.
    pub gpu_clock: Option<u64>,
    pub vram_clock: Option<u64>,
    /// VRAM in bytes.
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    /// Load in %.
    pub busy_percent: Option<u64>,
}

/// NVIDIA clock offset range (MHz).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OffsetRange {
    pub current: i32,
    pub min: i32,
    pub max: i32,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ClockRanges {
    /// Core and memory offsets at P0 (NVIDIA).
    pub gpu_offset: Option<OffsetRange>,
    pub mem_offset: Option<OffsetRange>,
}

/// Fans: card-driven, fixed speed, or a curve.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "mode")]
pub enum Fans {
    Auto,
    /// Speed in % (0 to 100).
    Fixed {
        percent: f64,
    },
    /// Points (temp in °C, speed in %).
    Curve {
        points: Vec<(i32, f64)>,
    },
}

/// What the window lets you set. The rest of LACT's config (profiles,
/// advanced stuff done in LACT itself) is kept as is.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tuning {
    /// Power limit in W (none = stock).
    pub power_cap: Option<f64>,
    pub fans: Fans,
    /// Offsets in MHz (NVIDIA).
    pub gpu_offset: Option<i32>,
    pub mem_offset: Option<i32>,
}

/// Lowest fan speed on a card that gives none (RX 6000 and older take 0 and
/// really stop), in %.
const FAN_FLOOR: f64 = 25.0;
/// Curve offered to start from, made to fit the card (`FanLimits::fit`).
const START_CURVE: [(i32, f64); 5] = [(30, 25.0), (50, 35.0), (65, 55.0), (75, 75.0), (85, 100.0)];

/// What a card's fans take.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FanLimits {
    /// Why they can't be set: only "automatic" is left then.
    pub unavailable: Option<String>,
    /// Lowest speed in %, fixed or in a curve.
    pub min_percent: f64,
    /// Temperatures a curve can use (°C).
    pub min_temperature: i32,
    pub max_temperature: i32,
    /// How many points a curve has.
    pub min_points: usize,
    pub max_points: usize,
    /// A curve this card accepts, to start from.
    pub curve: Vec<(i32, f64)>,
}

impl FanLimits {
    /// From LACT's `device_stats` and `device_info`.
    fn read(stats: &Value, info: &Value) -> Self {
        let fan = stats.get("fan").cloned().unwrap_or_default();
        // RX 7000 and up: the card runs the curve itself, its own five points,
        // no more, no less
        let range =
            fan.get("temperature_range").and_then(|range| serde_json::from_value::<(i32, i32)>(range.clone()).ok());
        let (min_temperature, max_temperature) = range.unwrap_or((0, 100));
        let (min_points, max_points) = if range.is_some() { (5, 5) } else { (2, 10) };

        // LACT knows (no fan on a laptop, RX 7000 locked by the driver); older
        // ones don't say, and it's always yes on NVIDIA, even when the driver
        // gives no speed range and refuses every curve
        let given = |key: &str| fan.get(key).is_some_and(|v| !v.is_null());
        let has_fan = given("pwm_current") || given("speed_current") || given("pwm_min");
        let nvidia = info.get("driver").and_then(Value::as_str).is_some_and(|driver| driver.starts_with("nvidia"));
        let locked = info.get("flags").and_then(Value::as_array).is_some_and(|flags| {
            !flags.iter().any(|flag| flag == "ConfigurableFanControl") || (nvidia && !given("pwm_min"))
        });

        let mut limits = Self {
            unavailable: (locked || !has_fan)
                .then(|| t("Cette carte règle ses ventilateurs elle-même.", "This card controls its own fans.")),
            min_percent: fan.get("pwm_min").and_then(Value::as_f64).map_or(0.0, percent_from_pwm),
            min_temperature,
            max_temperature,
            min_points,
            max_points,
            curve: Vec::new(),
        };
        if limits.min_percent < 1.0 {
            limits.min_percent = FAN_FLOOR;
        }
        limits.curve = limits.fit(&START_CURVE);
        limits
    }

    /// These fan settings as the card takes them, never stopped. An error if it
    /// takes none.
    pub fn accept(&self, fans: &Fans) -> CoreResult<Fans> {
        if let (Some(reason), false) = (&self.unavailable, *fans == Fans::Auto) {
            let auto = t("Laissez-les en automatique.", "Leave them on automatic.");
            return Err(CoreError::message(format!("{reason} {auto}")));
        }
        Ok(match fans {
            Fans::Auto => Fans::Auto,
            Fans::Fixed { percent } => Fans::Fixed { percent: percent.clamp(self.min_percent, 100.0) },
            Fans::Curve { points } if points.is_empty() => Fans::Curve { points: self.curve.clone() },
            Fans::Curve { points } => Fans::Curve { points: self.fit(points) },
        })
    }

    /// The closest curve the card takes: within its bounds, never going down as
    /// it heats up, with as many points as it wants.
    fn fit(&self, points: &[(i32, f64)]) -> Vec<(i32, f64)> {
        let mut curve = BTreeMap::new();
        for (temperature, percent) in points {
            let speed = curve.entry((*temperature).clamp(self.min_temperature, self.max_temperature)).or_insert(0.0);
            *speed = percent.clamp(self.min_percent, 100.0).round().max(*speed);
        }
        let mut curve: Vec<(i32, f64)> = curve.into_iter().collect();
        for i in 1..curve.len() {
            curve[i].1 = curve[i].1.max(curve[i - 1].1);
        }

        // too many: drop the one that shows the least
        while curve.len() > self.max_points.max(2) {
            let bend = |i: usize| (curve[i].1 - speed_between(curve[i - 1], curve[i + 1], curve[i].0)).abs();
            let flattest = (1..curve.len() - 1).min_by(|a, b| bend(*a).total_cmp(&bend(*b))).unwrap_or(1);
            curve.remove(flattest);
        }
        // too few: more on the same line, halfway through the widest gap, the
        // card's bounds counting as neighbours
        while curve.len() < self.min_points {
            let ends = [(self.min_temperature - 1, curve[0].1), (self.max_temperature + 1, curve[curve.len() - 1].1)];
            let all = [&ends[..1], &curve, &ends[1..]].concat();
            let inside =
                (1..all.len() - 2).max_by_key(|&i| all[i + 1].0 - all[i].0).filter(|&i| all[i + 1].0 - all[i].0 > 1);
            let outside = if all[1].0 - all[0].0 > 1 { 0 } else { all.len() - 2 };
            let at = inside.unwrap_or(outside);
            let temperature = all[at].0 + (all[at + 1].0 - all[at].0) / 2;
            curve.insert(at, (temperature, speed_between(all[at], all[at + 1], temperature).round()));
        }
        curve
    }
}

/// Speed at `temperature` on the line between two points.
fn speed_between(low: (i32, f64), high: (i32, f64), temperature: i32) -> f64 {
    low.1 + (high.1 - low.1) * f64::from(temperature - low.0) / f64::from((high.0 - low.0).max(1))
}

/// LACT's lowest speed, out of 255, back in %: it cuts or rounds the decimals
/// depending on its version (30 % is 76 or 77).
fn percent_from_pwm(pwm: f64) -> f64 {
    (0..=100).map(f64::from).find(|percent| (percent * 2.55).round() >= pwm).unwrap_or(100.0)
}

/// Speed as LACT wants it, 0 to 1. It keeps 32 bits of it and cuts the decimals:
/// 29 % would come out at 28, refused if the card starts at 29.
fn ratio(percent: f64) -> f64 {
    let ratio = (percent / 100.0).clamp(0.0, 1.0);
    if f64::from(((ratio as f32) * 100.0).floor()) < percent.floor() { ratio + 0.0001 } else { ratio }
}

pub struct Lact {
    socket: PathBuf,
}

/// Daemon socket: the system one, else a user-launched daemon's.
pub fn find_socket() -> Option<PathBuf> {
    let uid = std::fs::metadata("/proc/self").map(|m| std::os::unix::fs::MetadataExt::uid(&m)).unwrap_or(0);
    [PathBuf::from("/run/lactd.sock"), PathBuf::from(format!("/run/user/{uid}/lactd.sock"))]
        .into_iter()
        .find(|path| path.exists())
}

impl Lact {
    pub fn new(socket: PathBuf) -> Self {
        Self { socket }
    }

    pub fn connect() -> CoreResult<Self> {
        find_socket().map(Self::new).ok_or_else(not_running)
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// One request, one answer.
    pub fn request(&self, command: &str, args: Option<Value>) -> CoreResult<Value> {
        let mut stream = UnixStream::connect(&self.socket).map_err(|error| match error.kind() {
            std::io::ErrorKind::PermissionDenied => CoreError::message(t(
                "Accès refusé au service LACT : votre compte doit être dans le groupe wheel.",
                "Access to the LACT service denied: your account must be in the wheel group.",
            )),
            _ => not_running(),
        })?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;

        let mut request = json!({ "command": command });
        if let Some(args) = args {
            request["args"] = args;
        }
        let mut line = serde_json::to_vec(&request).expect("request serializes");
        line.push(b'\n');
        stream.write_all(&line)?;

        let mut answer = String::new();
        BufReader::new(stream).read_line(&mut answer)?;
        let answer: Value =
            serde_json::from_str(&answer).map_err(|error| CoreError::Unreadable("LACT".into(), error.to_string()))?;
        match answer.get("status").and_then(Value::as_str) {
            Some("ok") => Ok(answer.get("data").cloned().unwrap_or(Value::Null)),
            Some("error") => Err(CoreError::ToolFailed { program: "LACT".into(), detail: error_text(&answer["data"]) }),
            _ => Err(CoreError::Unreadable("LACT".into(), answer.to_string())),
        }
    }

    pub fn devices(&self) -> CoreResult<Vec<Device>> {
        let data = self.request("list_devices", None)?;
        let list = data.as_array().cloned().unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|entry| {
                let id = entry.get("id")?.as_str()?.to_string();
                Some(Device {
                    name: entry.get("name").and_then(Value::as_str).unwrap_or(&id).to_string(),
                    integrated: entry.get("device_type").and_then(Value::as_str) == Some("Integrated"),
                    pci_slot: id.rsplit('-').next().unwrap_or_default().to_string(),
                    id,
                })
            })
            .collect())
    }

    pub fn stats(&self, id: &str) -> CoreResult<Stats> {
        Ok(parse_stats(&self.request("device_stats", Some(json!({ "id": id })))?))
    }

    pub fn fan_limits(&self, id: &str) -> CoreResult<FanLimits> {
        let stats = self.request("device_stats", Some(json!({ "id": id })))?;
        let info = self.request("device_info", Some(json!({ "id": id }))).unwrap_or_default();
        Ok(FanLimits::read(&stats, &info))
    }

    /// Fans set to 0 % for good, which our Graphics card page used to allow:
    /// handed back to the card. Returns the cards it happened to.
    pub fn restart_fans(&self) -> CoreResult<Vec<String>> {
        let mut restarted = Vec::new();
        for device in self.devices()? {
            let config = self.config(&device.id)?;
            let tuning = tuning_from_config(&config);
            let stopped = match &tuning.fans {
                Fans::Auto => false,
                Fans::Fixed { percent } => *percent < 1.0,
                Fans::Curve { points } => points.iter().all(|(_, percent)| *percent < 1.0),
            };
            if stopped {
                // the temperature key is only written with a speed or a curve
                self.try_config(&device.id, &apply_tuning(&config, &Tuning { fans: Fans::Auto, ..tuning }, false))?;
                self.confirm(true)?;
                restarted.push(device.name);
            }
        }
        Ok(restarted)
    }

    pub fn clock_ranges(&self, id: &str) -> CoreResult<ClockRanges> {
        Ok(parse_clocks(&self.request("device_clocks_info", Some(json!({ "id": id })))?))
    }

    /// Full card config (LACT's JSON object, kept as is).
    pub fn config(&self, id: &str) -> CoreResult<Value> {
        let config = self.request("get_gpu_config", Some(json!({ "id": id })))?;
        Ok(if config.is_null() { json!({}) } else { config })
    }

    /// Tries the config, returns how many seconds we get to confirm.
    pub fn try_config(&self, id: &str, config: &Value) -> CoreResult<u64> {
        let data = self.request("set_gpu_config", Some(json!({ "id": id, "config": config })))?;
        Ok(data.as_u64().unwrap_or(5))
    }

    pub fn confirm(&self, keep: bool) -> CoreResult<()> {
        let command = if keep { "confirm" } else { "revert" };
        self.request("confirm_pending_config", Some(json!({ "command": command })))?;
        Ok(())
    }
}

fn not_running() -> CoreError {
    CoreError::message(t(
        "Le service LACT ne tourne pas (paquet lact, service lactd).",
        "The LACT service is not running (lact package, lactd service).",
    ))
}

/// LACT error message with its causes ("context : cause").
fn error_text(data: &Value) -> String {
    if let Some(text) = data.as_str() {
        return text.to_string();
    }

    let mut parts = Vec::new();
    let mut current = Some(data);
    while let Some(error) = current {
        if let Some(description) = error.get("description").and_then(Value::as_str) {
            parts.push(description.to_string());
        }
        current = error.get("source").filter(|source| !source.is_null());
    }
    parts.join(crate::i18n::colon())
}

fn parse_stats(data: &Value) -> Stats {
    let f = |path: &[&str]| path.iter().try_fold(data, |value, key| value.get(key)).and_then(Value::as_f64);
    let u = |path: &[&str]| path.iter().try_fold(data, |value, key| value.get(key)).and_then(Value::as_u64);
    let temperatures = data
        .get("temps")
        .and_then(Value::as_object)
        .map(|temps| {
            temps.iter().filter_map(|(name, entry)| Some((name.clone(), entry.get("current")?.as_f64()?))).collect()
        })
        .unwrap_or_default();

    // pwm out of 255; on NVIDIA it's the fans' average % * 2.55
    let fan_percent = f(&["fan", "pwm_current"]).map(|pwm| (pwm / 2.55).round().clamp(0.0, 100.0));

    Stats {
        temperatures,
        fan_percent,
        fan_rpm: u(&["fan", "speed_current"]),
        fan_auto: !data.get("fan").and_then(|fan| fan.get("control_enabled")).and_then(Value::as_bool).unwrap_or(false),
        power: f(&["power", "current"]).or_else(|| f(&["power", "average"])),
        power_cap: f(&["power", "cap_current"]),
        power_cap_min: f(&["power", "cap_min"]),
        power_cap_max: f(&["power", "cap_max"]),
        power_cap_default: f(&["power", "cap_default"]),
        gpu_clock: u(&["clockspeed", "gpu_clockspeed"]),
        vram_clock: u(&["clockspeed", "vram_clockspeed"]),
        vram_used: u(&["vram", "used"]),
        vram_total: u(&["vram", "total"]),
        busy_percent: u(&["busy_percent"]),
    }
}

fn parse_clocks(data: &Value) -> ClockRanges {
    let table = data.get("table").filter(|table| table.get("type").and_then(Value::as_str) == Some("nvidia"));
    let offset = |key: &str| -> Option<OffsetRange> {
        let offsets = table?.get("value")?.get(key)?.as_object()?;
        serde_json::from_value(offsets.get("0").or_else(|| offsets.values().next())?.clone()).ok()
    };
    ClockRanges { gpu_offset: offset("gpu_offsets"), mem_offset: offset("mem_offsets") }
}

/// Our settings, read back from LACT's config.
pub fn tuning_from_config(config: &Value) -> Tuning {
    let settings = config.get("fan_control_settings");
    let fans = if !config.get("fan_control_enabled").and_then(Value::as_bool).unwrap_or(false) {
        Fans::Auto
    } else if settings.and_then(|s| s.get("mode")).and_then(Value::as_str) == Some("static") {
        let speed = settings.and_then(|s| s.get("static_speed")).and_then(Value::as_f64).unwrap_or(0.5);
        Fans::Fixed { percent: (speed * 100.0).round() }
    } else {
        let mut points: Vec<(i32, f64)> = settings
            .and_then(|s| s.get("curve"))
            .and_then(Value::as_object)
            .map(|curve| {
                curve
                    .iter()
                    .filter_map(|(temp, speed)| Some((temp.parse().ok()?, (speed.as_f64()? * 100.0).round())))
                    .collect()
            })
            .unwrap_or_default();
        points.sort_by_key(|(temp, _)| *temp);
        Fans::Curve { points }
    };

    let offset = |key: &str| config.get(key).and_then(|o| o.get("0")).and_then(Value::as_i64).map(|v| v as i32);
    Tuning {
        power_cap: config.get("power_cap").and_then(Value::as_f64),
        fans,
        gpu_offset: offset("gpu_clock_offsets"),
        mem_offset: offset("mem_clock_offsets"),
    }
}

/// LACT's config with our settings in, only our keys change.
/// `nvidia` picks the curve temp key ("GPU", "edge" on AMD).
pub fn apply_tuning(config: &Value, tuning: &Tuning, nvidia: bool) -> Value {
    let mut config = if config.is_object() { config.clone() } else { json!({}) };
    let object = config.as_object_mut().expect("object");
    match tuning.power_cap {
        Some(cap) => object.insert("power_cap".into(), json!(cap)),
        None => object.remove("power_cap"),
    };

    let mut settings = object.get("fan_control_settings").cloned().filter(Value::is_object).unwrap_or_else(|| {
        json!({ "mode": "curve", "static_speed": 0.5, "temperature_key": if nvidia { "GPU" } else { "edge" }, "interval_ms": 500, "curve": {} })
    });
    match &tuning.fans {
        Fans::Auto => {
            object.insert("fan_control_enabled".into(), json!(false));
        }
        Fans::Fixed { percent } => {
            settings["mode"] = json!("static");
            settings["static_speed"] = json!(ratio(*percent));
            object.insert("fan_control_enabled".into(), json!(true));
            object.insert("fan_control_settings".into(), settings);
        }
        Fans::Curve { points } => {
            let curve: serde_json::Map<String, Value> =
                points.iter().map(|(temp, speed)| (temp.to_string(), json!(ratio(*speed)))).collect();
            settings["mode"] = json!("curve");
            settings["curve"] = Value::Object(curve);
            object.insert("fan_control_enabled".into(), json!(true));
            object.insert("fan_control_settings".into(), settings);
        }
    }

    for (key, value) in [("gpu_clock_offsets", tuning.gpu_offset), ("mem_clock_offsets", tuning.mem_offset)] {
        let mut offsets = object.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
        match value {
            Some(0) | None => offsets.remove("0"),
            Some(offset) => offsets.insert("0".into(), json!(offset)),
        };
        if offsets.is_empty() {
            object.remove(key);
        } else {
            object.insert(key.into(), Value::Object(offsets));
        }
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};

    /// Fake LACT daemon: answers each line with the canned answer for its
    /// command, and logs the requests it got.
    fn fake_daemon(responses: Vec<(&'static str, Value)>) -> (tempfile::TempDir, Lact, Arc<Mutex<Vec<Value>>>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lactd.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let command = request["command"].as_str().unwrap().to_string();
                    log.lock().unwrap().push(request);
                    let answer = responses
                        .iter()
                        .find(|(name, _)| *name == command)
                        .map(|(_, answer)| answer.clone())
                        .unwrap_or(json!({"status": "error", "data": {"description": "Failed to deserialize", "source": null}}));
                    let mut out = stream.try_clone().unwrap();
                    writeln!(out, "{answer}").unwrap();
                    line.clear();
                }
            }
        });
        let lact = Lact::new(path);
        (dir, lact, seen)
    }

    const STATS: &str = r#"{"status":"ok","data":{"fan":{"control_enabled":false,"pwm_current":115,"speed_current":1450,"pwm_max":255,"pwm_min":76,"pmfw_info":{}},
        "clockspeed":{"gpu_clockspeed":2610,"vram_clockspeed":10501,"sensors":{}},"voltage":{},"vram":{"total":8589934592,"used":2147483648},
        "power":{"current":187.4,"cap_current":220.0,"cap_max":270.0,"cap_min":100.0,"cap_default":220.0},
        "temps":{"GPU":{"current":64.0,"primary":true,"display_only":false},"GPU Hotspot":{"current":77.0,"primary":false,"display_only":false}},
        "busy_percent":97}}"#;

    #[test]
    fn talks_to_the_daemon() {
        let (_dir, lact, seen) = fake_daemon(vec![
            (
                "list_devices",
                json!({"status":"ok","data":[{"id":"10DE:2484-1458:4036-0000:01:00.0","name":"GeForce RTX 3070","device_type":"Dedicated"}]}),
            ),
            ("device_stats", serde_json::from_str(STATS).unwrap()),
            (
                "device_clocks_info",
                json!({"status":"ok","data":{"table":{"type":"nvidia","value":{"gpu_offsets":{"0":{"current":0,"min":-1000,"max":1000}},"mem_offsets":{"0":{"current":500,"min":-2000,"max":6000}},"gpu_vf_curve":[]}}}}),
            ),
        ]);
        let devices = lact.devices().unwrap();
        assert_eq!(devices[0].name, "GeForce RTX 3070");
        assert_eq!(devices[0].pci_slot, "0000:01:00.0");
        assert!(!devices[0].integrated);

        let stats = lact.stats(&devices[0].id).unwrap();
        assert_eq!(stats.temperatures["GPU"], 64.0);
        assert_eq!(stats.fan_percent, Some(45.0));
        assert_eq!(stats.fan_rpm, Some(1450));
        assert!(stats.fan_auto);
        assert_eq!(stats.power, Some(187.4));
        assert_eq!(stats.power_cap_max, Some(270.0));
        assert_eq!(stats.vram_used, Some(2147483648));
        assert_eq!(stats.busy_percent, Some(97));

        let clocks = lact.clock_ranges(&devices[0].id).unwrap();
        assert_eq!(clocks.mem_offset, Some(OffsetRange { current: 500, min: -2000, max: 6000 }));

        let requests = seen.lock().unwrap();
        assert_eq!(requests[0], json!({"command": "list_devices"}));
        assert_eq!(requests[1], json!({"command": "device_stats", "args": {"id": "10DE:2484-1458:4036-0000:01:00.0"}}));
    }

    #[test]
    fn errors_keep_their_causes() {
        let (_dir, lact, _) = fake_daemon(vec![(
            "set_gpu_config",
            json!({"status":"error","data":{"description":"Could not apply settings","source":{"description":"There is an unconfirmed configuration change pending","source":null}}}),
        )]);
        let error = lact.try_config("id", &json!({})).unwrap_err().to_string();
        assert!(
            error.contains("Could not apply settings : There is an unconfirmed configuration change pending"),
            "{error}"
        );
    }

    #[test]
    fn confirm_and_revert_requests() {
        let (_dir, lact, seen) = fake_daemon(vec![
            ("set_gpu_config", json!({"status":"ok","data":5})),
            ("confirm_pending_config", json!({"status":"ok","data":null})),
        ]);
        assert_eq!(lact.try_config("id", &json!({"power_cap": 200.0})).unwrap(), 5);
        lact.confirm(true).unwrap();
        lact.confirm(false).unwrap();
        let requests = seen.lock().unwrap();
        assert_eq!(requests[0], json!({"command":"set_gpu_config","args":{"id":"id","config":{"power_cap":200.0}}}));
        assert_eq!(requests[1], json!({"command":"confirm_pending_config","args":{"command":"confirm"}}));
        assert_eq!(requests[2]["args"]["command"], "revert");
    }

    #[test]
    fn missing_daemon_is_explained() {
        let lact = Lact::new(PathBuf::from("/nonexistent/lactd.sock"));
        assert!(lact.devices().unwrap_err().to_string().contains("lactd"));
    }

    #[test]
    fn tuning_changes_only_our_keys() {
        // config written by LACT (from its own tests), plus a key we don't know
        let config: Value = serde_json::from_str(r#"{"fan_control_enabled":false,"fan_control_settings":{"mode":"curve","static_speed":0.5938412,"temperature_key":"edge","interval_ms":500,"curve":{"40":0.3,"50":0.35,"60":0.5,"70":0.75,"80":1.0},"spindown_delay_ms":1000,"change_threshold":2},"power_cap":318.0,"gpu_clock_offsets":{"0":-64},"uma_carveout":512}"#).unwrap();
        let tuning = tuning_from_config(&config);
        assert_eq!(tuning.power_cap, Some(318.0));
        assert_eq!(tuning.fans, Fans::Auto);
        assert_eq!(tuning.gpu_offset, Some(-64));
        assert_eq!(tuning.mem_offset, None);

        let next = Tuning {
            power_cap: Some(250.0),
            fans: Fans::Curve { points: vec![(30, 25.0), (60, 50.0), (85, 100.0)] },
            gpu_offset: Some(150),
            mem_offset: Some(800),
        };
        let applied = apply_tuning(&config, &next, false);
        assert_eq!(applied["power_cap"], json!(250.0));
        assert_eq!(applied["fan_control_enabled"], json!(true));
        assert_eq!(applied["fan_control_settings"]["curve"], json!({"30": 0.25, "60": 0.5, "85": 1.0}));
        assert_eq!(applied["fan_control_settings"]["spindown_delay_ms"], json!(1000), "LACT setting kept");
        assert_eq!(applied["gpu_clock_offsets"], json!({"0": 150}));
        assert_eq!(applied["mem_clock_offsets"], json!({"0": 800}));
        assert_eq!(applied["uma_carveout"], json!(512), "unknown key kept");
        assert_eq!(tuning_from_config(&applied), next);

        let reset = apply_tuning(
            &applied,
            &Tuning { power_cap: None, fans: Fans::Fixed { percent: 60.0 }, gpu_offset: Some(0), mem_offset: None },
            false,
        );
        assert!(reset.get("power_cap").is_none());
        assert!(reset.get("gpu_clock_offsets").is_none());
        assert_eq!(reset["fan_control_settings"]["mode"], json!("static"));
        assert_eq!(reset["fan_control_settings"]["static_speed"], json!(0.6));
    }

    /// What LACT's own checks let through (nvidia.rs apply_config, fan_control.rs
    /// into_pmfw_curve, 0.8.3 to 0.10.3), on the config we send.
    fn lact_takes(config: &Value, min: u32, temperatures: Option<(i32, i32)>) {
        let curve = config["fan_control_settings"]["curve"].as_object().unwrap();
        if let Some((low, high)) = temperatures {
            assert_eq!(curve.len(), 5, "the card's five points: {curve:?}");
            assert!(curve.keys().all(|t| (low..=high).contains(&t.parse().unwrap())), "{curve:?}");
        }
        for speed in curve.values() {
            let percent = ((speed.as_f64().unwrap() as f32) * 100.0) as u32;
            assert!((min..=100).contains(&percent), "{percent} % under {min} %");
        }
    }

    /// Tuning with these fans, the way `gpu_try` sends it.
    fn sent(limits: &FanLimits, fans: Fans) -> Value {
        let fans = limits.accept(&fans).unwrap();
        apply_tuning(&json!({}), &Tuning { power_cap: None, fans, gpu_offset: None, mem_offset: None }, true)
    }

    #[test]
    fn curves_and_speeds_fit_the_card() {
        let info = |flags: Value| json!({ "driver": "x", "flags": flags });
        let yes = info(json!(["ConfigurableFanControl"]));
        // the curve our page starts from, as it sends it
        let page = || Fans::Curve { points: START_CURVE.to_vec() };

        // GeForce: 30 % at least (76 or 77 out of 255 depending on LACT)
        for pwm_min in [76, 77] {
            let geforce =
                FanLimits::read(&json!({"fan": {"pwm_current": 90, "pwm_min": pwm_min, "pwm_max": 255}}), &yes);
            assert_eq!((geforce.unavailable.clone(), geforce.min_percent), (None, 30.0));
            assert_eq!((geforce.min_points, geforce.max_points), (2, 10));
            lact_takes(&sent(&geforce, page()), 30, None);
            assert_eq!(geforce.accept(&Fans::Fixed { percent: 0.0 }).unwrap(), Fans::Fixed { percent: 30.0 });
            assert_eq!(geforce.accept(&Fans::Fixed { percent: 62.0 }).unwrap(), Fans::Fixed { percent: 62.0 });
        }

        // RX 7800 XT: 35 % at least, 25 to 100 °C, five points
        let stats = json!({"fan": {"pwm_current": 0, "pwm_min": 89, "pwm_max": 255, "temperature_range": [25, 100]}});
        let radeon = FanLimits::read(&stats, &info(json!(["HasPmfw", "ConfigurableFanControl"])));
        assert_eq!((radeon.min_percent, radeon.min_points, radeon.max_points), (35.0, 5, 5));
        assert_eq!(radeon.curve, [(30, 35.0), (50, 35.0), (65, 55.0), (75, 75.0), (85, 100.0)]);
        for points in [
            START_CURVE.to_vec(),
            vec![(40, 0.0), (80, 100.0)],
            vec![(99, 50.0), (100, 60.0)],
            vec![(25, 40.0)],
            vec![(10, 20.0), (15, 90.0), (110, 50.0)],
            (0..10).map(|i| (30 + 7 * i, 10.0 * f64::from(i + 1))).collect(),
        ] {
            lact_takes(&sent(&radeon, Fans::Curve { points }), 35, Some((25, 100)));
        }
        // two points: same line, only more points on it
        let Fans::Curve { points } = radeon.accept(&Fans::Curve { points: vec![(40, 40.0), (80, 100.0)] }).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(points, [(40, 40.0), (50, 55.0), (60, 70.0), (70, 85.0), (80, 100.0)]);

        // RX 6000 and older take 0 and stop for good
        let old = FanLimits::read(&json!({"fan": {"pwm_current": 0, "pwm_min": 0, "pwm_max": 255}}), &yes);
        assert_eq!(old.accept(&Fans::Fixed { percent: 0.0 }).unwrap(), Fans::Fixed { percent: FAN_FLOOR });
        lact_takes(&sent(&old, Fans::Curve { points: vec![(30, 0.0), (90, 0.0)] }), 25, None);

        // locked RX 7000, laptop without a fan of its own: only automatic
        let locked = FanLimits::read(&json!({"fan": {"pwm_current": 0}}), &info(json!(["HasPmfw"])));
        let laptop = FanLimits::read(&json!({"fan": {"control_enabled": false}}), &yes);
        // NVIDIA laptop: LACT says yes, the driver no
        let max_q = FanLimits::read(
            &json!({"fan": {"pwm_current": 90, "speed_current": 2000}}),
            &json!({"driver": "nvidia 580.95", "flags": ["ConfigurableFanControl", "AutoFanThreshold"]}),
        );
        for limits in [locked, laptop, max_q] {
            assert!(limits.unavailable.is_some() && limits.accept(&page()).is_err());
            assert_eq!(limits.accept(&Fans::Auto).unwrap(), Fans::Auto);
        }
        // a LACT from before the flags
        let before = FanLimits::read(&json!({"fan": {"pwm_current": 90, "pwm_min": 77}}), &json!({"driver": "nvidia"}));
        assert_eq!(before.unavailable, None);
        // every speed reaches the card as asked (LACT cuts the decimals)
        assert!((0..=100).all(|percent| ((ratio(f64::from(percent)) as f32) * 100.0) as i32 == percent));
    }

    #[test]
    fn stopped_fans_are_handed_back_to_the_card() {
        let run = |settings: Value| {
            let config = json!({"power_cap": 200.0, "fan_control_enabled": true, "fan_control_settings": settings});
            let (_dir, lact, seen) = fake_daemon(vec![
                ("list_devices", json!({"status":"ok","data":[{"id":"1002:73DF-0000:03:00.0","name":"RX 6700 XT"}]})),
                ("get_gpu_config", json!({"status":"ok","data":config})),
                ("set_gpu_config", json!({"status":"ok","data":5})),
                ("confirm_pending_config", json!({"status":"ok","data":null})),
            ]);
            let restarted = lact.restart_fans().unwrap();
            let requests = seen.lock().unwrap().clone();
            (restarted, requests)
        };
        let (restarted, requests) = run(json!({"mode": "static", "static_speed": 0.0}));
        assert_eq!(restarted, ["RX 6700 XT"]);
        assert_eq!(requests[2]["args"]["config"]["fan_control_enabled"], json!(false));
        assert_eq!(requests[2]["args"]["config"]["power_cap"], json!(200.0), "the rest stays");
        assert_eq!(requests[3]["args"]["command"], "confirm");
        // slow, or off only when cold: the player's choice
        for settings in
            [json!({"mode": "static", "static_speed": 0.3}), json!({"mode": "curve", "curve": {"40": 0.0, "60": 0.4}})]
        {
            assert_eq!(run(settings).1.len(), 2);
        }
    }

    #[test]
    fn new_curve_uses_the_nvidia_sensor() {
        let applied = apply_tuning(
            &json!(null),
            &Tuning {
                power_cap: None,
                fans: Fans::Curve { points: vec![(50, 40.0)] },
                gpu_offset: None,
                mem_offset: None,
            },
            true,
        );
        assert_eq!(applied["fan_control_settings"]["temperature_key"], json!("GPU"));
        assert_eq!(applied["fan_control_settings"]["interval_ms"], json!(500));
    }
}
