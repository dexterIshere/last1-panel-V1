//! A screen change is tried before it's kept. A mode the screen can't show
//! leaves it black, and the window can't be answered, may be closed or killed:
//! what the screens were is written down before anything moves, and a guard of
//! its own (`last1-panel-cli screens-guard`) puts them back when nobody
//! answers. After a power cut, the session service does it at the next login.

use crate::display::model::{Output, OutputChange};
use crate::error::{CoreError, CoreResult};
use crate::i18n::t;
use crate::panel::Panel;
use crate::player_file;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// How long the window counts down.
pub const SECONDS: u64 = 15;
/// Left on top of it, the window answers first.
const MARGIN: Duration = Duration::from_secs(5);

/// Next to the settings.
const FILE: &str = "screen-trial.json";

/// The window that asks. Gone, nobody's left to answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Owner {
    pid: u32,
    /// Start time, a pid gets used again.
    started: String,
}

impl Owner {
    pub fn this_process() -> Self {
        Self::of(std::process::id())
    }

    fn of(pid: u32) -> Self {
        Self { pid, started: started(pid).unwrap_or_default() }
    }

    fn alive(&self) -> bool {
        started(self.pid).is_some_and(|started| started == self.started)
    }
}

/// Start time of a process, `None` once it's gone.
fn started(pid: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // "pid (name) state ppid ...": the 22nd, after a name that can hold anything
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    (fields.next()? != "Z").then(|| fields.nth(18).map(str::to_string)).flatten()
}

/// A change on screen, not kept yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trial {
    owner: Owner,
    /// Seconds since 1970.
    until: u64,
    /// No answer from a window that's still there means yes: a page from before
    /// `answer_outputs` only speaks up to go back.
    silence_keeps: bool,
    before: Vec<Output>,
    changes: Vec<OutputChange>,
}

impl Panel {
    fn trial_file(&self) -> PathBuf {
        self.settings_path.with_file_name(FILE)
    }

    /// One at a time: window, guard, session service.
    fn trial_lock(&self) -> CoreResult<fs::File> {
        let path = self.trial_file().with_extension("lock");
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
        lock.lock()?;
        Ok(lock)
    }

    fn trial(&self) -> Option<Trial> {
        serde_json::from_str(&fs::read_to_string(self.trial_file()).ok()?).ok()
    }

    /// A change is on screen, waiting for an answer.
    pub fn trial_pending(&self) -> bool {
        self.trial().is_some()
    }

    fn settle(&self, trial: &Trial, keep: bool) -> CoreResult<()> {
        let display = self.display()?;
        if keep { display.keep(&trial.before, &trial.changes) } else { display.undo(&trial.before) }?;
        fs::remove_file(self.trial_file())?;
        if keep { self.note_main_screen(&trial.changes) } else { Ok(()) }
    }

    /// Shows these changes until `answer_outputs`, or until the time runs out.
    /// True if there's something to answer: moving screens around or picking the
    /// main one can't lose the picture, that's kept right away. The caller starts a guard
    /// (`watch_trial`) for when it's gone itself.
    pub fn try_outputs(&self, changes: &[OutputChange], owner: Owner) -> CoreResult<bool> {
        self.start_trial(changes, owner, false, Duration::from_secs(SECONDS) + MARGIN)
    }

    fn start_trial(
        &self,
        changes: &[OutputChange],
        owner: Owner,
        silence_keeps: bool,
        wait: Duration,
    ) -> CoreResult<bool> {
        let _lock = self.trial_lock()?;
        if let Some(earlier) = self.trial() {
            self.settle(&earlier, earlier.silence_keeps)?;
        }

        let before = self.outputs()?;
        let asked = changes;
        let changes = self.whole_change(&before, asked)?;
        if changes.is_empty() {
            // the main screen Plasma had already: now it's the player's choice
            self.note_main_screen(asked)?;
            return Ok(false);
        }
        if changes.iter().all(OutputChange::is_harmless) {
            self.display()?.apply(&changes)?;
            self.note_main_screen(&changes)?;
            return Ok(false);
        }
        let until = SystemTime::now() + wait;
        let trial = Trial {
            owner,
            until: until.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs(),
            silence_keeps,
            before,
            changes,
        };
        // no way back written down, no change
        let text = serde_json::to_string(&trial).expect("trial serializes");
        player_file::write(&self.trial_file(), &text)?;
        if let Err(error) = self.display()?.show(&trial.changes, until) {
            let _ = fs::remove_file(self.trial_file());
            return Err(error);
        }
        Ok(true)
    }

