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
        Ok(())
    }

    /// Shows these changes until `answer_outputs`, or until the time runs out.
    /// True if there's something to answer. The caller starts a guard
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
        let changes = self.whole_change(&before, changes)?;
        if changes.is_empty() {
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
            Features {
                primary: false,
                bit_depths: vec![],
                live_color: false,
                icc_transfer: Transfer::Srgb,
                read_only: None,
            }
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
        fn apply(&self, _: &[OutputChange]) -> CoreResult<()> {
            unreachable!("nothing is kept without an answer")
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
