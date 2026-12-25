//! Matches played, from MangoHud logs (one CSV per match,
//! `<program>_<YYYY-MM-DD_HH-MM-SS>.csv`, one line per sample). Each match gets a summary:
//! fps (average, 1% low), cpu and gpu load, and what's holding the game back. That's how
//! we see why a game drops frames on players' PCs.

use crate::games::steam::Game;
use crate::system::game_context::{self, GameContext};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSession {
    /// Program measured (Windows exe under Proton, e.g. `PioneerGame.exe`).
    pub program: String,
    /// Match start, `YYYY-MM-DD HH:MM`.
    pub started: String,
    pub minutes: f64,
    pub fps_average: f64,
    /// FPS of the slowest 1% of frames (stutter).
    pub fps_one_percent_low: f64,
    pub cpu_load: f64,
    pub gpu_load: f64,
    /// Average gpu clock (MHz).
    pub gpu_clock: f64,
    /// What's limiting: `gpu` (card maxed), `cpu` (card waiting), `cap` (fps held at a cap:
    /// vsync, frame limiter), `loading` (almost all loading: shader compile screen, frozen
    /// menus), `?`. Read back separately from the saved summary (`summary`).
    #[serde(skip_deserializing)]
    pub limit: &'static str,
    /// Card that drew the game, per MangoHud (top of its log).
    pub gpu_name: Option<String>,
    /// GPU power (W), average and peak. 0 means unknown.
    pub gpu_power: f64,
    pub gpu_power_max: f64,
    /// Peak temps (°C). 0 means unknown.
    pub gpu_temp_max: f64,
    pub cpu_temp_max: f64,
    /// Average cpu clock (MHz) and power (W). 0 means unknown.
    pub cpu_mhz: f64,
    pub cpu_power: f64,
    /// What was around the match (power source, power modes, gpu brakes...), sampled by the
    /// session service (game_context.rs).
    pub context: Option<GameContext>,
    /// All of it as short sentences for the UI (diagnostic::session_details).
    pub details: Vec<String>,
    /// The match over time (60 points max), for the graph.
    pub timeline: Vec<Point>,
    /// Stutter: frames over 50 ms and over 100 ms (MangoHud logs every frame), and the
    /// minutes of the longest ones (20 max).
    pub spikes_50: u32,
    pub spikes_100: u32,
    /// Frames that took 25 to 50 ms (game dips under 40 fps without a lone spike), and the
    /// 0.1% low (fps).
    pub frames_25_50: u32,
    pub fps_point_one_low: f64,
    pub spike_minutes: Vec<f64>,
    /// Peak vram, ram and swap (zram included) during the match, in GB. 0 means unknown.
    pub vram_max: f64,
    pub ram_max: f64,
    pub swap_max: f64,
    /// Frame generation on top of the measurement (Lossless Scaling): average fps unknown (0,
    /// in the graph too), 1% low from real frames only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated_frames: bool,
    /// Steam game it was (`name_games`), for the window only: neither in the saved summary nor
    /// in what a tester's PC sends.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub game: Option<PlayedGame>,
}

/// Game behind a program: MangoHud says `PioneerGame.exe`, the player knows ARC Raiders.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayedGame {
    pub app_id: u32,
    pub name: String,
}

/// Names each match's game, from the Steam id the service read in the game itself. A match it
/// didn't see gets the id its program always had. Unknown or uninstalled: left alone, the
/// program's name is all there is.
pub fn name_games(sessions: &mut [GameSession], installed: &[Game]) {
    let id = |s: &GameSession| s.context.as_ref().and_then(|c| c.steam_app_id);
    let mut ids: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for session in sessions.iter() {
        ids.entry(session.program.clone()).or_default().extend(id(session));
    }
    for session in sessions {
        // "Game.exe" of two different games says nothing
        let usual = ids.get(&session.program).filter(|ids| ids.len() == 1).and_then(|ids| ids.first().copied());
        session.game = id(session)
            .or(usual)
            .and_then(|id| installed.iter().find(|game| game.app_id == id))
            .map(|game| PlayedGame { app_id: game.app_id, name: game.name.clone() });
    }
}

/// One moment of the match, averaged over a slice of the log.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Point {
    /// Minutes since the start.
    pub minute: f64,
    pub fps: f64,
    /// 1% low of the slice.
    pub fps_low: f64,
    pub cpu_load: f64,
    pub gpu_load: f64,
    /// Peak memory in the slice in GB (0 = unknown): ram, swap (zram included), the game's,
    /// the card's. Over a long match this shows if the game slows down as memory fills up.
    pub ram_used: f64,
    pub swap_used: f64,
    pub game_rss: f64,
    /// Game memory pushed to swap (GB), read by the service.
    pub game_swap: f64,
    pub vram_used: f64,
    /// Slice averages (MHz, °C). 0 means unknown.
    pub gpu_clock: f64,
    pub gpu_temp: f64,
    pub cpu_mhz: f64,
    pub cpu_temp: f64,
    /// Frames over 50 ms during gameplay in the slice.
    #[serde(rename = "spikes50")]
    pub spikes_50: u32,
    /// Pages read back from swap during the slice (/proc/vmstat pswpin, read every minute by
    /// the service). The game is waiting on disk or decompression then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap_in: Option<u64>,
}

