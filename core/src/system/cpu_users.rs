//! What eats the cpu during a match: cpu time per program (/proc/<pid>/stat)
//! between two service samples. Goes into the match report (`fossilize_replay 310 %`):
//! the game, but also what steals cpu from it (Steam shaders, swap, browser...).
//!
//! Steam's shader compile (fossilize_replay) can run during the game on every
//! core, so it goes to SCHED_IDLE and the game always wins.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Name, cpu time and start time (clock ticks) of each process, by pid.
pub type Snapshot = BTreeMap<u32, (String, u64, u64)>;

/// Name (comm), cpu time (utime + stime) and starttime from a `/proc/<pid>/stat`.
fn parse_stat(text: &str) -> Option<(String, u64, u64)> {
    let (open, close) = (text.find('(')?, text.rfind(')')?);
    let name = text.get(open + 1..close)?.to_string();
    // after `)`: state (field 3), ... utime (14), stime (15)
    let fields: Vec<&str> = text.get(close + 2..)?.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    let start: u64 = fields.get(19)?.parse().ok()?;
    Some((name, utime + stime, start))
}

pub fn snapshot(proc_dir: &Path) -> Snapshot {
    fs::read_dir(proc_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let (name, time, start) = parse_stat(&fs::read_to_string(entry.path().join("stat")).ok()?)?;
            // kernel cuts names at 15 chars, `xdg-desktop-por` doesn't say which portal
            let name = if name.len() == 15 {
                full_name(&fs::read(entry.path().join("cmdline")).unwrap_or_default(), &name).unwrap_or(name)
            } else {
                name
            };
            Some((pid, (name, time, start)))
        })
        .collect()
}

/// Full name of a program with a cut name: the launched file (first arg of
/// `/proc/<pid>/cmdline`, Linux or Windows path), if it starts with the cut name.
/// A program that renames itself keeps its own name.
fn full_name(cmdline: &[u8], comm: &str) -> Option<String> {
    let first = cmdline.split(|b| *b == 0).next()?;
    let first = String::from_utf8_lossy(first);
    let base = first.rsplit(['/', '\\']).next()?.trim();
    (base.len() > comm.len() && base.starts_with(comm)).then(|| base.to_string())
}

/// Cpu used per program name between two samples (% of one core, 300% = three cores),
/// hungriest first, with how many processes have that name.
pub fn usage(before: &Snapshot, after: &Snapshot, seconds: f64) -> Vec<(String, f64, usize)> {
    // SAFETY: sysconf has no side effects.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
    // capped at every core maxed out
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let mut by_name: BTreeMap<String, f64> = BTreeMap::new();
    for (pid, (name, time, started)) in after {
        // same process in both samples only (same name, same start). A reused pid or a process
        // born in between brought all its time since start (`tracker-miner-fs 13069 %` on 12 threads)
        let Some((_, was, _)) = before.get(pid).filter(|(n, _, s)| n == name && s == started) else { continue };
        if time > was {
            *by_name.entry(name.clone()).or_default() += (time - was) as f64 / ticks / seconds * 100.0;
        }
    }

    for percent in by_name.values_mut() {
        *percent = percent.min(cores * 100.0);
    }
    let count = |name: &str| after.values().filter(|(n, _, _)| n == name).count();
    let mut list: Vec<(String, f64, usize)> = by_name
        .into_iter()
        .filter(|(_, percent)| *percent >= 5.0)
        .map(|(name, percent)| {
            let n = count(&name);
            (name, percent, n)
        })
        .collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1));
    list
}

