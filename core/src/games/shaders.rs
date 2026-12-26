//! Shaders Steam compiles in the background ("Processing Vulkan shaders",
//! fossilize_replay, after a game or driver update): which game, and how far
//! along. Progress is read the way Steam reads it, from the control block it
//! shares with fossilize_replay (Fossilize's
//! fossilize_external_replayer_control_block.hpp).
//!
//! Steam creates that block (/dev/shm/fossilize-external-<steam pid>-<n>) and
//! unlinks it right away. fossilize_replay keeps it mapped but closes its fd,
//! so only Steam holds it open: we get the name from fossilize_replay's
//! /proc/<pid>/maps and the content through Steam's /proc/<pid>/fd.

use super::{steam, vdf};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Steam's dev settings, read when it starts.
const STEAM_DEV: &str = "steam_dev.cfg";
/// Cores Steam gives fossilize_replay. Few by default, so it drags on for
/// tens of minutes.
const THREADS_KEY: &str = "unShaderBackgroundProcessingThreads";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Precache {
    /// Game being compiled (Steam name, else "AppId N").
    pub game: Option<String>,
    /// Work done out of `total`, same as Steam's percentage. None: not
    /// started yet, or block unreadable.
    pub done: Option<u32>,
    pub total: Option<u32>,
    /// Control block found and read (false: Flatpak Steam, other version).
    pub readable: bool,
    /// fossilize_replay processes (the master and its workers).
    pub processes: u32,
    /// CPU time they used, in 1/100 s. The UI turns it into busy cores, proof
    /// it's moving even without a percentage.
    pub cpu_ticks: u64,
    /// How long it's been running, in seconds.
    pub running_secs: Option<u64>,
    /// Cores Steam gives it (`--num-threads`), and the CPU's core count.
    pub threads: Option<u32>,
    pub cores: u32,
    /// Steam started before it got every core. Restart it and it uses them all.
    pub restart_to_speed_up: bool,
}

/// Cores we give Steam for compiling: all of them. It stops anyway when a
/// game starts.
pub fn cores() -> u32 {
    std::thread::available_parallelism().map_or(4, |n| n.get() as u32)
}

/// Cores steam_dev.cfg gives the compile.
pub fn configured_threads(steam_root: &Path) -> Option<u32> {
    let text = fs::read_to_string(steam_root.join(STEAM_DEV)).ok()?;
    text.lines().find_map(|line| {
        let (key, value) = line.trim().split_once(char::is_whitespace)?;
        (key == THREADS_KEY).then(|| value.trim().trim_matches('"').parse().ok()).flatten()
    })
}

/// Sets `cores` in steam_dev.cfg, keeping other lines (and a bigger number
/// already there). True if it changed. Steam reads it on next start.
pub fn give_cores(steam_root: &Path, cores: u32) -> std::io::Result<bool> {
    if configured_threads(steam_root).is_some_and(|threads| threads >= cores) {
        return Ok(false);
    }
    let path = steam_root.join(STEAM_DEV);
    let old = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> =
        old.lines().filter(|line| line.split_whitespace().next() != Some(THREADS_KEY)).map(str::to_string).collect();
    lines.push(format!("{THREADS_KEY} {cores}"));
    fs::write(&path, lines.join("\n") + "\n")?;
    Ok(true)
}

/// When a process started (from /proc/uptime).
fn started_at(proc_dir: &Path, process: &Path) -> Option<SystemTime> {
    let (_, start) = cpu_and_start(process)?;
    let uptime = fs::read_to_string(proc_dir.join("uptime")).ok()?.split_whitespace().next()?.parse::<f64>().ok()?;
    SystemTime::now().checked_sub(Duration::from_secs_f64((uptime - start as f64 / 100.0).max(0.0)))
}