/// The log cut into equal slices (10 s at least). `generated`: frame gen on top of the
/// measurement, so fps unknown (0) and only the 1% low. `played`: gameplay rows (no
/// loading, no menus), for stutter.
fn timeline(rows: &[Row], played: &[bool], elapsed_ns: f64, generated: bool) -> Vec<Point> {
    if elapsed_ns <= 0.0 || rows.iter().all(|row| row.at.is_none()) {
        return Vec::new();
    }

    let width = (elapsed_ns / 60.0).max(10e9);
    let count = (elapsed_ns / width).ceil().max(1.0) as usize;
    let mut slices: Vec<Vec<&Row>> = vec![Vec::new(); count];
    let mut spikes = vec![0u32; count];
    for (row, played) in rows.iter().zip(played) {
        if let Some(at) = row.at {
            let i = ((at / width) as usize).min(count - 1);
            slices[i].push(row);
            spikes[i] += u32::from(*played && row.frametime > 50.0);
        }
    }

    let round = |v: f64| (v * 10.0).round() / 10.0;
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    slices
        .iter()
        .enumerate()
        .filter(|(_, slice)| !slice.is_empty())
        .map(|(i, slice)| {
            let mut frametimes: Vec<f64> = slice.iter().map(|row| row.frametime).collect();
            frametimes.sort_by(f64::total_cmp);
            let p99 = frametimes[((frametimes.len() as f64 * 0.99) as usize).min(frametimes.len() - 1)];
            let average =
                |f: fn(&Row) -> Option<f64>| round(mean(&slice.iter().filter_map(|row| f(row)).collect::<Vec<_>>()));
            let peak = |f: fn(&Row) -> Option<f64>| round(slice.iter().filter_map(|row| f(row)).fold(0.0, f64::max));
            Point {
                minute: round((i as f64 + 0.5) * width / 60e9),
                // same as the match average: frames over elapsed time. Averaging instant fps
                // blows up as soon as glued frames (Lossless Scaling) land in the samples
                fps: if generated {
                    0.0
                } else {
                    round(1000.0 * frametimes.len() as f64 / frametimes.iter().sum::<f64>())
                },
                fps_low: round(1000.0 / p99),
                cpu_load: round(mean(&slice.iter().filter_map(|row| row.cpu).collect::<Vec<_>>())),
                gpu_load: round(mean(&slice.iter().filter_map(|row| row.gpu).collect::<Vec<_>>())),
                ram_used: peak(|row| row.ram),
                swap_used: peak(|row| row.swap),
                game_rss: peak(|row| row.rss),
                game_swap: 0.0,
                vram_used: peak(|row| row.vram),
                gpu_clock: average(|row| row.clock).round(),
                gpu_temp: average(|row| row.gpu_temp),
                cpu_mhz: average(|row| row.cpu_mhz).round(),
                cpu_temp: average(|row| row.cpu_temp),
                spikes_50: spikes[i],
                swap_in: None,
            }
        })
        .collect()
}

/// Game memory the service reads every minute (minute, ram, swap), placed at the middle of
/// each slice: between two samples, or the closest one within a minute.
fn add_game_memory(timeline: &mut [Point], samples: &[(f64, f64, f64)]) {
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else { return };
    for point in timeline {
        let minute = point.minute;
        if minute < first.0 - 1.0 || minute > last.0 + 1.0 {
            continue;
        }
        let next = samples.partition_point(|s| s.0 < minute).min(samples.len() - 1);
        let after = samples[next];
        let before = samples[next.saturating_sub(1)];
        let part = if after.0 > before.0 { ((minute - before.0) / (after.0 - before.0)).clamp(0.0, 1.0) } else { 1.0 };
        let mix = |a: f64, b: f64| ((a + (b - a) * part) * 10.0).round() / 10.0;
        point.game_rss = mix(before.1, after.1);
        point.game_swap = mix(before.2, after.2);
    }
}

/// Pages read back from swap in each slice of the graph, from the counter the service
/// reads every minute (minute, pswpin). Nothing for a slice less than half covered.
fn add_swap_in(timeline: &mut [Point], minutes: f64, counter: &[(f64, u64)]) {
    let (Some(first), Some(last)) = (counter.first(), counter.last()) else { return };
    if counter.len() < 2 {
        return;
    }

    // counter value at a given minute, between two samples
    let at = |minute: f64| -> f64 {
        let next = counter.partition_point(|(m, _)| *m < minute).clamp(1, counter.len() - 1);
        let ((m0, v0), (m1, v1)) = (counter[next - 1], counter[next]);
        let (v0, v1) = (v0 as f64, v1.max(v0) as f64);
        if m1 > m0 { v0 + (v1 - v0) * ((minute - m0) / (m1 - m0)).clamp(0.0, 1.0) } else { v1 }
    };

    let width = (minutes / 60.0).max(10.0 / 60.0);
    for point in timeline {
        let start = (point.minute - width / 2.0).max(first.0);
        let end = (point.minute + width / 2.0).min(last.0);
        if end - start >= width / 2.0 {
            point.swap_in = Some((at(end) - at(start)).max(0.0).round() as u64);
        }
    }
}

/// MangoHud's logs, one per match, newest first.
fn logs(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "csv")
                && !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with("_summary.csv"))
        })
        .collect();
    // names end with the date, so sorting on that is enough
    files.sort_by_key(|path| std::cmp::Reverse(date_of(path).unwrap_or_default()));
    files
}

/// The last `count` matches of at least a minute, newest first.
pub fn recent(dir: &Path, count: usize) -> Vec<GameSession> {
    logs(dir)
        .iter()
        .filter_map(|path| {
            let mut session = summary(path)?;
            session.context = game_context::load(path);
            // MangoHud couldn't read the card (0 %, 600 MHz, 33 W on an RX 9070 mid-game):
            // use what the service got from the driver, or nothing
            if session.limit == "?"
                && let Some(c) = &session.context
            {
                if let Some(busy) = c.gpu_busy {
                    session.limit = if busy >= 80.0 { "gpu" } else { "cpu" };
                    session.gpu_load = (busy * 10.0).round() / 10.0;
                }
                session.gpu_clock = c.gpu_clock_average.map(f64::round).unwrap_or(0.0);
                session.gpu_power = c.gpu_power_average.map(|w| (w * 10.0).round() / 10.0).unwrap_or(0.0);
                session.gpu_power_max = c.gpu_power_peak.unwrap_or(0.0);
                session.gpu_temp_max = c.gpu_temp_peak.unwrap_or(0.0);
            }
            if let Some(c) = &session.context {
                add_swap_in(&mut session.timeline, session.minutes, &c.swap_in);
                add_game_memory(&mut session.timeline, &c.game_memory);
            }
            Some(session)
        })
        .filter(|session| session.minutes >= 1.0)
        .take(count)
        .collect()
}

