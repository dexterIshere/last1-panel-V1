//! gpu-screen-recorder while a game runs (clips.rs): on the game's screen, moved along with
//! it, stopped with the game so nothing from the desktop gets kept.

use crate::clips;
use crate::games::screen::Spot;
use crate::i18n::t;
use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// How often we look where the game is.
const LOOK: Duration = if cfg!(test) { Duration::ZERO } else { Duration::from_secs(10) };
/// A game has loaded by then: if its window can't be told, the screen in use is its screen.
const LOADED: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(30) };
/// Recorder that died: when to try again.
const RETRY: Duration = Duration::from_secs(60);
/// Died this fast on a given screen: it can't film that one.
const REFUSED: Duration = Duration::from_secs(10);
/// It listens to signals by then. Before that, one could kill it.
const LISTENING: Duration = if cfg!(test) { Duration::from_millis(500) } else { Duration::from_secs(2) };

/// Less than this left on the disk of the clips (1 GiB, a few minutes of video): that's why
/// a video didn't start.
const LOW_SPACE: u64 = 1 << 30;

/// What F9 did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Video {
    Started,
    Stopped,
    /// Asked, but no video came. We don't know why.
    Refused,
    /// No video came, and the disk of the clips is nearly full.
    NoRoom,
}

impl Video {
    /// What the player is told.
    pub fn text(self) -> String {
        match self {
            Video::Started => t("Enregistrement lancé (F9 pour l'arrêter).", "Recording started (F9 to stop it)."),
            Video::Stopped => t(
                "Enregistrement arrêté : la vidéo arrive dans Clips.",
                "Recording stopped: the video is coming to Clips.",
            ),
            Video::Refused => {
                t("La vidéo n'a pas démarré. Appuyez de nouveau sur F9.", "The video didn't start. Press F9 again.")
            }
            Video::NoRoom => t(
                "La vidéo n'a pas démarré. Libérez de la place sur le disque, puis appuyez de nouveau sur F9.",
                "The video didn't start. Free up some space on your disk, then press F9 again.",
            ),
        }
    }
}

struct Recorder {
    child: Child,
    /// Monitor it films, None: the first one it finds.
    screen: Option<String>,
    since: Instant,
    /// F9 video in progress.
    filming: bool,
}