    /// The player's answer: keep the change, or go back. Too late (already gone
    /// back) isn't an error when going back was the answer.
    pub fn answer_outputs(&self, keep: bool) -> CoreResult<()> {
        let _lock = self.trial_lock()?;
        match self.trial() {
            Some(trial) => self.settle(&trial, keep),
            None if keep => Err(CoreError::message(t(
                "Trop tard : l'écran est revenu à son réglage d'avant. Refaites le changement pour le garder.",
                "Too late: the screen went back to its previous setting. Make the change again to keep it.",
            ))),
            None => Ok(()),
        }
    }

    /// What a page from before `try_outputs` sends: a change, and to go back,
    /// the whole state of every screen. Keeping it, it says nothing. True if a
    /// guard is needed.
    pub fn apply_outputs_unanswered(&self, changes: &[OutputChange], owner: Owner) -> CoreResult<bool> {
        let back = changes.iter().all(|change| change.enabled.is_some() && change.position.is_some());
        if back && self.trial_pending() {
            return self.answer_outputs(false).map(|()| false);
        }
        self.start_trial(changes, owner, true, Duration::from_secs(SECONDS + 2))
    }

    /// Settles a change nobody will answer anymore: window gone, time run out.
    /// True as long as one is waiting.
    pub fn watch_trial(&self, now: SystemTime) -> CoreResult<bool> {
        if !self.trial_file().exists() {
            return Ok(false);
        }
        let _lock = self.trial_lock()?;
        let Some(trial) = self.trial() else {
            // cut short or from another version: nothing to go back to
            fs::remove_file(self.trial_file())?;
            return Ok(false);
        };
        let alive = trial.owner.alive();
        if alive && now < SystemTime::UNIX_EPOCH + Duration::from_secs(trial.until) {
            return Ok(true);
        }
        self.settle(&trial, alive && trial.silence_keeps)?;
        Ok(false)
    }