/// A log's summary, saved next to it (`.session.json`) once the match is over. MangoHud logs
/// every frame, about 100 MB per hour at 250 fps, not something to reread every time the
/// panel opens. A log newer than its summary (match in progress) gets reread.
fn summary(path: &Path) -> Option<GameSession> {
    if let Some(session) = saved(path) {
        return Some(session);
    }
    let name = path.file_stem()?.to_string_lossy().into_owned();
    let session = summarize(&name, &fs::read_to_string(path).ok()?)?;
    if over(path) {
        save(path, &session);
    }
    Some(session)
}

fn saved(log: &Path) -> Option<GameSession> {
    let cache = log.with_extension("session.json");
    let modified = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    if modified(&cache)? < modified(log)? {
        return None;
    }
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&cache).ok()?).ok()?;
    let limit = limit_of(saved.get("limit")?.as_str()?);
    Some(GameSession { limit, ..serde_json::from_value(saved).ok()? })
}

fn save(log: &Path, session: &GameSession) {
    if let Ok(text) = serde_json::to_string(session) {
        let _ = fs::write(log.with_extension("session.json"), text);
    }
}

/// Match over for a minute: its log stopped moving.
fn over(log: &Path) -> bool {
    fs::metadata(log)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| at.elapsed().ok())
        .is_some_and(|age| age.as_secs() >= 60)
}

/// Sums up one finished match and empties its log: every frame of it, 2 GB for all of them,
/// and nothing reads it afterwards. The empty file keeps its date, the match goes by it.
/// `false` when there's nothing left to do, or the disk won't have it. Not on testers' PCs,
/// which keep the logs to look into.
pub fn empty_one_log(dir: &Path) -> bool {
    let full = |log: &&PathBuf| over(log) && fs::metadata(log).is_ok_and(|m| m.len() > 0);
    let logs = logs(dir);
    let Some(log) = logs.iter().find(full) else { return false };
    let session = summary(log);
    let emptied = fs::metadata(log).and_then(|m| m.modified()).and_then(|at| {
        let file = fs::File::options().write(true).truncate(true).open(log)?;
        file.set_modified(at)
    });
    // disk full before, room now
    if let Some(session) = session.filter(|_| saved(log).is_none()) {
        save(log, &session);
    }
    emptied.is_ok()
}

fn limit_of(limit: &str) -> &'static str {
    match limit {
        "gpu" => "gpu",
        "cpu" => "cpu",
        "cap" => "cap",
        "loading" => "loading",
        _ => "?",
    }
}

/// Disk budget for logs: 2 GB (about 20 hours at 250 fps). The newest one always stays.
const LOGS_BUDGET: u64 = 2 << 30;

/// Keeps the last `keep` logs (and their summaries) within budget. MangoHud writes one per
/// match, one frame per line.
pub fn prune(dir: &Path, keep: usize) {
    let mut used = 0u64;
    for (i, old) in logs(dir).iter().enumerate() {
        used += fs::metadata(old).map(|m| m.len()).unwrap_or(0);
        if i == 0 || (i < keep && used <= LOGS_BUDGET) {
            continue;
        }
        let _ = fs::remove_file(old);
        let _ = fs::remove_file(old.with_extension("session.json"));
        let _ = fs::remove_file(game_context::file_for(old));
        let _ = fs::remove_file(old.with_file_name(format!(
            "{}_summary.csv",
            old.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        )));
    }
}

fn date_of(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    // `Game_2026-10-18_21-04-33`: the last 19 chars
    stem.len().checked_sub(19).map(|start| stem[start..].to_string())
}

/// One line of a MangoHud log.
struct Row {
    /// Since the start of the log (ns).
    at: Option<f64>,
    fps: f64,
    frametime: f64,
    cpu: Option<f64>,
    gpu: Option<f64>,
    clock: Option<f64>,
    gpu_power: Option<f64>,
    cpu_power: Option<f64>,
    gpu_temp: Option<f64>,
    cpu_temp: Option<f64>,
    cpu_mhz: Option<f64>,
    vram: Option<f64>,
    ram: Option<f64>,
    swap: Option<f64>,
    /// Game memory (GB).
    rss: Option<f64>,
}

impl Row {
    /// Not gameplay: under 15 fps (loading, shader compile screen, game paused or in the
    /// background).
    fn loading(&self) -> bool {
        self.fps < 15.0
    }
}

/// Menus and lobbies held at a cap (30 or 60 fps, ARC Raiders): at least 2 s (3 samples
/// without timestamps) at the same rate (±2%), 65 fps max, light cpu load. Not the gpu load,
/// an RX 9070 XT claims to be busy at 30 fps in the lobby at its lowest clock. Not gameplay,
/// they'd drag the 1% low toward the cap and make the cpu look guilty.
fn menus(rows: &[Row]) -> Vec<bool> {
    let idle = |row: &Row| row.fps <= 65.0 && row.cpu.is_none_or(|c| c < 25.0);
    let long = |run: &[Row]| match (run.first().and_then(|r| r.at), run.last().and_then(|r| r.at)) {
        (Some(start), Some(end)) => end - start >= 2e9 && run.len() >= 3,
        _ => run.len() >= 3,
    };

    let mut menu = vec![false; rows.len()];
    let mut start = 0;
    while start < rows.len() {
        let mut end = start;
        if idle(&rows[start]) {
            let base = rows[start].fps;
            while end < rows.len() && idle(&rows[end]) && (rows[end].fps - base).abs() <= base * 0.02 {
                end += 1;
            }
            if long(&rows[start..end]) {
                menu[start..end].fill(true);
            }
        }
        start = end.max(start + 1);
    }
    menu
}

