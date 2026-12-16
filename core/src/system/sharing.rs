//! Performance reports shared with last1.fun, only if the player agreed (`share_reports`
//! setting, asked once in the window, can be turned off in Performance). Testers and
//! admins aren't asked. Outside go-to-linux only: on a go-to-linux PC, go-to-linux sends
//! its own based on the same answer (`shareReports` in settings.json).
//!
//! What's in it: this PC's diagnostic (hardware, settings read, measured matches), used
//! to tune Last1 Panel and nothing else. No name, no account: user and host names are
//! masked and the PC is only an id hash. Sent after each new match (10 min apart at
//! least) by the session service (cli.rs).

use crate::exec::Exec;
use crate::system::diagnostic::Report;
use crate::system::gpu::Gpu;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const URL: &str = "https://last1.fun/api/public/performance";
/// One report after each match, at least 10 min apart.
pub const EVERY: i64 = 600;
/// After a failure (no internet, site says no), try again 30 min later.
pub const RETRY: i64 = 1800;

/// Last send: when, its content hash, next retry.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub sent_at: i64,
    pub sum: String,
    pub retry_at: i64,
}

impl State {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(path, serde_json::to_string(self).unwrap_or_default());
    }
}

/// This PC's id hash (from /etc/machine-id), saved the first time so it never changes,
/// even when machine-id does (some systems redo it every boot, or a go-to-linux reinstall).
pub fn this_pc() -> String {
    kept_pc_id(&crate::paths::config_dir().join("pc-id"), &fs::read_to_string("/etc/machine-id").unwrap_or_default())
}

fn kept_pc_id(file: &Path, machine_id: &str) -> String {
    if let Some(kept) = fs::read_to_string(file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() == 16 && s.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return kept;
    }

    let id = pc_id(machine_id);
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(file, &id);
    id
}

/// PC hash, never the machine-id itself.
pub fn pc_id(machine_id: &str) -> String {
    let hash = Sha256::digest(format!("last1-panel:{}", machine_id.trim()));
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Masks the host name then the user name everywhere in the text, whole words only
/// (`max` doesn't touch `maxFrameRate`). A distro's default host name isn't personal
/// (and masking it would mangle package names).
pub fn scrub(text: &str, user: &str, host: &str) -> String {
    let mut text = text.to_string();
    for (name, mask) in [(host, "<pc>"), (user, "<utilisateur>")] {
        let generic = ["", "localhost", "cachyos", "archlinux", "root"].contains(&name);
        if !generic && name.len() >= 3 && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) {
            text = replace_word(&text, name, mask);
        }
    }
    text
}

fn replace_word(text: &str, word: &str, mask: &str) -> String {
    let inside = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(word) {
        // char before: in what's left, or at the end of what's already written
        let before = rest[..at].chars().last().or_else(|| out.chars().last());
        let after = rest[at + word.len()..].chars().next();
        out.push_str(&rest[..at]);
        if before.is_some_and(inside) || after.is_some_and(inside) {
            out.push_str(word);
        } else {
            out.push_str(mask);
        }
        rest = &rest[at + word.len()..];
    }
    out.push_str(rest);
    out
}

/// The report to send, if one is due: a new match since the last one (`game`), at least
/// 10 min after it, no recent failure. The very first one goes out right after consent,
/// for the hardware (`firstboot`). Returns its hash and occasion.
pub fn due(
    report: &Report,
    hyprland: Option<&crate::display::hypr_health::Health>,
    state: &State,
    now: i64,
) -> Option<(String, &'static str)> {
    let first = state.sent_at == 0;
    if (report.sessions.is_empty() && !first) || now < state.retry_at || now - state.sent_at < EVERY {
        return None;
    }

    let sum = content_sum(report, hyprland);
    let occasion = if report.sessions.is_empty() { "firstboot" } else { "game" };
    (sum != state.sum).then_some((sum, occasion))
}