impl Recorder {
    fn signal(&self, signal: i32) {
        std::thread::sleep(LISTENING.saturating_sub(self.since.elapsed()));
        // SAFETY: kill(2) on a process we spawned and haven't waited for yet
        unsafe { libc::kill(self.child.id() as i32, signal) };
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// The clips of the running game.
pub struct GameClips {
    folder: PathBuf,
    /// Called with each saved video (`last1-panel-cli clip-saved`).
    script: PathBuf,
    recorder: Option<Recorder>,
    retry_at: Instant,
    look_at: Instant,
    /// The game's screen is known, no more guessing for this game.
    settled: bool,
    /// The recorder refused the game's screen: whichever it finds, for this game.
    any_screen: bool,
    /// [`LOW_SPACE`], tests change it.
    low_space: u64,
}

impl GameClips {
    pub fn new(folder: PathBuf, script: PathBuf) -> Self {
        let now = Instant::now();
        Self {
            folder,
            script,
            recorder: None,
            retry_at: now,
            look_at: now,
            settled: false,
            any_screen: false,
            low_space: LOW_SPACE,
        }
    }

    /// Called all along a game: starts the recorder, and restarts it if it died or if the
    /// game is on another screen (never in the middle of a video). `env`: the desktop's vars.
    /// `find`: the game's screen, None when there's only one.
    pub fn follow(&mut self, env: impl Fn() -> BTreeMap<String, String>, mut find: impl FnMut() -> Option<Spot>) {
        let now = Instant::now();
        if let Some(recorder) = &mut self.recorder
            && !recorder.alive()
        {
            let refused = recorder.screen.is_some() && recorder.since.elapsed() < REFUSED;
            self.any_screen |= refused;
            self.retry_at = if refused { now } else { now + RETRY };
            self.recorder = None;
        }
        let Some(recorder) = &self.recorder else {
            if now >= self.retry_at {
                let spot = if self.any_screen { None } else { find() };
                self.settled |= spot.as_ref().is_some_and(|spot| spot.seen);
                self.start(spot.map(|spot| spot.screen), &env());
            }
            return;
        };
        if recorder.filming || self.any_screen || now < self.look_at {
            return;
        }
        self.look_at = now + LOOK;
        let Some(spot) = find() else { return };
        if !spot.seen && (self.settled || recorder.since.elapsed() < LOADED) {
            return;
        }
        self.settled = true;
        if recorder.screen.as_ref() != Some(&spot.screen) {
            self.stop_recorder();
            self.start(Some(spot.screen), &env());
        }
    }

    fn start(&mut self, screen: Option<String>, env: &BTreeMap<String, String>) {
        let now = Instant::now();
        let _ = fs::create_dir_all(&self.folder);
        let args = clips::command(&self.folder, &self.script, screen.as_deref());
        let mut command = Command::new(&args[0]);
        command.args(&args[1..]).envs(env).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        crate::exec::without_appimage_env(&mut command);
        match command.spawn() {
            Ok(child) => self.recorder = Some(Recorder { child, screen, since: now, filming: false }),
            Err(_) => self.retry_at = now + RETRY,
        }
        self.look_at = now + LOOK;
    }

    /// Game over, or clips turned off.
    pub fn stop(&mut self) {
        self.stop_recorder();
        self.settled = false;
        self.any_screen = false;
        self.retry_at = Instant::now();
    }

    /// SIGINT: a video in progress gets finished and kept. One that hangs is killed, however
    /// long the video was (an hour takes a few seconds to finish).
    fn stop_recorder(&mut self) {
        let Some(mut recorder) = self.recorder.take() else { return };
        recorder.signal(libc::SIGINT);
        if !wait_until(Duration::from_secs(60), || !recorder.alive()) {
            let _ = recorder.child.kill();
            let _ = recorder.child.wait();
        }
    }

    /// F8: keeps the last minute.
    pub fn save(&self) {
        if let Some(recorder) = &self.recorder {
            recorder.signal(libc::SIGUSR1);
        }
    }

    /// F9: starts a video, or stops the one in progress. None: nothing records (no game).
    /// The recorder answers nothing, but a video that did start shows up in the folder at
    /// once. If none does, the recorder starts over: we'd no longer know what F9 will do.
    pub fn video(&mut self) -> Option<Video> {
        let folder = self.folder.clone();
        let recorder = self.recorder.as_mut()?;
        if !recorder.alive() {
            return None;
        }
        if recorder.filming {
            recorder.signal(libc::SIGRTMIN());
            recorder.filming = false;
            return Some(Video::Stopped);
        }
        let before = videos(&folder);
        let new =
            || videos(&folder).into_iter().filter(|video| !before.contains(video)).map(|video| folder.join(video));
        let empty = |video: &PathBuf| video.metadata().is_ok_and(|meta| meta.len() == 0);
        // on a full disk the file shows up too, but nothing gets written to it
        let full = free_space(&folder).is_some_and(|free| free < self.low_space);
        recorder.signal(libc::SIGRTMIN());
        if wait_until(Duration::from_secs(3), || new().any(|video| !full || !empty(&video))) {
            recorder.filming = true;
            return Some(Video::Started);
        }
        self.stop_recorder();
        self.retry_at = Instant::now();
        for video in new().filter(empty) {
            let _ = fs::remove_file(video);
        }
        Some(if full { Video::NoRoom } else { Video::Refused })
    }
}

/// Bytes left for the player on the disk `dir` is on.
fn free_space(dir: &Path) -> Option<u64> {
    let dir = CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs(3) reads a C string and fills the struct we give it
    unsafe {
        let mut disk: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(dir.as_ptr(), &mut disk) == 0).then(|| disk.f_bavail.saturating_mul(disk.f_frsize))
    }
}

/// Videos the recorder is writing or just wrote (`Video_<date>.mp4`, renamed once saved).
fn videos(folder: &Path) -> Vec<OsString> {
    let names = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.file_name());
    names.filter(|name| name.to_string_lossy().starts_with("Video_")).collect()
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while !done() {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Acts like gpu-screen-recorder 6.2 (its sources): screens it knows, F9 (SIGRTMIN)
    /// ignored without `-ro`, a video in progress finished when it stops, an empty file on a
    /// full disk.
    const FAKE: &str = r#"#!/bin/bash
echo "$*" >> DIR/calls
while [ $# -gt 0 ]; do
  case $1 in -w) screen=$2 ;; -ro) videos=$2 ;; -sc) script=$2 ;; -o) folder=$2 ;; esac
  shift 2