/// Summary of a log. `name` is its file name without `.csv`.
pub fn summarize(name: &str, text: &str) -> Option<GameSession> {
    // header is `os,cpu,gpu,...` then its values, which gives the card that drew
    let mut lines = text.lines();
    let mut gpu_name = None;
    let mut previous: Option<&str> = None;
    let header: Vec<&str> = loop {
        let line = lines.next()?;
        if line.starts_with("fps,") {
            break line.split(',').collect();
        }
        if let Some(names) = previous.filter(|p| p.starts_with("os,")) {
            let position = names.split(',').position(|name| name.trim() == "gpu");
            gpu_name = position
                .and_then(|i| line.split(',').nth(i))
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty());
        }
        previous = Some(line);
    };
    let column = |key: &str| header.iter().position(|h| h.trim() == key);
    let (fps_col, frametime_col) = (column("fps")?, column("frametime")?);
    let (cpu_col, gpu_col, clock_col, elapsed_col) =
        (column("cpu_load"), column("gpu_load"), column("gpu_core_clock"), column("elapsed"));

    let mut rows: Vec<Row> = Vec::new();
    let mut elapsed_ns = 0.0_f64;
    for line in lines {
        let values: Vec<f64> = line.split(',').map(|v| v.trim().parse().unwrap_or(f64::NAN)).collect();
        let at = |col: Option<usize>| col.and_then(|c| values.get(c).copied()).filter(|v| v.is_finite());
        let (Some(fps), Some(frametime)) = (at(Some(fps_col)), at(Some(frametime_col))) else { continue };
        if fps <= 0.0 || frametime <= 0.0 {
            continue;
        }
        // 0 means MangoHud couldn't read it
        let known = |col: Option<usize>| at(col).filter(|v| *v > 0.0);
        rows.push(Row {
            at: at(elapsed_col),
            fps,
            frametime,
            cpu: at(cpu_col),
            gpu: at(gpu_col),
            clock: at(clock_col),
            gpu_power: known(column("gpu_power")),
            cpu_power: known(column("cpu_power")),
            gpu_temp: known(column("gpu_temp")),
            cpu_temp: known(column("cpu_temp")),
            cpu_mhz: known(column("cpu_mhz")),
            vram: known(column("gpu_vram_used")),
            ram: known(column("ram_used")),
            swap: at(column("swap_used")),
            rss: known(column("process_rss")),
        });
        if let Some(e) = at(elapsed_col) {
            elapsed_ns = elapsed_ns.max(e);
        }
    }
    if rows.is_empty() {
        return None;
    }

    // Frame gen on top of MangoHud (Lossless Scaling, lsfg-vk) shows fake frames in bursts
    // glued to the real one (0.2 ms), and the 100 ms sample almost always lands on them
    // (5000 fps every line on a tester's PC, average 1670 with a 61 1% low).
    // If over half the samples are under 1 ms (no real game holds 1000+ fps for a whole
    // match) and there are real frames too, only keep the real ones. Gaps between fake
    // frames can still reach a few ms, so we can't tell how many frames are real: average
    // and graph stay unknown (0), the 1% low comes from real frames only.
    let generated = rows.iter().filter(|row| row.frametime < GENERATED_MS).count();
    let generated_frames = generated * 2 > rows.len() && rows.len() - generated >= 10;
    if generated_frames {
        rows.retain(|row| row.frametime >= GENERATED_MS);
    }

    // loading and menus are counted apart, the match is what's left. If that's almost
    // everything, it wasn't really a match
    let menu = menus(&rows);
    let skipped = |i: usize| rows[i].loading() || menu[i];
    let playing = (0..rows.len()).filter(|i| !skipped(*i)).count();
    let mostly_loading = playing * 10 < rows.len();
    // menus held at their cap, not frames frozen at 1 fps (game in background or paused),
    // those are just `loading`
    let mostly_menus =
        mostly_loading && (0..rows.len()).filter(|i| menu[*i] && !rows[*i].loading()).count() * 2 >= rows.len();
    let used: Vec<&Row> = (0..rows.len()).filter(|i| mostly_loading || !skipped(*i)).map(|i| &rows[i]).collect();
    // stutter only counts during gameplay, never in loading or menus
    let played: Vec<&Row> = (0..rows.len()).filter(|i| !skipped(*i)).map(|i| &rows[i]).collect();

    let fps: Vec<f64> = used.iter().map(|row| row.fps).collect();
    let mut frametimes: Vec<f64> = used.iter().map(|row| row.frametime).collect();
    let cpu: Vec<f64> = used.iter().filter_map(|row| row.cpu).collect();
    let gpu: Vec<f64> = used.iter().filter_map(|row| row.gpu).collect();
    let clock: Vec<f64> = used.iter().filter_map(|row| row.clock).collect();
    let gpu_power: Vec<f64> = used.iter().filter_map(|row| row.gpu_power).collect();
    let cpu_mhz: Vec<f64> = used.iter().filter_map(|row| row.cpu_mhz).collect();
    let highest = |values: Vec<f64>| values.into_iter().fold(0.0_f64, f64::max);
    let mean = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };

    // 1% low: frametime at the 99th percentile
    frametimes.sort_by(f64::total_cmp);
    let p99 = frametimes[((frametimes.len() as f64 * 0.99) as usize).min(frametimes.len() - 1)];
    let gpu_load = mean(&gpu);

    // card maxed (85%+, NVIDIA rarely goes past 95%) at least half the playtime means it's
    // the limit. An average would get dragged down by menus and loading
    let gpu_bound = gpu.iter().filter(|load| **load >= 85.0).count();
    // fps held at a cap (vsync, frame limiter, VRR at the refresh rate): almost all at the
    // same rate with the card not maxed. Neither cpu nor gpu is the limit then
    let mut sorted = fps.clone();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| sorted[((sorted.len() as f64 * q) as usize).min(sorted.len() - 1)];
    let capped = sorted.len() >= 10 && at(0.9) > 0.0 && at(0.1) / at(0.9) >= 0.92;
    // card at 0% with dozens of fps: MangoHud can't read it (too new for it, or another
    // card), so no guessing the limit
    let unread = gpu_load < 5.0 && mean(&fps) > 30.0;
    let limit = if !mostly_menus && (gpu.is_empty() || (unread && !mostly_loading)) {
        "?"
    } else if mostly_menus {
        "cap"
    } else if mostly_loading {
        "loading"
    } else if gpu_bound * 2 >= gpu.len() || gpu_load >= 80.0 {
        "gpu"
    } else if capped {
        "cap"
    } else {
        "cpu"
    };

    let (program, started) = match name.len().checked_sub(20).filter(|i| name.as_bytes().get(*i) == Some(&b'_')) {
        Some(i) => {
            let date = &name[i + 1..];
            (name[..i].to_string(), format!("{} {}", &date[..10], date[11..16].replace('-', ":")))
        }
        None => (name.to_string(), String::new()),
    };

    let round = |v: f64| (v * 10.0).round() / 10.0;
    // stutter during gameplay (not loading)
    let spikes = |ms: f64| played.iter().filter(|row| row.frametime > ms).count() as u32;
    let mut spike_minutes: Vec<f64> = played
        .iter()
        .filter(|row| row.frametime > 100.0)
        .filter_map(|row| row.at)
        .map(|at| (at / 6e9).round() / 10.0)
        .collect();
    spike_minutes.dedup();
    spike_minutes.truncate(20);
    let peak = |f: fn(&Row) -> Option<f64>| round(used.iter().filter_map(|row| f(row)).fold(0.0_f64, f64::max));
    let p999 = frametimes[((frametimes.len() as f64 * 0.999) as usize).min(frametimes.len() - 1)];

    Some(GameSession {
        frames_25_50: played.iter().filter(|row| (25.0..50.0).contains(&row.frametime)).count() as u32,
        fps_point_one_low: round(1000.0 / p999),
        spikes_50: spikes(50.0),
        spikes_100: spikes(100.0),
        spike_minutes,
        vram_max: peak(|row| row.vram),
        ram_max: peak(|row| row.ram),
        swap_max: peak(|row| row.swap),
        program,
        started,
        minutes: round(elapsed_ns / 60e9),
        // frames shown over time (harmonic mean), not the average of each line's fps. Frame
        // gen on top of MangoHud glues frames to the real one, thousands of instant fps that
        // pushed a tester's average to 6000 (1% low: 70)
        fps_average: if generated_frames { 0.0 } else { round(average_fps(&used)) },
        generated_frames,
        fps_one_percent_low: round(1000.0 / p99),
        cpu_load: round(mean(&cpu)),
        gpu_load: round(gpu_load),
        gpu_clock: mean(&clock).round(),
        limit,
        gpu_name,
        gpu_power: round(mean(&gpu_power)),
        gpu_power_max: round(highest(gpu_power.clone())),
        gpu_temp_max: highest(used.iter().filter_map(|row| row.gpu_temp).collect()),
        cpu_temp_max: highest(used.iter().filter_map(|row| row.cpu_temp).collect()),
        cpu_mhz: mean(&cpu_mhz).round(),
        cpu_power: round(mean(&used.iter().filter_map(|row| row.cpu_power).collect::<Vec<f64>>())),
        context: None,
        game: None,
        details: Vec::new(),
        timeline: timeline(
            &rows,
            &(0..rows.len()).map(|i| !skipped(i)).collect::<Vec<_>>(),
            elapsed_ns,
            generated_frames,
        ),
    })
}