/// Hash of the matches, so it's one report per new match, not every time some check
/// moves (shaders compiling, update...). Also changes when Hyprland complains about
/// something new in the config (after an update).
pub fn content_sum(report: &Report, hyprland: Option<&crate::display::hypr_health::Health>) -> String {
    let content = match hyprland {
        Some(h) => serde_json::json!({ "sessions": report.sessions, "hyprland": h }),
        None => serde_json::json!({ "sessions": report.sessions }),
    };
    Sha256::digest(content.to_string()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The PC's hardware under stable keys (the diagnostic `facts` get translated), for
/// last1.fun's per-PC hardware table. `root` is `/` or a test folder.
pub fn system(root: &Path, gpus: &[Gpu]) -> BTreeMap<&'static str, String> {
    let read = |path: &str| fs::read_to_string(root.join(path)).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut system = BTreeMap::new();
    let cpuinfo = read("proc/cpuinfo");
    if let Some(cpu) = cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name").map(|v| v.trim_start_matches([' ', '\t', ':']).to_string()))
    {
        system.insert("cpu", cpu);
    }

    // main gpu: the boot one, else the first
    if let Some(gpu) = gpus.iter().find(|g| g.boot_vga).or(gpus.first()) {
        system
            .insert("gpu", gpu.name.clone().unwrap_or_else(|| format!("{:04x}:{:04x}", gpu.vendor_id, gpu.device_id)));
    }
    if let Some(kib) = read("proc/meminfo")
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok())
    {
        system.insert("ram", format!("{} Gio", (kib + 524_288) / 1_048_576));
    }

    // PC or motherboard model, minus the vendors' placeholder text
    let machine = read("sys/class/dmi/id/product_name");
    let placeholder =
        ["", "To Be Filled By O.E.M.", "System Product Name", "Default string"].contains(&machine.as_str());
    if !placeholder {
        system.insert("machine", machine);
    }

    let os = os_name(&read("etc/os-release"));
    if !os.is_empty() {
        system.insert("os", os);
    }
    let kernel = read("proc/sys/kernel/osrelease");
    if !kernel.is_empty() {
        system.insert("kernel", kernel);
    }
    system
}

/// Sends the report (`body`). True if it got stored (201) or today's is already there
/// (204). `pending` holds the body while sending.
pub fn post(exec: &dyn Exec, body: &str, pending: &Path) -> bool {
    let sent = fs::write(pending, body).is_ok()
        && exec
            .run_ok(
                "curl",
                &[
                    "-fsS".to_string(),
                    "--proto".into(),
                    "=https".into(),
                    "--max-time".into(),
                    "30".into(),
                    "-H".into(),
                    "Content-Type: application/json".into(),
                    "--data-binary".into(),
                    format!("@{}", pending.display()),
                    "-o".into(),
                    "/dev/null".into(),
                    URL.into(),
                ],
            )
            .is_ok();
    let _ = fs::remove_file(pending);
    sent
}

/// Consent withdrawn: last1.fun deletes every report from this PC.
pub fn withdraw(exec: &dyn Exec, pc: &str) -> bool {
    let args = ["-fsS", "--proto", "=https", "--max-time", "30", "-X", "DELETE", "-o", "/dev/null"]
        .map(String::from)
        .into_iter()
        .chain([format!("{URL}/{pc}")])
        .collect::<Vec<_>>();
    exec.run_ok("curl", &args).is_ok()
}

/// Request body (`POST URL`), masked.
#[allow(clippy::too_many_arguments)]
pub fn body(
    report: &Report,
    occasion: &str,
    version: &str,
    pc: &str,
    system: &BTreeMap<&'static str, String>,
    user: &str,
    host: &str,
    hyprland: Option<&crate::display::hypr_health::Health>,
) -> String {
    let diagnostic = serde_json::json!({ "checks": report.checks, "facts": report.facts, "sessions": report.sessions });
    let mut body = serde_json::json!({
        "product": "last1-panel",
        "appVersion": version,
        "occasion": occasion,
        "pc": pc,
        "consent": true,
        "diagnostic": diagnostic,
        "system": system,
    });

    // what Hyprland complains about in the config (deprecated stuff, errors), Hyprland only
    if let Some(health) = hyprland {
        body["hyprland"] = serde_json::json!(health);
    }
    scrub(&body.to_string(), user, host)
}