/// Is Steam compiling with fewer cores than it'd get after a restart? Use the
/// count it passed fossilize_replay, else check if Steam started before
/// steam_dev.cfg gave it every core.
fn slow(proc_dir: &Path, steam_root: Option<&Path>, threads: Option<u32>, cores: u32) -> bool {
    if let Some(threads) = threads {
        return threads < cores;
    }
    let Some(root) = steam_root else { return false };
    if configured_threads(root).is_none_or(|threads| threads < cores) {
        return true;
    }
    let written = fs::metadata(root.join(STEAM_DEV)).and_then(|m| m.modified()).ok();
    let steam = fs::read_dir(proc_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .find(|entry| fs::read_to_string(entry.path().join("comm")).is_ok_and(|comm| comm.trim() == "steam"));
    let started = steam.and_then(|entry| started_at(proc_dir, &entry.path()));
    matches!((started, written), (Some(started), Some(written)) if started < written)
}

/// CPU time of a process (utime + stime, in clock ticks, 100/s on Linux) and
/// its start time in ticks since boot (/proc/<pid>/stat, fields 14, 15, 22).
fn cpu_and_start(process: &Path) -> Option<(u64, u64)> {
    let stat = fs::read_to_string(process.join("stat")).ok()?;
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let field = |n: usize| fields.get(n - 3)?.parse::<u64>().ok();
    Some((field(14)? + field(15)?, field(22)?))
}

/// The running compile, if any.
pub fn running(proc_dir: &Path, steam_root: Option<&Path>) -> Option<Precache> {
    running_with(proc_dir, steam_root, cores())
}

fn running_with(proc_dir: &Path, steam_root: Option<&Path>, cores: u32) -> Option<Precache> {
    let mut found: Option<(PathBuf, Vec<String>)> = None;
    let (mut processes, mut cpu_ticks) = (0, 0);
    for entry in fs::read_dir(proc_dir).ok()?.flatten() {
        if !entry.file_name().to_str().is_some_and(|name| name.chars().all(|c| c.is_ascii_digit())) {
            continue;
        }
        // program name, cut to 15 chars by the kernel
        if fs::read_to_string(entry.path().join("comm")).map(|comm| comm.trim().to_string()).ok().as_deref()
            != Some("fossilize_repla")
        {
            continue;
        }
        processes += 1;
        cpu_ticks += cpu_and_start(&entry.path()).map_or(0, |(ticks, _)| ticks);
        let args: Vec<String> = fs::read(entry.path().join("cmdline"))
            .unwrap_or_default()
            .split(|&b| b == 0)
            .filter(|arg| !arg.is_empty())
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect();
        // the master (the one Steam starts) has everything, the others work for it
        let master = args.iter().any(|arg| arg == "--master-process");
        if master || found.is_none() {
            found = Some((entry.path(), args));
        }
    }

    let (process, args) = found?;
    let uptime = fs::read_to_string(proc_dir.join("uptime"))
        .ok()
        .and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok());
    let running_secs =
        cpu_and_start(&process).zip(uptime).map(|((_, start), uptime)| (uptime as u64).saturating_sub(start / 100));
    let game = args.iter().find_map(|arg| compiled_app(arg)).map(|id| {
        let known = steam_root.map(steam::libraries).unwrap_or_default();
        known.iter().find_map(|library| manifest_name(library, id)).unwrap_or_else(|| format!("AppId {id}"))
    });

    let block = control_block(proc_dir, &process);
    let progress = block.as_deref().and_then(condensed);
    let threads = args.iter().position(|arg| arg == "--num-threads").and_then(|i| args.get(i + 1)?.parse().ok());
    Some(Precache {
        game,
        done: progress.and_then(|p| p.map(|p| p.0)),
        total: progress.and_then(|p| p.map(|p| p.1)),
        readable: progress.is_some(),
        processes,
        cpu_ticks,
        running_secs,
        threads,
        cores,
        restart_to_speed_up: slow(proc_dir, steam_root, threads, cores),
    })
}

/// Game in ".../steamapps/shadercache/<appid>/...". Only its number is taken from there: its
/// files are read in the libraries Steam knows, never in a folder another process names.
fn compiled_app(arg: &str) -> Option<u32> {
    arg.split_once("/steamapps/shadercache/")?.1.split('/').next()?.parse().ok()
}