/// Below this gap a frame comes from frame gen (over 1000 fps).
const GENERATED_MS: f64 = 1.0;

/// Average fps: frame count over their total time.
fn average_fps(rows: &[&Row]) -> f64 {
    let total_ms: f64 = rows.iter().map(|row| row.frametime).sum();
    if total_ms > 0.0 { 1000.0 * rows.len() as f64 / total_ms } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(rows: &[(f64, f64, f64, f64, u64)]) -> String {
        let mut text = String::from(
            "os,cpu,gpu,ram,kernel,driver,cpuscheduler\nArch Linux,AMD Ryzen 7 7800X3D,GeForce RTX 4070,32 GB,6.17,595.58,\n\
             fps,frametime,cpu_load,cpu_power,gpu_load,cpu_temp,gpu_temp,gpu_core_clock,gpu_mem_clock,gpu_vram_used,gpu_power,ram_used,swap_used,process_rss,cpu_mhz,elapsed\n",
        );
        for (fps, frametime, cpu, gpu, elapsed) in rows {
            text.push_str(&format!(
                "{fps},{frametime},{cpu},65,{gpu},70,66,2610,10501,7.1,180,14.2,0,6.3,5100,{elapsed}\n"
            ));
        }
        text
    }

    #[test]
    fn a_finished_match_is_kept_without_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let rows: Vec<_> = (0..200).map(|i| (100.0, 10.0, 45.0, 98.0, (i + 1) * 1_200_000_000)).collect();
        let write = |day: u32, age: u64| {
            let path = dir.path().join(format!("ARC.exe_2026-12-{day}_21-04-33.csv"));
            fs::write(&path, log(&rows)).unwrap();
            let at = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
            (path, at)
        };
        let (old, _) = write(23, 90_000);
        let (finished, at) = write(24, 3_600);
        let (playing, _) = write(25, 5);
        let before = recent(dir.path(), 10);
        assert_eq!(before.len(), 3);

        assert!(empty_one_log(dir.path()) && empty_one_log(dir.path()));
        assert!(!empty_one_log(dir.path()), "the match in progress keeps its log");
        let size = |path: &Path| fs::metadata(path).unwrap().len();
        assert_eq!((size(&old), size(&finished)), (0, 0));
        assert!(size(&playing) > 0);
        assert_eq!(recent(dir.path(), 10), before, "the page shows the same matches");
        // dates still say when the last match was
        assert_eq!(fs::metadata(&finished).unwrap().modified().unwrap(), at);
    }

    #[test]
    fn cpu_bound_game_is_recognised() {
        // two minutes, card only at 60%, cpu is the limit. Rate moves around (card waiting on
        // a more or less busy cpu) so it's not a cap
        let mut rows: Vec<(f64, f64, f64, f64, u64)> = (0..99)
            .map(|i| {
                let fps = if i % 2 == 0 { 50.0 } else { 70.0 };
                (fps, 1000.0 / fps, 45.0, 60.0, (i as u64 + 1) * 1_200_000_000)
            })
            .collect();
        rows.push((20.0, 50.0, 45.0, 60.0, 120_000_000_000));
        let session = summarize("PioneerGame.exe_2026-10-18_21-04-33", &log(&rows)).unwrap();
        assert_eq!(session.program, "PioneerGame.exe");
        assert_eq!(session.started, "2026-10-18 21:04");
        assert_eq!(session.minutes, 2.0);
        // 119 frames at 60 fps and one at 20: 120 frames in 2.03 s
        assert_eq!(session.fps_average, 57.1);
        assert_eq!(session.fps_one_percent_low, 20.0);
        assert_eq!((session.cpu_load, session.gpu_load, session.gpu_clock), (45.0, 60.0, 2610.0));
        assert_eq!(session.limit, "cpu");
        // what else MangoHud measures: the card that drew, its power, temps, cpu clock
        assert_eq!(session.gpu_name.as_deref(), Some("GeForce RTX 4070"));
        assert_eq!((session.gpu_power, session.gpu_power_max), (180.0, 180.0));
        assert_eq!((session.gpu_temp_max, session.cpu_temp_max, session.cpu_mhz), (66.0, 70.0, 5100.0));
        // over time: one 10 s slice per point, the stutter at the end lands in the last one
        assert_eq!(session.timeline.len(), 12);
        assert_eq!(
            session.timeline[0],
            Point {
                minute: 0.1,
                fps: 58.3,
                fps_low: 50.0,
                cpu_load: 45.0,
                gpu_load: 60.0,
                ram_used: 14.2,
                swap_used: 0.0,
                game_rss: 6.3,
                game_swap: 0.0,
                vram_used: 7.1,
                gpu_clock: 2610.0,
                gpu_temp: 66.0,
                cpu_mhz: 5100.0,
                cpu_temp: 70.0,
                spikes_50: 0,
                swap_in: None,
            }
        );
        assert_eq!(session.timeline[11].fps_low, 20.0);
        // the last frame (exactly 50 ms) isn't a spike over 50 ms
        assert_eq!(session.timeline.iter().map(|p| p.spikes_50).sum::<u32>(), 0);
    }

    #[test]
    fn card_at_full_load_most_of_the_game_is_the_limit() {
        // ARC Raiders on an RTX 2060: menus at 250 fps, loading at 1 fps, gameplay at 60-80 fps
        // with the card at 86-94%. The card average (under 90%) mustn't say "cpu"
        let rows: Vec<(f64, f64, f64, f64, u64)> = (0..200)
            .map(|i| {
                let (fps, gpu) = match i {
                    0..20 => (250.0, 50.0),
                    20..40 => (1.0, 12.0),
                    _ => (60.0 + (i % 20) as f64, 86.0 + (i % 9) as f64),
                };
                (fps, 1000.0 / fps, 60.0, gpu, (i as u64 + 1) * 1_000_000_000)
            })
            .collect();
        let session = summarize("PioneerGame_2026-10-21_10-54-00", &log(&rows)).unwrap();
        assert_eq!(session.limit, "gpu");
        // loading at 1 fps doesn't count in the 1% low
        assert!(session.fps_one_percent_low > 50.0, "{}", session.fps_one_percent_low);
    }

    #[test]
    fn card_read_at_zero_is_not_a_cpu_limit() {
        // RX 9070 XT that MangoHud can't read: 0% at 250 fps
        let rows: Vec<(f64, f64, f64, f64, u64)> = (0..100)
            .map(|i| {
                let fps = 200.0 + (i % 7) as f64 * 15.0;
                (fps, 1000.0 / fps, 40.0, 0.0, (i as u64 + 1) * 1_200_000_000)
            })
            .collect();
        assert_eq!(summarize("PioneerGame_2026-10-22_20-58-00", &log(&rows)).unwrap().limit, "?");
    }

    #[test]
    fn frame_cap_is_not_a_cpu_limit() {
        // 144 fps held (vsync) with the card at 70%
        let rows: Vec<(f64, f64, f64, f64, u64)> =
            (0..100).map(|i| (143.0 + (i % 3) as f64, 6.9, 40.0, 70.0, (i as u64 + 1) * 1_200_000_000)).collect();
        assert_eq!(summarize("Game.exe_2026-10-18_21-04-33", &log(&rows)).unwrap().limit, "cap");
    }

    #[test]
    fn capped_menus_are_set_apart() {
        // ARC Raiders: 16 min of lobby at exactly 30 fps with cpu at 10%, then 18 min of play
        // at 157-245 fps, then lobby again. Card "busy" at 30 fps (RX 9070 XT at lowest clock)
        let lobby = |from: u64| (0..960).map(move |i| (30.0, 33.3, 10.0, 85.0, (from + i) * 1_000_000_000));
        let mut rows: Vec<(f64, f64, f64, f64, u64)> = lobby(1).collect();
        rows.extend((0..1080).map(|i| (157.0 + (i % 9) as f64 * 11.0, 5.0, 45.0, 99.0, (961 + i) * 1_000_000_000)));
        rows.extend(lobby(2041).take(180));
        let session = summarize("PioneerGame.exe_2026-10-26_22-54-00", &log(&rows)).unwrap();
        assert_eq!(session.limit, "gpu");
        assert!(session.fps_one_percent_low > 150.0, "{}", session.fps_one_percent_low);
        assert_eq!(session.frames_25_50, 0);
        // lobby only: cap, not cpu
        let only: Vec<_> = lobby(1).collect();
        assert_eq!(summarize("PioneerGame.exe_2026-10-26_22-54-00", &log(&only)).unwrap().limit, "cap");
        // game held at 60 fps with a busy cpu: that's gameplay
        let busy: Vec<_> = (0..300).map(|i| (60.0, 16.6, 60.0, 70.0, (i + 1) * 1_000_000_000)).collect();
        assert_eq!(summarize("Game.exe_2026-10-26_22-54-00", &log(&busy)).unwrap().fps_average, 60.2);
    }

    #[test]
    fn game_left_in_the_background_counts_nothing() {
        // 47 min at 1 fps, cpu and gpu idle: not a match
        let idle: Vec<_> = (0..2820).map(|i| (1.0, 1000.0, 15.0, 10.0, (i + 1) * 1_000_000_000)).collect();
        let session = summarize("PioneerGame.exe_2026-10-27_10-59-00", &log(&idle)).unwrap();
        assert_eq!(session.limit, "loading");
        assert_eq!((session.spikes_50, session.spikes_100, session.frames_25_50), (0, 0, 0));
        assert!(session.spike_minutes.is_empty());
    }

    #[test]
    fn loading_screens_are_set_apart() {
        // six minutes of shader compile screen: 6 fps, card at 12%
        let compiling: Vec<(f64, f64, f64, f64, u64)> =
            (1..=360).map(|i| (6.0, 166.0, 47.0, 12.0, i * 1_000_000_000)).collect();
        let session = summarize("PioneerGame_2026-10-19_15-38-00", &log(&compiling)).unwrap();
        assert_eq!((session.limit, session.fps_average), ("loading", 6.0));
        // then twenty minutes of play: the match, without the loading
        let mut game = compiling.clone();
        game.extend((1..=1200).map(|i| (90.0, 11.1, 40.0, 98.0, (360 + i) * 1_000_000_000)));
        let session = summarize("PioneerGame_2026-10-19_15-38-00", &log(&game)).unwrap();
        assert_eq!((session.limit, session.fps_average, session.gpu_load), ("gpu", 90.1, 98.0));
        assert_eq!(session.minutes, 26.0);
    }

    #[test]
    fn recent_sessions_newest_first_short_ones_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let rows = |gpu: f64, minutes: u64| -> Vec<(f64, f64, f64, f64, u64)> {
            (1..=10).map(|i| (140.0, 7.1, 30.0, gpu, i * minutes * 6_000_000_000)).collect()
        };
        fs::write(dir.path().join("Game.exe_2026-10-17_20-00-00.csv"), log(&rows(97.0, 5))).unwrap();
        fs::write(dir.path().join("Game.exe_2026-10-18_20-00-00.csv"), log(&rows(97.0, 3))).unwrap();
        // under a minute: skipped. MangoHud summary: ignored
        fs::write(dir.path().join("Menu.exe_2026-10-18_21-00-00.csv"), log(&rows(50.0, 0))).unwrap();
        fs::write(dir.path().join("Game.exe_2026-10-18_20-00-00_summary.csv"), "fps\n1\n").unwrap();
        let sessions = recent(dir.path(), 5);
        let dates: Vec<&str> = sessions.iter().map(|s| s.started.as_str()).collect();
        assert_eq!(dates, ["2026-10-18 20:00", "2026-10-17 20:00"]);
        assert!(sessions.iter().all(|s| s.limit == "gpu"));
        assert!(recent(&dir.path().join("absent"), 5).is_empty());

        // oldest logs go, with their summary
        prune(dir.path(), 2);
        assert!(!dir.path().join("Game.exe_2026-10-17_20-00-00.csv").exists());
        assert!(dir.path().join("Game.exe_2026-10-18_20-00-00.csv").exists());
        assert!(dir.path().join("Game.exe_2026-10-18_20-00-00_summary.csv").exists());
    }

    #[test]
    fn unreadable_logs_are_skipped() {
        assert_eq!(summarize("x", "not a log"), None);
        assert_eq!(summarize("x", "fps,frametime\n0,0\n"), None);
    }

    #[test]
    fn generated_frames_above_mangohud_leave_the_average_unknown() {
        // Lossless Scaling (lsfg-vk) on top of MangoHud: the sample almost always lands on a fake
        // frame glued to the real one (0.2 ms), sometimes on a fake at 3 ms, rarely a real one (25 ms)
        let rows: Vec<_> = (0..2000)
            .map(|i| {
                let (fps, frametime) = match i % 40 {
                    0 => (40.0, 25.0),
                    1..=4 => (333.0, 3.0),
                    _ => (5000.0, 0.2),
                };
                (fps, frametime, 50.0, 70.0, (i + 1) * 100_000_000)
            })
            .collect();
        let session = summarize("PioneerGame_2026-11-05_00-00-00", &log(&rows)).unwrap();
        assert!(session.generated_frames);
        assert_eq!(session.fps_average, 0.0);
        assert_eq!(session.fps_one_percent_low, 40.0);
        assert!(
            session.timeline.iter().all(|point| point.fps == 0.0 && point.fps_low == 40.0),
            "{:?}",
            session.timeline
        );

        // no frame gen: nothing dropped
        let rows: Vec<_> = (0..600).map(|i| (90.0, 11.1, 50.0, 70.0, (i + 1) * 100_000_000)).collect();
        assert!(!summarize("Game.exe_2026-11-05_00-00-00", &log(&rows)).unwrap().generated_frames);
    }

    #[test]
    fn timeline_matches_the_average_when_some_frames_are_glued() {
        // one glued frame in ten (0.1 ms, so 10,000 instant fps): the graph stays at the match
        // average, not 1,000+ fps
        let rows: Vec<_> = (0..3000)
            .map(|i| {
                let (fps, frametime) = if i % 10 == 0 { (10000.0, 0.1) } else { (125.0, 8.0) };
                (fps, frametime, 50.0, 70.0, (i + 1) * 100_000_000)
            })
            .collect();
        let session = summarize("PioneerGame_2026-11-05_00-00-00", &log(&rows)).unwrap();
        assert!(!session.generated_frames);
        assert!(
            session.timeline.iter().all(|point| (point.fps - session.fps_average).abs() < 2.0),
            "{} {:?}",
            session.fps_average,
            session.timeline
        );
    }

    #[test]
    fn card_unread_by_mangohud_takes_what_the_driver_said() {
        // RX 9070 XT: MangoHud reads 0%, 600 MHz, 33 W. The service read the card from the
        // driver during the match
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PioneerGame_2026-11-29_15-39-00.csv");
        let rows: Vec<_> = (0..900).map(|i| (160.0, 6.25, 45.0, 0.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        let mut context = GameContext::default();
        for (busy, power, clock) in [(70.0, 250.0, 2900.0), (64.0, 230.0, 2800.0)] {
            context.add(&game_context::Sample {
                gpu_busy: Some(busy),
                gpu_power: Some(power),
                gpu_temp: Some(61.0),
                gpu_clock: Some(clock),
                ..Default::default()
            });
        }
        game_context::save(&path, &context);
        let session = &recent(dir.path(), 5)[0];
        assert_eq!(session.limit, "cpu");
        assert_eq!((session.gpu_load, session.gpu_clock), (67.0, 2850.0));
        assert_eq!((session.gpu_power, session.gpu_power_max, session.gpu_temp_max), (240.0, 250.0, 61.0));

        // nothing read from the driver: no fake numbers
        game_context::save(&path, &GameContext { gpu_busy: Some(67.0), gpu_busy_samples: 1, ..Default::default() });
        let session = &recent(dir.path(), 5)[0];
        assert_eq!((session.gpu_clock, session.gpu_power, session.gpu_temp_max), (0.0, 0.0, 0.0));
    }

    #[test]
    fn swap_read_back_is_placed_on_the_curve() {
        // ten minutes, one point per 10 s slice. The service read the counter at 1, 5 and
        // 9 min: 400 pages read back between 5 and 9 min
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PioneerGame_2026-12-03_20-00-00.csv");
        let rows: Vec<_> = (0..6000).map(|i| (100.0, 10.0, 50.0, 90.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        let mut context = GameContext::default();
        for (minute, pages) in [(1.0, 1000), (5.0, 1000), (9.0, 1400)] {
            context.add_swap_in(minute, pages);
        }
        context.add_game_memory(3.0, 8.0, 1.0);
        context.add_game_memory(9.0, 11.0, 4.0);
        game_context::save(&path, &context);
        let session = &recent(dir.path(), 5)[0];
        let at = |minute: f64| session.timeline.iter().find(|p| (p.minute - minute).abs() < 0.05).unwrap().swap_in;
        assert_eq!(at(0.1), None);
        assert_eq!(at(2.9), Some(0));
        // 10 s out of 4 min of 400 pages
        assert_eq!(at(7.1), Some(17));
        assert_eq!(at(9.9), None);
        // game memory from the service wins over MangoHud's: halfway between 3 and 9 min,
        // nothing before 2 min
        let point = |minute: f64| session.timeline.iter().find(|p| (p.minute - minute).abs() < 0.05).unwrap();
        assert_eq!((point(6.1).game_rss, point(6.1).game_swap), (9.6, 2.6));
        assert_eq!((point(1.1).game_rss, point(1.1).game_swap), (6.3, 0.0));
        assert_eq!(point(2.1).game_rss, 8.0);
        let total: u64 = session.timeline.iter().filter_map(|p| p.swap_in).sum();
        // rounding per slice: a few pages off either way
        assert!((390..=410).contains(&total), "{total}");
        // in the sent data: `swapIn`, `spikes50`, `gameRss`
        let json = serde_json::to_string(&session.timeline[42]).unwrap();
        assert!(
            json.contains("\"swapIn\":")
                && json.contains("\"spikes50\":0")
                && json.contains("\"gameRss\":10.1")
                && json.contains("\"gameSwap\":3.1"),
            "{json}"
        );
    }

    #[test]
    fn finished_game_summary_is_kept_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Game.exe_2026-11-05_00-00-00.csv");
        let rows: Vec<_> = (0..900).map(|i| (120.0, 8.3, 50.0, 95.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        let first = recent(dir.path(), 5);
        assert_eq!(first.len(), 1);
        let cache = path.with_extension("session.json");
        assert!(cache.exists());
        // summary read back without the log (which isn't readable anymore)
        fs::write(&path, "garbage").unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert_eq!(recent(dir.path(), 5), first);
        assert_eq!(first[0].limit, "gpu");
        prune(dir.path(), 0);
        assert!(path.exists(), "newest one stays");
    }

    #[test]
    fn running_game_is_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Game.exe_2026-11-05_00-00-00.csv");
        let rows: Vec<_> = (0..900).map(|i| (120.0, 8.3, 50.0, 95.0, (i + 1) * 100_000_000)).collect();
        fs::write(&path, log(&rows)).unwrap();
        assert_eq!(recent(dir.path(), 5).len(), 1);
        assert!(!path.with_extension("session.json").exists());
    }

    #[test]
    fn matches_get_the_name_of_their_game() {
        let game = |app_id, name: &str| Game {
            app_id,
            name: name.into(),
            install_dir: PathBuf::new(),
            launch_options: String::new(),
            wrapped: true,
        };
        let installed = [game(1808500, "ARC Raiders"), game(7, "Sept"), game(8, "Huit")];
        let played = |program: &str, steam_app_id: Option<u32>| GameSession {
            program: program.into(),
            context: Some(GameContext { steam_app_id, ..Default::default() }),
            ..Default::default()
        };
        let mut sessions = [
            played("PioneerGame.exe", Some(1808500)),
            // the service wasn't there: same program, same game
            GameSession { program: "PioneerGame.exe".into(), ..Default::default() },
            // two games whose program has the same name
            played("Game.exe", Some(7)),
            played("Game.exe", Some(8)),
            played("Game.exe", None),
            // uninstalled, and one that isn't Steam's
            played("Parti.exe", Some(99)),
            played("Launcher.exe", None),
        ];
        name_games(&mut sessions, &installed);
        let names: Vec<_> = sessions.iter().map(|s| s.game.as_ref().map(|g| g.name.as_str())).collect();
        assert_eq!(names, [Some("ARC Raiders"), Some("ARC Raiders"), Some("Sept"), Some("Huit"), None, None, None]);
        // the window reads `game: { appId, name }`; without a name nothing is added to what's sent
        let json = |s: &GameSession| serde_json::to_string(s).unwrap();
        assert!(json(&sessions[0]).contains(r#""game":{"appId":1808500,"name":"ARC Raiders"}"#));
        assert!(!json(&sessions[6]).contains("\"game\""));
    }
}