/// Sends Steam's shader compile (`fossilize_replay`, cut at 15 chars by the kernel)
/// to the background: SCHED_IDLE on each of its threads. True if it was running.
pub fn shaders_to_background(proc_dir: &Path, snapshot: &Snapshot) -> bool {
    let mut found = false;
    for (pid, (name, _, _)) in snapshot {
        if !name.starts_with("fossilize_repl") {
            continue;
        }
        found = true;
        let tasks = fs::read_dir(proc_dir.join(pid.to_string()).join("task")).into_iter().flatten().flatten();
        for task in tasks {
            if let Some(tid) = task.file_name().to_str().and_then(|t| t.parse::<i32>().ok()) {
                let param = libc::sched_param { sched_priority: 0 };
                // SAFETY: moving one of the user's own processes to SCHED_IDLE needs no
                // special rights, it just fails with no effect otherwise.
                unsafe { libc::sched_setscheduler(tid, libc::SCHED_IDLE, &param) };
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_time_is_read_per_program() {
        let stat = "4242 (fossilize_repla) S 1 4242 4242 0 -1 4194560 100 0 0 0 1500 300 0 0 39 19 8 0 100 0 0";
        assert_eq!(parse_stat(stat), Some(("fossilize_repla".into(), 1800, 100)));
        // a name with spaces and parens
        let game = "77 (Main (game) x) R 1 77 77 0 -1 0 0 0 0 0 10 5 0 0 20 0 30 0 1 0 0";
        assert_eq!(parse_stat(game), Some(("Main (game) x".into(), 15, 1)));

        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as u64;
        let before: Snapshot = [
            (1, ("game".to_string(), 0, 10)),
            (2, ("fossilize_repla".to_string(), 0, 10)),
            (4, ("old".to_string(), 0, 10)),
        ]
        .into();
        let after: Snapshot = [
            (1, ("game".to_string(), ticks * 20, 10)),
            (2, ("fossilize_repla".to_string(), ticks * 10, 10)),
            (3, ("new".to_string(), 999_999, 500)),
            // pid 4 reused by another process (same name, different start)
            (4, ("old".to_string(), 999_999, 600)),
        ]
        .into();
        let list = usage(&before, &after, 20.0);
        assert_eq!(list, [("game".to_string(), 100.0, 1), ("fossilize_repla".to_string(), 50.0, 1)]);
        // never more than every core
        let cores = std::thread::available_parallelism().unwrap().get() as f64;
        let after: Snapshot = [(1, ("game".to_string(), 1_000_000 * ticks, 10))].into();
        assert_eq!(usage(&before, &after, 20.0)[0].1, cores * 100.0);
    }

    #[test]
    fn cut_names_are_made_whole() {
        let cmdline = b"/usr/lib/xdg-desktop-portal-hyprland\0--verbose\0";
        assert_eq!(full_name(cmdline, "xdg-desktop-por").as_deref(), Some("xdg-desktop-portal-hyprland"));
        let wine = b"C:\\Games\\ARC Raiders\\PioneerGame-Win64-Shipping.exe\0";
        assert_eq!(full_name(wine, "PioneerGame-Win").as_deref(), Some("PioneerGame-Win64-Shipping.exe"));
        // a program that renames itself keeps its name, kernel threads have no cmdline
        assert_eq!(full_name(b"/usr/bin/python3\0/usr/bin/tracker\0", "tracker-miner-f"), None);
        assert_eq!(full_name(b"", "kworker/u64:2-e"), None);

        let dir = tempfile::tempdir().unwrap();
        for (pid, comm, cmd) in [
            (10, "xdg-desktop-por", "/usr/lib/xdg-desktop-portal-gtk"),
            (11, "xdg-desktop-por", "/usr/lib/xdg-desktop-portal-gtk"),
        ] {
            let proc = dir.path().join(pid.to_string());
            fs::create_dir_all(&proc).unwrap();
            fs::write(proc.join("stat"), format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 7 0 0"))
                .unwrap();
            fs::write(proc.join("cmdline"), format!("{cmd}\0")).unwrap();
        }
        let before = snapshot(dir.path());
        assert_eq!(before[&10].0, "xdg-desktop-portal-gtk");
        let mut after = before.clone();
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as u64;
        after.get_mut(&10).unwrap().1 += ticks * 10;
        assert_eq!(usage(&before, &after, 20.0), [("xdg-desktop-portal-gtk".to_string(), 50.0, 2)]);
    }
}