/// Library and AppId of the game being compiled.
pub fn running_game(proc_dir: &Path, steam_root: Option<&Path>) -> Option<(PathBuf, u32)> {
    let id = fs::read_dir(proc_dir).ok()?.flatten().find_map(|entry| {
        let comm = fs::read_to_string(entry.path().join("comm")).ok()?;
        if comm.trim() != "fossilize_repla" {
            return None;
        }
        let cmdline = fs::read(entry.path().join("cmdline")).ok()?;
        cmdline.split(|&b| b == 0).find_map(|arg| compiled_app(&String::from_utf8_lossy(arg)))
    })?;
    let known = steam::libraries(steam_root?);
    known.into_iter().find(|library| manifest_name(library, id).is_some()).map(|library| (library, id))
}

/// Game name from its appmanifest.
fn manifest_name(library: &Path, app_id: u32) -> Option<String> {
    let text = fs::read_to_string(library.join(format!("steamapps/appmanifest_{app_id}.acf"))).ok()?;
    vdf::parse(&text).ok()?.block("AppState")?.text("name").map(str::to_string)
}

/// This compile's control block: name from fossilize_replay's memory, content
/// through the fd Steam keeps open (Steam from the name, else fossilize_replay's parent).
fn control_block(proc_dir: &Path, process: &Path) -> Option<Vec<u8>> {
    let maps = fs::read_to_string(process.join("maps")).ok()?;
    let path = maps.lines().find_map(|line| {
        let start = line.find("/fossilize-external-")?;
        let begin = line[..start].rfind(' ').map_or(0, |i| i + 1);
        Some(line[begin..].trim_end_matches(" (deleted)").to_string())
    })?;
    // some Fossilize versions leave the block in /dev/shm
    if let Ok(block) = fs::read(&path) {
        return Some(block);
    }

    let name = Path::new(&path).file_name()?.to_string_lossy().into_owned();
    let creator = name.strip_prefix("fossilize-external-")?.split('-').next()?.to_string();
    let parent = fs::read_to_string(process.join("status")).ok().and_then(|status| {
        status.lines().find_map(|line| line.strip_prefix("PPid:").map(|pid| pid.trim().to_string()))
    });
    [Some(creator), parent].into_iter().flatten().find_map(|pid| {
        fs::read_dir(proc_dir.join(pid).join("fd")).ok()?.flatten().find_map(|fd| {
            let target = fs::read_link(fd.path()).ok()?;
            let target = target.file_name()?.to_string_lossy();
            (target.trim_end_matches(" (deleted)") == name).then(|| fs::read(fd.path()).ok()).flatten()
        })
    })
}

/// Block layouts per Fossilize version (u32 field offsets, worked out from its
/// headers). The right one is where the ring fields check out, same check
/// fossilize_replay does.
struct Layout {
    size: u64,
    ring_offset: usize,
    ring_size: usize,
    progress_started: usize,
    successful_modules: usize,
    parsed_module_failures: usize,
    total_modules: usize,
    banned_modules: usize,
    module_validation_failures: usize,
    /// Graphics, compute, raytracing (no raytracing before Sept 2021).
    successful: [Option<usize>; 3],
    skipped: [Option<usize>; 3],
    cached: [Option<usize>; 3],
    static_total: [Option<usize>; 3],
}

/// Since Sept 2021 (raytracing). The ring moved in Oct 2023 (process heartbeats).
const fn with_raytracing(size: u64, ring_offset: usize) -> Layout {
    Layout {
        size,
        ring_offset,
        ring_size: ring_offset + 4,
        progress_started: 108,
        successful_modules: 8,
        parsed_module_failures: 80,
        total_modules: 96,
        banned_modules: 100,
        module_validation_failures: 104,
        successful: [Some(12), Some(16), Some(20)],
        skipped: [Some(24), Some(28), Some(32)],
        cached: [Some(36), Some(40), Some(44)],
        static_total: [Some(116), Some(120), Some(124)],
    }
}