    /// `watch_trial` until it's over. A desktop that doesn't answer (screen
    /// being switched) is asked again.
    pub fn guard_trial(&self) -> CoreResult<()> {
        let mut failures = 0;
        loop {
            match self.watch_trial(SystemTime::now()) {
                Ok(true) => failures = 0,
                Ok(false) => return Ok(()),
                Err(error) if failures == 20 => return Err(error),
                Err(_) => failures += 1,
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// Guards of the change on screen: one that outlives the window (`cli`, ours),
/// one in the window, should the cli be missing or from an older version.
pub fn guard(panel: &Arc<Panel>, cli: &Path) {
    if cli.is_file() {
        let _ = crate::system::desktop::launch(&cli.to_string_lossy(), &["screens-guard"], &Default::default());
    }
    let panel = Arc::clone(panel);
    std::thread::spawn(move || panel.guard_trial());
}

/// Is a change waiting, for the settings in this folder?
pub fn pending(config_dir: &Path) -> bool {
    config_dir.join(FILE).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::icc::Transfer;
    use crate::display::model::{Position, tests::output};
    use crate::display::{DisplayBackend, Features, ProfileState};
    use crate::system::desktop::Desktop;
    use crate::system::gpu::SysPaths;
    use std::sync::Mutex;

    /// Two screens side by side, and what they were told.
    #[derive(Default)]
    struct Screens {
        shown: Mutex<Vec<OutputChange>>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl DisplayBackend for Screens {
        fn features(&self) -> Features {
            Features { primary: true, bit_depths: vec![], live_color: false, read_only: None }
        }
        fn icc_transfer(&self) -> Transfer {
            Transfer::Srgb
        }
        fn outputs(&self) -> CoreResult<Vec<Output>> {
            let shown = self.shown.lock().unwrap();
            let screens = [output("DP-1", 0, 2560, 1440, 1.0), output("DP-2", 2560, 1920, 1080, 1.0)];
            Ok(screens
                .into_iter()
                .map(|screen| {
                    shown.iter().find(|c| c.name == screen.name).map_or(screen.clone(), |c| c.applied_to(&screen))
                })
                .collect())
        }
        fn apply(&self, changes: &[OutputChange]) -> CoreResult<()> {
            assert!(changes.iter().all(OutputChange::is_harmless), "nothing else is kept without an answer");
            let told = changes.iter().map(|c| match (c.position, c.primary) {
                (Some(at), _) => format!("{} at {},{}", c.name, at.x, at.y),
                (None, main) => format!("{} main {}", c.name, main.unwrap()),
            });
            self.log.lock().unwrap().push(told.collect::<Vec<_>>().join(", "));
            Ok(())
        }
        fn show(&self, changes: &[OutputChange], _: SystemTime) -> CoreResult<()> {
            if changes.iter().any(|change| change.scale == Some(3.0)) {
                return Err(CoreError::message("refused"));
            }
            self.log.lock().unwrap().push("show".into());
            *self.shown.lock().unwrap() = changes.to_vec();
            Ok(())
        }
        fn keep(&self, before: &[Output], _: &[OutputChange]) -> CoreResult<()> {
            self.log.lock().unwrap().push(format!("keep, was {}", before[0].scale));
            Ok(())
        }
        fn undo(&self, before: &[Output]) -> CoreResult<()> {
            self.log.lock().unwrap().push(format!("undo to {}", before[0].scale));
            self.shown.lock().unwrap().clear();
            Ok(())
        }
        fn profile(&self, _: &str) -> CoreResult<ProfileState> {
            Ok(ProfileState::default())
        }
        fn set_profile(&self, _: &str, _: &ProfileState) -> CoreResult<()> {
            unreachable!("not while a change waits")
        }
    }

    fn setup() -> (tempfile::TempDir, Panel, Arc<Mutex<Vec<String>>>) {
        let dir = tempfile::tempdir().unwrap();
        let screens = Screens::default();
        let log = Arc::clone(&screens.log);
        let panel = Panel::with(
            Arc::new(crate::exec::FakeExec::new()),
            Desktop::Hyprland,
            SysPaths { sys: dir.path().join("sys"), pci_ids: vec![] },
            dir.path().join("settings.json"),
            dir.path().join("icc"),
            Some(Box::new(screens)),
        );
        (dir, panel, log)
    }

    fn bigger() -> [OutputChange; 1] {
        [OutputChange { name: "DP-1".into(), scale: Some(1.25), ..Default::default() }]
    }

    fn take(log: &Mutex<Vec<String>>) -> Vec<String> {
        std::mem::take(&mut log.lock().unwrap())
    }

    /// A window that can be killed.
    fn window() -> (std::process::Child, Owner) {
        let child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let owner = Owner::of(child.id());
        (child, owner)
    }

    #[test]
    fn a_change_is_kept_only_if_the_player_says_so() {
        let (dir, panel, log) = setup();
        let me = Owner::this_process();
        assert!(panel.try_outputs(&bigger(), me.clone()).unwrap());
        assert!(pending(dir.path()));
        // the neighbor follows, and nothing else touches the screens meanwhile
        assert_eq!(panel.outputs().unwrap()[1].position, Position { x: 2048, y: 0 });
        assert!(panel.apply_saved(false).is_empty() && panel.restore_colors().is_empty());
        assert!(panel.watch_trial(SystemTime::now()).unwrap(), "still time to answer");
        panel.answer_outputs(true).unwrap();
        assert_eq!(take(&log), ["show", "keep, was 1"]);
        assert!(!pending(dir.path()) && !panel.watch_trial(SystemTime::now()).unwrap());

        // no answer: back, and a late yes is told so
        let (dir, panel, log) = setup();
        panel.try_outputs(&bigger(), me.clone()).unwrap();
        let late = SystemTime::now() + Duration::from_secs(SECONDS) + MARGIN;
        assert!(!panel.watch_trial(late).unwrap());
        assert!(panel.answer_outputs(true).is_err() && panel.answer_outputs(false).is_ok());
        assert_eq!(take(&log), ["show", "undo to 1"]);

        // nothing changes: nothing to ask
        let same = [OutputChange { name: "DP-1".into(), scale: Some(1.0), ..Default::default() }];
        assert!(!panel.try_outputs(&same, me.clone()).unwrap());
        // refused by the desktop: nothing left waiting
        let refused = [OutputChange { name: "DP-1".into(), scale: Some(3.0), ..Default::default() }];
        assert!(panel.try_outputs(&refused, me.clone()).is_err());
        let off = |name: &str| OutputChange { name: name.into(), enabled: Some(false), ..Default::default() };
        assert!(panel.try_outputs(&[off("DP-1"), off("DP-2")], me).is_err(), "one screen stays on");
        assert!(take(&log).is_empty() && !pending(dir.path()));
    }

    #[test]
    fn a_place_or_the_main_screen_is_kept_right_away() {
        let me = Owner::this_process();
        let at = |name: &str, x: i32, y: i32| OutputChange {
            name: name.into(),
            position: Some(Position { x, y }),
            ..Default::default()
        };
        let main = |name: &str| OutputChange { name: name.into(), primary: Some(true), ..Default::default() };
        let (dir, panel, log) = setup();
        // traded, then the same dropped on the other's left, too close, and as they are
        for places in [[at("DP-1", 1920, 0), at("DP-2", 0, 0)], [at("DP-1", 0, 0), at("DP-2", -1800, 0)]] {
            assert!(!panel.try_outputs(&places, me.clone()).unwrap());
            assert_eq!(take(&log), ["DP-1 at 1920,0, DP-2 at 0,0"]);
        }
        assert!(!panel.try_outputs(&[at("DP-1", 0, 0), at("DP-2", 2560, 0)], me.clone()).unwrap());
        assert!(take(&log).is_empty() && !panel.settings_path.exists());
        assert!(!panel.try_outputs(&[main("DP-2")], me.clone()).unwrap());
        assert_eq!(take(&log), ["DP-2 main true"]);
        assert!(!pending(dir.path()) && panel.settings().main_screen_picked);

        // an older window doesn't ask either
        assert!(!panel.apply_outputs_unanswered(&[main("DP-1")], me.clone()).unwrap());
        assert_eq!(take(&log), ["DP-1 main true"]);
        // off, it can't be the main one
        let off = OutputChange { enabled: Some(false), ..main("DP-2") };
        assert!(panel.try_outputs(&[off], me.clone()).is_err() && take(&log).is_empty());

        // with a new size, all of it waits for the answer, and goes back at once
        let (dir, panel, log) = setup();
        let [bigger] = bigger();
        let mixed = [
            OutputChange { position: Some(Position { x: 1920, y: 0 }), primary: Some(true), ..bigger },
            at("DP-2", 0, 0),
        ];
        assert!(panel.try_outputs(&mixed, me).unwrap() && pending(dir.path()));
        let shown = panel.outputs().unwrap();
        assert_eq!((shown[0].position.x, shown[1].position.x, shown[0].primary), (1920, 0, true));
        panel.answer_outputs(false).unwrap();
        assert_eq!(take(&log), ["show", "undo to 1"]);
        assert!(!panel.settings().main_screen_picked);
        assert_eq!(panel.outputs().unwrap()[1].position.x, 2560);
    }

    /// Last1 Panel on Plasma with these screens, as kscreen-doctor gives them.
    fn plasma(outputs: serde_json::Value) -> (tempfile::TempDir, Panel, Arc<crate::exec::FakeExec>) {
        let screens = serde_json::json!({ "outputs": outputs }).to_string();
        let exec = Arc::new(crate::exec::FakeExec::new().on("kscreen-doctor", &screens));
        let dir = tempfile::tempdir().unwrap();
        let kde = crate::display::kde::Kde::new(exec.clone(), dir.path().join("sys"));
        let panel = Panel::with(
            exec.clone(),
            Desktop::Plasma,
            SysPaths { sys: dir.path().join("sys"), pci_ids: vec![] },
            dir.path().join("settings.json"),
            dir.path().join("icc"),
            Some(Box::new(kde)),
        );
        (dir, panel, exec)
    }

    /// What kscreen-doctor was asked to change.
    fn orders(exec: &crate::exec::FakeExec) -> Vec<String> {
        exec.calls().into_iter().map(|(_, args)| args.join(" ")).filter(|args| args != "-j").collect()
    }

    /// HDMI-A-1 shows what DP-1 does, DP-2 next to them: DP-1 off, then back on.
    #[test]
    fn a_duplicated_screen_turned_off_then_on_leaves_no_hole_on_plasma() {
        let turn = |tv: u32, on: bool, next: i32| {
            let screen = |id: u32, name: &str, on: bool, x: i32, w: u32, source: u32| {
                serde_json::json!({
                    "id": id, "name": name, "connected": true, "enabled": on, "priority": 4 - id, "currentModeId": "1",
                    "modes": [{ "id": "1", "refreshRate": 60.0, "size": { "width": w, "height": 1440 } }],
                    "pos": { "x": x, "y": 0 }, "scale": 1.0, "rotation": 1, "replicationSource": source
                })
            };
            let (_dir, panel, exec) = plasma(serde_json::json!([
                screen(1, "DP-1", !on, 0, 2560, 0),
                screen(2, "HDMI-A-1", true, 0, tv, 1),
                screen(3, "DP-2", true, next, 1920, 0),
            ]));
            let change = OutputChange { name: "DP-1".into(), enabled: Some(on), ..Default::default() };
            let kept = panel.whole_change(&panel.outputs().unwrap(), std::slice::from_ref(&change)).unwrap();
            assert!(panel.try_outputs(&[change], Owner::this_process()).unwrap());
            assert_eq!(orders(&exec).len(), 1);
            let places = kept.into_iter().filter_map(|c| Some((c.name, c.position?.x)));
            places.map(|(name, x)| format!("{name} {x}")).collect::<Vec<_>>()
        };
        // as wide as the other one, then not: DP-2 follows it, and goes back
        assert_eq!(turn(2560, false, 2560), ["HDMI-A-1 0"]);
        assert!(turn(2560, true, 2560).is_empty(), "KWin puts the TV back where it was by itself");
        assert_eq!(turn(1920, false, 2560), ["DP-2 1920", "HDMI-A-1 0"]);
        assert_eq!(turn(1920, true, 1920), ["DP-2 2560"]);
    }

    /// The desktop of the one who asked for it, on Plasma: upright on the left,
    /// the 240 Hz one on the right.
    #[test]
    fn two_screens_trade_places_on_plasma() {
        let screen = |name: &str, priority: u32, x: i32, (w, h, hz): (u32, u32, f64), rotation: u32, scale: f64| {
            serde_json::json!({
                "name": name, "connected": true, "enabled": true, "priority": priority, "currentModeId": "1",
                "modes": [
                    { "id": "1", "refreshRate": hz, "size": { "width": w, "height": h } },
                    { "id": "2", "refreshRate": 60.0, "size": { "width": 1280, "height": 720 } }
                ],
                "pos": { "x": x, "y": 0 }, "scale": scale, "rotation": rotation
            })
        };
        let plasma = |scale: f64| {
            plasma(serde_json::json!([
                screen("DP-1", 1, 0, (1920, 1080, 60.0), 2, 1.0),
                screen("DP-2", 2, 1080, (2560, 1440, 240.0), 1, scale),
            ]))
        };
        let at = |name: &str, x: i32| OutputChange {
            name: name.into(),
            position: Some(Position { x, y: 0 }),
            ..Default::default()
        };
        let me = Owner::this_process();

        for (scale, width) in [(1.0, 2560), (1.25, 2048)] {
            let (_dir, panel, exec) = plasma(scale);
            // both in one command, the main one with them
            let swap = [at("DP-1", width), OutputChange { primary: Some(true), ..at("DP-2", 0) }];
            assert!(!panel.try_outputs(&swap, me.clone()).unwrap());
            assert_eq!(
                orders(&exec),
                [format!(
                    "output.DP-1.position.{width},0 output.DP-2.position.0,0 output.DP-2.priority.100 output.DP-2.primary"
                )]
            );
            assert!(panel.settings().main_screen_picked);
        }

        // the one Plasma has already: nothing to change, but games go there now
        let (_dir, panel, exec) = plasma(1.0);
        let main = |panel: &Panel| {
            let shown = panel.shown_outputs().unwrap();
            shown.iter().filter(|o| o.primary).map(|o| (o.name.clone(), o.primary_by_default)).collect::<Vec<_>>()
        };
        assert_eq!(main(&panel), [("DP-1".to_string(), true)]);
        let same = OutputChange { name: "DP-1".into(), primary: Some(true), ..Default::default() };
        assert!(!panel.try_outputs(&[same], me.clone()).unwrap());
        assert_eq!(main(&panel), [("DP-1".to_string(), false)]);
        assert!(orders(&exec).is_empty());

        // with a new mode: no answer puts places and main screen back too
        let (_dir, panel, exec) = plasma(1.0);
        let small = OutputChange {
            mode: Some(crate::display::model::Mode::new(1280, 720, 60.0)),
            primary: Some(true),
            ..at("DP-2", 0)
        };
        assert!(panel.try_outputs(&[at("DP-1", 1280), small], me).unwrap());
        panel.answer_outputs(false).unwrap();
        let orders = orders(&exec);
        assert_eq!(
            orders[0],
            "output.DP-1.position.1280,0 output.DP-2.mode.2 output.DP-2.position.0,0 output.DP-2.priority.100 output.DP-2.primary"
        );
        for back in [
            "output.DP-1.position.0,0",
            "output.DP-1.priority.100 output.DP-1.primary",
            "output.DP-2.position.1080,0",
            "output.DP-2.mode.1",
        ] {
            assert!(orders[1].contains(back), "{}", orders[1]);
        }
        assert!(!orders[1].contains("DP-2.primary") && orders.len() == 2);
    }

    #[test]
    fn a_killed_window_leaves_the_screens_as_they_were() {
        for old_page in [false, true] {
            let (dir, panel, log) = setup();
            let (mut child, owner) = window();
            if old_page {
                assert!(panel.apply_outputs_unanswered(&bigger(), owner).unwrap());
            } else {
                assert!(panel.try_outputs(&bigger(), owner).unwrap());
            }
            std::thread::scope(|scope| {
                let guard = scope.spawn(|| panel.guard_trial());
                std::thread::sleep(Duration::from_millis(200));
                assert!(pending(dir.path()), "its window is there");
                child.kill().unwrap();
                let killed = std::time::Instant::now();
                guard.join().unwrap().unwrap();
                assert!(killed.elapsed() < Duration::from_secs(10), "right away, not at the end of the countdown");
            });
            let _ = child.wait();
            assert_eq!(take(&log), ["show", "undo to 1"]);
        }
    }

    #[test]
    fn a_page_that_only_speaks_up_to_go_back() {
        let (_dir, panel, log) = setup();
        let me = Owner::this_process();
        let before = panel.outputs().unwrap();
        // says nothing: kept
        assert!(panel.apply_outputs_unanswered(&bigger(), me.clone()).unwrap());
        assert!(!panel.watch_trial(SystemTime::now() + Duration::from_secs(SECONDS + 3)).unwrap());
        assert_eq!(take(&log), ["show", "keep, was 1"]);
        // says to go back, with everything the screens were
        let (_dir, panel, log) = setup();
        panel.apply_outputs_unanswered(&bigger(), me.clone()).unwrap();
        let back: Vec<OutputChange> = before.iter().map(OutputChange::restore).collect();
        assert!(!panel.apply_outputs_unanswered(&back, me.clone()).unwrap());
        assert_eq!(take(&log), ["show", "undo to 1"]);
        // another change right away: the first one was fine
        panel.apply_outputs_unanswered(&bigger(), me.clone()).unwrap();
        let smaller = [OutputChange { name: "DP-1".into(), scale: Some(1.0), ..Default::default() }];
        panel.apply_outputs_unanswered(&smaller, me).unwrap();
        assert_eq!(take(&log), ["show", "keep, was 1", "show"]);
    }

    #[test]
    fn a_damaged_trial_is_not_waited_for() {
        let (dir, panel, log) = setup();
        fs::write(dir.path().join(FILE), "{\"owner\":").unwrap();
        assert!(!panel.watch_trial(SystemTime::now()).unwrap());
        assert!(!pending(dir.path()) && take(&log).is_empty());
    }
}