/// Distro name (/etc/os-release, PRETTY_NAME).
pub fn os_name(os_release: &str) -> String {
    os_release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map(|value| value.trim().trim_matches('"').to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pc_id_stays_once_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pc-id");
        let first = kept_pc_id(&file, "aaaa\n");
        assert_eq!(first, pc_id("aaaa"));
        assert_eq!(kept_pc_id(&file, "bbbb\n"), first, "machine-id changed: same hash");
    }
    use crate::system::sessions::GameSession;

    fn report(sessions: usize) -> Report {
        Report {
            checks: Vec::new(),
            facts: vec![
                ("Processeur".into(), "Intel(R) Core(TM) i5-10400".into()),
                ("Derniers jeux lancés".into(), "ARC Raiders".into()),
                ("Dossier".into(), "/home/robin/Jeux sur robin-pc".into()),
            ],
            sessions: (0..sessions)
                .map(|_| GameSession {
                    program: "PioneerGame.exe".into(),
                    started: "2026-10-19 21:04".into(),
                    minutes: 32.0,
                    fps_average: 58.0,
                    fps_one_percent_low: 31.0,
                    cpu_load: 45.0,
                    gpu_load: 60.0,
                    gpu_clock: 1900.0,
                    limit: "cpu",
                    ..Default::default()
                })
                .collect(),
            text: "robin".into(),
            go_to_linux: false,
        }
    }

    #[test]
    fn nothing_personal_is_sent() {
        let system = BTreeMap::from([("os", "Arch Linux".to_string()), ("kernel", "7.2.7-arch1-1".to_string())]);
        let hyprland = crate::display::hypr_health::Health {
            version: "0.57.1".into(),
            deprecated: vec!["dwindle:special_scale_factor: Use workspace rules to achieve the same effect".into()],
            config_errors: vec!["/home/robin/.config/hypr/hyprland.lua:12: unknown config key 'x'".into()],
        };
        let body = body(
            &report(1),
            "game",
            "0.1.0.r40",
            &pc_id("0123456789abcdef\n"),
            &system,
            "robin",
            "robin-pc",
            Some(&hyprland),
        );
        assert!(!body.contains("robin"), "{body}");
        assert!(body.contains("/home/<utilisateur>/Jeux sur <pc>"), "{body}");
        assert_eq!(scrub("maxFrameRate max", "max", ""), "maxFrameRate <utilisateur>");
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["product"], "last1-panel");
        assert_eq!(json["consent"], true);
        assert_eq!(json["pc"].as_str().unwrap().len(), 16);
        assert_eq!(json["diagnostic"]["sessions"][0]["fpsAverage"], 58.0);
        assert_eq!(
            json["hyprland"]["deprecated"][0],
            "dwindle:special_scale_factor: Use workspace rules to achieve the same effect"
        );
        assert_eq!(
            json["hyprland"]["configErrors"][0],
            "/home/<utilisateur>/.config/hypr/hyprland.lua:12: unknown config key 'x'"
        );
        // the copy-paste text isn't sent
        assert!(json["diagnostic"].get("text").is_none());
        // generic names: left alone
        assert_eq!(scrub("cachyos-settings", "j", "cachyos"), "cachyos-settings");
    }

    fn due_(report: &Report, state: &State, now: i64) -> Option<(String, &'static str)> {
        due(report, None, state, now)
    }

    #[test]
    fn after_each_new_game() {
        let now = 1_800_000_000;
        // very first report right after consent: hardware, no match
        assert_eq!(due_(&report(0), &State::default(), now).unwrap().1, "firstboot");
        let (sum, occasion) = due_(&report(1), &State::default(), now).unwrap();
        assert_eq!(occasion, "game");
        let sent = State { sent_at: now, sum: sum.clone(), retry_at: 0 };
        assert_eq!(due_(&report(0), &sent, now + EVERY), None, "after that, only after matches");
        assert_eq!(due_(&report(2), &sent, now + 60), None, "under 10 minutes");
        assert_eq!(due_(&report(1), &sent, now + EVERY), None, "nothing changed");
        assert!(due_(&report(2), &sent, now + EVERY).is_some());
        let failed = State { retry_at: now + RETRY, ..State::default() };
        assert_eq!(due_(&report(1), &failed, now + 60), None, "recent failure");
        // Hyprland complains about something new (update): sent again
        let health = crate::display::hypr_health::Health {
            version: "0.57.1".into(),
            deprecated: vec!["dwindle:special_scale_factor: x".into()],
            config_errors: Vec::new(),
        };
        let (sum, _) = due(&report(1), Some(&health), &State::default(), now).unwrap();
        let sent = State { sent_at: now, sum, retry_at: 0 };
        assert_eq!(due(&report(1), Some(&health), &sent, now + EVERY), None);
        let fixed = crate::display::hypr_health::Health { deprecated: Vec::new(), ..health };
        assert!(due(&report(1), Some(&fixed), &sent, now + EVERY).is_some());
    }

    #[test]
    fn hardware_under_stable_keys() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("proc/cpuinfo", "processor\t: 0\nmodel name\t: AMD Ryzen 7 5800X3D 8-Core Processor\n");
        write("proc/meminfo", "MemTotal:       32768000 kB\n");
        write("sys/class/dmi/id/product_name", "To Be Filled By O.E.M.\n");
        write("etc/os-release", "PRETTY_NAME=\"CachyOS\"\n");
        write("proc/sys/kernel/osrelease", "6.17.2-2-cachyos\n");
        let gpu = Gpu {
            card: "card1".into(),
            pci_slot: "0000:03:00.0".into(),
            vendor: crate::system::gpu::Vendor::Amd,
            vendor_id: 0x1002,
            device_id: 0x744c,
            name: Some("Radeon RX 7900 XTX".into()),
            driver: Some("amdgpu".into()),
            driver_version: None,
            boot_vga: true,
            integrated: false,
            games: true,
            connectors: vec![],
        };
        let system = system(dir.path(), &[gpu]);
        assert_eq!(system["cpu"], "AMD Ryzen 7 5800X3D 8-Core Processor");
        assert_eq!(system["gpu"], "Radeon RX 7900 XTX");
        assert_eq!(system["ram"], "31 Gio");
        assert_eq!(system["os"], "CachyOS");
        assert_eq!(system["kernel"], "6.17.2-2-cachyos");
        // vendor placeholder text: no model
        assert!(!system.contains_key("machine"));
    }

    #[test]
    fn withdrawing_erases_this_pc_reports() {
        let exec = crate::exec::FakeExec::new().on("curl", "");
        assert!(withdraw(&exec, "0123456789abcdef"));
        let (program, args) = exec.calls().pop().unwrap();
        assert_eq!(program, "curl");
        assert!(args.windows(2).any(|w| w == ["-X", "DELETE"]));
        assert_eq!(args.last().unwrap(), "https://last1.fun/api/public/performance/0123456789abcdef");
    }

    #[test]
    fn reads_the_distribution_and_keeps_state() {
        assert_eq!(os_name("NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n"), "Arch Linux");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/sharing.json");
        let state = State { sent_at: 5, sum: "ab".into(), retry_at: 7 };
        state.save(&path);
        assert_eq!(State::load(&path), state);
        assert_eq!(State::load(&dir.path().join("absent")), State::default());
    }
}
