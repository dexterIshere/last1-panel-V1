//! Performance reports: Last1 Panel sends none. It used to ask the player whether to
//! share them with last1.fun (`shareReports` in settings.json); that question and every
//! send are gone. A PC whose player had said yes asks last1.fun, once and silently, to
//! erase what it sent (session service, cli.rs), then forgets the answer. Testers' PCs
//! (`/var/lib/gtl/testeur`) go through go-to-linux, which sends its own reports.

use crate::exec::Exec;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

pub const URL: &str = "https://last1.fun/api/public/performance";

/// This PC's id hash (from /etc/machine-id), the one its reports were sent under.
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
    pc_id(machine_id)
}

/// PC hash, never the machine-id itself.
pub fn pc_id(machine_id: &str) -> String {
    let hash = Sha256::digest(format!("last1-panel:{}", machine_id.trim()));
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// last1.fun deletes every report from this PC (204 even when there's none).
pub fn withdraw(exec: &dyn Exec, pc: &str) -> bool {
    let args = ["-fsS", "--proto", "=https", "--max-time", "30", "-X", "DELETE", "-o", "/dev/null"]
        .map(String::from)
        .into_iter()
        .chain([format!("{URL}/{pc}")])
        .collect::<Vec<_>>();
    exec.run_ok("curl", &args).is_ok()
}

/// What sharing left on this PC: the kept PC id, the last send, the daily-question stamp.
pub fn forget_local(config_dir: &Path, cache_dir: &Path) {
    for file in [
        config_dir.join("pc-id"),
        cache_dir.join("sharing.json"),
        cache_dir.join("sharing.pending"),
        cache_dir.join("sharing-asked"),
    ] {
        let _ = fs::remove_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pc_id_is_the_kept_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pc-id");
        assert_eq!(kept_pc_id(&file, "aaaa\n"), pc_id("aaaa"));
        assert!(!file.exists(), "nothing written");
        fs::write(&file, pc_id("aaaa")).unwrap();
        assert_eq!(kept_pc_id(&file, "bbbb\n"), pc_id("aaaa"), "machine-id changed: same hash");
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
    fn local_traces_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let (config, cache) = (dir.path().join("config"), dir.path().join("cache"));
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&cache).unwrap();
        for file in [config.join("pc-id"), cache.join("sharing.json"), cache.join("sharing-asked")] {
            fs::write(file, "x").unwrap();
        }
        fs::write(config.join("settings.json"), "{}").unwrap();
        forget_local(&config, &cache);
        assert!(!config.join("pc-id").exists() && !cache.join("sharing.json").exists());
        assert!(!cache.join("sharing-asked").exists());
        assert!(config.join("settings.json").exists(), "settings stay");
    }
}