done
case $screen in screen | DP-1 | DP-2) ;; *) exit 50 ;; esac
finish() { [ -z "$video" ] || "$script" "$video" regular; video=; }
trap '"$script" "$folder/Replay_1.mp4" replay' USR1
start() { video=$videos/Video_$SECONDS.mp4; if [ -e DIR/full ]; then : > "$video"; video=; else echo > "$video"; fi; }
trap 'if [ -n "$video" ]; then finish; elif [ -n "$videos" ]; then start; fi' RTMIN
trap 'finish; exit 0' INT
while :; do sleep 0.02; done
"#;

    struct Pc {
        dir: tempfile::TempDir,
        clips: GameClips,
    }

    impl Pc {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().display().to_string();
            for (name, text) in [
                ("gpu-screen-recorder", FAKE.replace("DIR", &root)),
                (
                    "clip-saved.sh",
                    format!("#!/bin/sh\nmv \"$1\" \"$1.saved\" 2>/dev/null\necho \"$2\" >> {root}/saved\n"),
                ),
            ] {
                fs::write(dir.path().join(name), text).unwrap();
                fs::set_permissions(dir.path().join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755))
                    .unwrap();
            }
            let clips = GameClips::new(dir.path().join("Videos"), dir.path().join("clip-saved.sh"));
            Self { dir, clips }
        }

        /// One pass of the service, with the game there.
        fn follow(&mut self, spot: Option<(&str, bool)>) {
            let path = format!("{}:{}", self.dir.path().display(), std::env::var("PATH").unwrap());
            let env = || BTreeMap::from([("PATH".to_string(), path.clone())]);
            self.clips.follow(env, || spot.map(|(screen, seen)| Spot { screen: screen.into(), seen }));
        }

        fn read(&self, file: &str) -> String {
            fs::read_to_string(self.dir.path().join(file)).unwrap_or_default()
        }

        /// Screens filmed so far, one per recorder started.
        fn screens(&self) -> Vec<String> {
            // the last one started needs a moment to say it
            std::thread::sleep(Duration::from_millis(300));
            self.read("calls").lines().map(|args| args.split(' ').nth(1).unwrap().to_string()).collect()
        }
    }

    #[test]
    fn f8_and_f9_do_what_they_say() {
        let mut pc = Pc::new();
        assert_eq!(pc.clips.video(), None);
        pc.follow(None);
        pc.clips.save();
        assert_eq!(pc.clips.video(), Some(Video::Started));
        assert_eq!(videos(&pc.dir.path().join("Videos")).len(), 1);
        assert_eq!(pc.clips.video(), Some(Video::Stopped));
        assert!(wait_until(Duration::from_secs(5), || pc.read("saved") == "replay\nregular\n"), "{}", pc.read("saved"));
        // the game quits during a video: it's kept
        assert_eq!(pc.clips.video(), Some(Video::Started));
        pc.clips.stop();
        assert_eq!(pc.read("saved"), "replay\nregular\nregular\n");
        assert_eq!(pc.clips.video(), None);
        assert_eq!(pc.screens(), ["screen"]);
    }

    #[test]
    fn video_that_does_not_start_is_not_announced() {
        let mut pc = Pc::new();
        pc.follow(None);
        // a file where the folder should be: nothing can be written
        fs::remove_dir_all(pc.dir.path().join("Videos")).unwrap();
        fs::write(pc.dir.path().join("Videos"), "").unwrap();
        assert_eq!(pc.clips.video(), Some(Video::Refused));
        // the recorder started over: F9 works again
        fs::remove_file(pc.dir.path().join("Videos")).unwrap();
        pc.follow(None);
        assert_eq!(pc.clips.video(), Some(Video::Started));
        pc.clips.stop();
        // we don't know why it didn't start, we don't make up a reason
        assert_eq!(Video::Refused.text(), "La vidéo n'a pas démarré. Appuyez de nouveau sur F9.");
    }

    #[test]
    fn a_full_disk_is_said_and_leaves_no_empty_video() {
        let mut pc = Pc::new();
        let folder = pc.dir.path().join("Videos");
        pc.follow(None);
        assert!(free_space(&folder).unwrap() > 0);
        // full: the recorder makes the file and can't write to it
        pc.clips.low_space = u64::MAX;
        fs::write(pc.dir.path().join("full"), "").unwrap();
        assert_eq!(pc.clips.video(), Some(Video::NoRoom));
        assert!(Video::NoRoom.text().contains("Libérez de la place"), "{}", Video::NoRoom.text());
        assert_eq!(videos(&folder), Vec::<OsString>::new());
        assert_eq!(pc.read("saved"), "");
        // nearly full: the video starts, so it's said to have started
        fs::remove_file(pc.dir.path().join("full")).unwrap();
        pc.follow(None);
        assert_eq!(pc.clips.video(), Some(Video::Started));
        pc.clips.stop();
        assert_eq!(pc.read("saved"), "regular\n");
    }

    #[test]
    fn recorder_goes_where_the_game_is() {
        let mut pc = Pc::new();
        // game starting: the screen in use
        pc.follow(Some(("DP-1", false)));
        assert_eq!(pc.screens(), ["DP-1"]);
        // its window opens on the other one
        pc.follow(Some(("DP-2", true)));
        assert_eq!(pc.screens(), ["DP-1", "DP-2"]);
        // alt-tab to the first screen: the game's still on the second one
        std::thread::sleep(LOADED);
        pc.follow(Some(("DP-1", false)));
        assert_eq!(pc.screens(), ["DP-1", "DP-2"]);
        // never cut a video
        assert_eq!(pc.clips.video(), Some(Video::Started));
        pc.follow(Some(("DP-1", true)));
        assert_eq!(pc.screens(), ["DP-1", "DP-2"]);
        assert_eq!(pc.clips.video(), Some(Video::Stopped));
        pc.follow(Some(("DP-1", true)));
        assert_eq!(pc.screens(), ["DP-1", "DP-2", "DP-1"]);
        pc.clips.stop();
    }

    #[test]
    fn game_that_cannot_be_told_from_the_rest_is_where_you_play() {
        let mut pc = Pc::new();
        pc.follow(Some(("DP-1", false)));
        pc.follow(Some(("DP-2", false)));
        assert_eq!(pc.screens(), ["DP-1"]);
        std::thread::sleep(LOADED);
        // loaded: the screen in use is the game's, once and for all
        pc.follow(Some(("DP-2", false)));
        std::thread::sleep(LOADED);
        pc.follow(Some(("DP-1", false)));
        assert_eq!(pc.screens(), ["DP-1", "DP-2"]);
        pc.clips.stop();
    }

    #[test]
    fn screen_the_recorder_refuses_does_not_stop_the_clips() {
        let mut pc = Pc::new();
        pc.follow(Some(("DP-9", true)));
        assert_eq!(pc.screens(), ["DP-9"]);
        pc.follow(Some(("DP-9", true)));
        pc.follow(Some(("DP-9", true)));
        assert_eq!(pc.screens(), ["DP-9", "screen"]);
        assert_eq!(pc.clips.video(), Some(Video::Started));
        pc.clips.stop();
    }
}