/// Sept 2020 to Sept 2021.
const fn without_raytracing(size: u64, ring_offset: usize) -> Layout {
    Layout {
        size,
        ring_offset,
        ring_size: ring_offset + 4,
        progress_started: 84,
        successful_modules: 8,
        parsed_module_failures: 60,
        total_modules: 72,
        banned_modules: 76,
        module_validation_failures: 80,
        successful: [Some(12), Some(16), None],
        skipped: [Some(20), Some(24), None],
        cached: [Some(28), Some(32), None],
        static_total: [Some(92), Some(96), None],
    }
}

const LAYOUTS: [Layout; 5] = [
    with_raytracing(3244, 3236),
    with_raytracing(2220, 2212),
    without_raytracing(2192, 2184),
    without_raytracing(2180, 2172),
    without_raytracing(124, 116),
];

const MAGIC: u32 = 0x19bc_de1d;

/// Progress (done, total), same math as Steam
/// (ExternalReplayer::compute_condensed_progress): graphics, compute and
/// raytracing, modules count for a tenth, cached stuff barely counts.
/// None: unreadable block. Some(None): not started yet.
fn condensed(block: &[u8]) -> Option<Option<(u32, u32)>> {
    let at = |offset: usize| -> Option<u64> {
        Some(u64::from(u32::from_le_bytes(block.get(offset..offset + 4)?.try_into().ok()?)))
    };
    if at(0)? != u64::from(MAGIC) {
        return None;
    }
    // same checks as fossilize_replay
    let layout = LAYOUTS.iter().find(|layout| {
        at(layout.ring_offset).zip(at(layout.ring_size)).is_some_and(|(offset, size)| {
            offset >= layout.size && size.is_power_of_two() && offset + size <= block.len() as u64
        })
    })?;
    if at(layout.progress_started)? == 0 {
        return Some(None);
    }

    let field = |offset: Option<usize>| offset.map_or(Some(0), at);
    let (mut done, mut total) = (0, 0);
    for kind in 0..3 {
        let skipped = field(layout.cached[kind])? + field(layout.skipped[kind])?;
        let static_total = field(layout.static_total[kind])?;
        let work = static_total - static_total.min(skipped);
        let weighted_skipped = skipped.div_ceil(100);
        done += field(layout.successful[kind])?.min(work) + weighted_skipped;
        total += work + weighted_skipped;
    }

    let modules = at(layout.total_modules)?;
    let decompressed = (at(layout.successful_modules)?
        + at(layout.module_validation_failures)?
        + at(layout.banned_modules)?
        + at(layout.parsed_module_failures)?)
    .min(modules);
    done += decompressed.div_ceil(10);
    total += modules.div_ceil(10);
    Some(Some((u32::try_from(done).ok()?, u32::try_from(total).ok()?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Control block like Steam makes it (64 KiB + 4 KiB, 64 KiB ring after
    /// 4 KiB), in one Fossilize version's layout.
    fn block(layout: &Layout, values: &[(Option<usize>, u32)]) -> Vec<u8> {
        let mut block = vec![0u8; 64 * 1024 + 4 * 1024];
        let mut set = |offset: usize, value: u32| block[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        set(0, MAGIC);
        set(layout.ring_offset, 4096);
        set(layout.ring_size, 64 * 1024);
        set(layout.progress_started, 1);
        for &(offset, value) in values {
            set(offset.unwrap(), value);
        }
        block
    }

    #[test]
    fn progress_is_read_like_steam_in_every_version() {
        // 10k graphics pipelines, 2.5k compiled, 1k cached, 3k modules out of 3k
        for layout in &LAYOUTS {
            let block = block(
                layout,
                &[
                    (layout.static_total[0], 10_000),
                    (layout.successful[0], 2_500),
                    (layout.cached[0], 1_000),
                    (Some(layout.total_modules), 3_000),
                    (Some(layout.successful_modules), 3_000),
                ],
            );
            assert_eq!(condensed(&block), Some(Some((2_500 + 10 + 300, 9_000 + 10 + 300))), "{}", layout.size);
            // not started yet
            let mut waiting = block.clone();
            waiting[layout.progress_started..layout.progress_started + 4].copy_from_slice(&0u32.to_le_bytes());
            assert_eq!(condensed(&waiting), Some(None));
        }
        // unknown layout, something else, truncated block: unreadable
        let mut other = block(&LAYOUTS[0], &[]);
        other[LAYOUTS[0].ring_size..LAYOUTS[0].ring_size + 4].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(condensed(&other), None);
        assert_eq!(condensed(&[0u8; 4096]), None);
        assert_eq!(condensed(&block(&LAYOUTS[0], &[])[..100]), None);
    }

    #[test]
    fn finds_the_game_and_reads_the_block_steam_keeps_open() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("SteamLibrary");
        fs::create_dir_all(library.join("steamapps")).unwrap();
        fs::write(
            library.join("steamapps/appmanifest_1962700.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\t\"1962700\"\n\t\"name\"\t\t\"Subnautica 2\"\n}\n",
        )
        .unwrap();
        let proc_dir = dir.path().join("proc");
        let process = |pid: &str, comm: &str, args: &[&str]| {
            let path = proc_dir.join(pid);
            fs::create_dir_all(path.join("fd")).unwrap();
            fs::write(path.join("comm"), format!("{comm}\n")).unwrap();
            fs::write(path.join("cmdline"), args.join("\0") + "\0").unwrap();
            path
        };
        assert_eq!(running_with(&proc_dir, Some(&library), 16), None);
        // Steam (4100) made the block and unlinked it from /dev/shm but keeps
        // its fd. fossilize_replay closed its own, the block stays mapped.
        let steam = process("4100", "steam", &["steam"]);
        let shm = dir.path().join("shm");
        fs::create_dir_all(&shm).unwrap();
        let layout = &LAYOUTS[1];
        fs::write(
            shm.join("fossilize-external-4100-3"),
            block(layout, &[(layout.static_total[0], 100), (layout.successful[0], 25)]),
        )
        .unwrap();
        std::os::unix::fs::symlink(dir.path().join("ailleurs"), steam.join("fd/12")).unwrap();
        std::os::unix::fs::symlink(shm.join("fossilize-external-4100-3"), steam.join("fd/45")).unwrap();
        let cache =
            format!("{}/steamapps/shadercache/1962700/fozpipelinesv6/steamapp_pipeline_cache.foz", library.display());
        process("4242", "fossilize_repla", &["/proc/self/exe", "--slave-process", "--shmem-fd", "7"]);
        let master = process(
            "4200",
            "fossilize_repla",
            &["fossilize_replay", &cache, "--master-process", "--shmem-fd", "98", "--num-threads", "2"],
        );
        fs::write(
            master.join("maps"),
            "5555-6666 r-xp 00000000 08:02 1 /usr/bin/fossilize_replay\n\
             7f12a0000000-7f12a0011000 rw-s 00000000 00:19 123456                     /dev/shm/fossilize-external-4100-3 (deleted)\n",
        )
        .unwrap();
        let precache = running_with(&proc_dir, Some(&library), 16).unwrap();
        assert_eq!(running_game(&proc_dir, Some(&library)), Some((library.clone(), 1962700)));
        // a folder Steam doesn't know is never read
        let steam_root = dir.path().join("Steam");
        assert_eq!(running_game(&proc_dir, Some(&steam_root)), None);
        assert_eq!(running_with(&proc_dir, Some(&steam_root), 16).unwrap().game, Some("AppId 1962700".into()));
        // one it knows is, wherever it is
        fs::create_dir_all(steam_root.join("steamapps")).unwrap();
        fs::write(
            steam_root.join("steamapps/libraryfolders.vdf"),
            format!("\"libraryfolders\" {{ \"1\" {{ \"path\" \"{}\" }} }}", library.display()),
        )
        .unwrap();
        assert_eq!(running_game(&proc_dir, Some(&steam_root)), Some((library.clone(), 1962700)));
        assert_eq!(running_with(&proc_dir, Some(&steam_root), 16).unwrap().game, Some("Subnautica 2".into()));
        assert_eq!(
            precache,
            Precache {
                game: Some("Subnautica 2".into()),
                done: Some(25),
                total: Some(100),
                readable: true,
                processes: 2,
                cpu_ticks: 0,
                running_secs: None,
                threads: Some(2),
                cores: 16,
                restart_to_speed_up: true,
            }
        );
        // CPU time of both processes, and uptime (started 600 s after boot, 3000 s ago)
        let stat = |ticks: u64, start: u64| {
            format!("4200 (fossilize_repla) S 4100 4100 0 0 -1 0 0 0 0 0 {ticks} 50 0 0 39 19 1 0 {start} 0 0\n")
        };
        fs::write(master.join("stat"), stat(1000, 60_000)).unwrap();
        fs::write(proc_dir.join("4242/stat"), stat(250, 61_000)).unwrap();
        fs::write(proc_dir.join("uptime"), "3600.42 1000.00\n").unwrap();
        let alive = running_with(&proc_dir, Some(&library), 16).unwrap();
        assert_eq!((alive.processes, alive.cpu_ticks, alive.running_secs), (2, 1350, Some(3000)));
        // other pid namespace (pid in the name isn't the one we see): use
        // fossilize_replay's parent
        fs::rename(&steam, proc_dir.join("4101")).unwrap();
        fs::write(master.join("status"), "Name:\tfossilize_repla\nPPid:\t4101\n").unwrap();
        assert_eq!(running_with(&proc_dir, Some(&library), 16).unwrap().done, Some(25));
        // block not found: still report the compile, just no progress
        fs::remove_file(proc_dir.join("4101/fd/45")).unwrap();
        assert_eq!(
            running_with(&proc_dir, Some(&library), 16),
            Some(Precache {
                game: Some("Subnautica 2".into()),
                done: None,
                total: None,
                readable: false,
                processes: 2,
                cpu_ticks: 1350,
                running_secs: Some(3000),
                threads: Some(2),
                cores: 16,
                restart_to_speed_up: true,
            })
        );
    }

    #[test]
    fn steam_gets_every_core() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(configured_threads(root), None);
        fs::write(
            root.join(STEAM_DEV),
            "@nClientDownloadEnableHTTP2PlatformLinux 0\nunShaderBackgroundProcessingThreads 2\n",
        )
        .unwrap();
        assert_eq!(configured_threads(root), Some(2));
        assert!(give_cores(root, 16).unwrap());
        assert_eq!(
            fs::read_to_string(root.join(STEAM_DEV)).unwrap(),
            "@nClientDownloadEnableHTTP2PlatformLinux 0\nunShaderBackgroundProcessingThreads 16\n"
        );
        assert!(!give_cores(root, 16).unwrap());
        assert!(!give_cores(root, 8).unwrap(), "a bigger number is kept");
        // no --num-threads: Steam started before the setting, needs a restart
        let proc_dir = root.join("proc");
        fs::create_dir_all(proc_dir.join("4100")).unwrap();
        fs::write(proc_dir.join("4100/comm"), "steam\n").unwrap();
        fs::write(proc_dir.join("4100/stat"), "4100 (steam) S 1 4100 0 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 100 0 0\n")
            .unwrap();
        fs::write(proc_dir.join("uptime"), "3600.00 1000.00\n").unwrap();
        assert!(slow(&proc_dir, Some(root), None, 16));
        fs::write(proc_dir.join("uptime"), "0.50 0.10\n").unwrap();
        // started after: already using every core
        fs::write(proc_dir.join("4100/stat"), "4100 (steam) S 1 4100 0 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 50 0 0\n")
            .unwrap();
        assert!(!slow(&proc_dir, Some(root), None, 16));
        assert!(slow(&proc_dir, Some(root), Some(4), 16));
        assert!(!slow(&proc_dir, Some(root), Some(16), 16));
    }
}
