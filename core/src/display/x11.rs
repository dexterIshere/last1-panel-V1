//! Main screen of X11 games (Proton, Steam, native ones) on Hyprland: RandR's
//! primary output, which Hyprland never sets on its Xwayland. Without one, Wine
//! takes the first screen that was plugged in. xrandr isn't installed on every
//! PC, and it's five small requests: we write them ourselves.

use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Xwayland answers right away or not at all.
const ANSWER: Duration = Duration::from_millis(500);

/// How often to look whether another Xwayland took over: Hyprland leaves the old
/// one running, which has nothing more to say.
const TAKEN_OVER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

const QUERY_EXTENSION: u8 = 98;
/// RandR requests.
const QUERY_VERSION: u8 = 0;
const SELECT_INPUT: u8 = 4;
const OUTPUT_INFO: u8 = 9;
const RESOURCES_CURRENT: u8 = 25;
const SET_PRIMARY: u8 = 30;
const GET_PRIMARY: u8 = 31;

/// Socket of ":1" or ":1.0" (`DISPLAY`), this PC's displays only.
pub fn socket(display: &str) -> Option<PathBuf> {
    let number = display.strip_prefix(':')?.split('.').next()?;
    number.parse::<u16>().ok().map(|n| PathBuf::from(format!("/tmp/.X11-unix/X{n}")))
}

/// Name of the main screen X11 games see, `None` if nobody set one.
pub fn primary(socket: &Path) -> Result<Option<String>> {
    let mut x11 = Connection::open(socket)?;
    let output = x11.primary()?;
    Ok(x11.outputs()?.into_iter().find(|(id, _)| *id == output).map(|(_, name)| name))
}

/// Makes this screen the main one. False if X11 doesn't have it (yet).
pub fn set_primary(socket: &Path, name: &str) -> Result<bool> {
    Connection::open(socket)?.set_primary(name)
}

/// Calls `wanted` for the screen to keep as the main one, now and each time
/// screens change, until Xwayland goes away or another takes over.
pub fn keep_primary(socket: &Path, mut wanted: impl FnMut() -> Option<String>) -> Result<()> {
    let made = || std::fs::metadata(socket).ok().map(|file| (file.ino(), file.ctime(), file.ctime_nsec()));
    let ours = made();
    let mut x11 = Connection::open(socket)?;
    x11.request(SELECT_INPUT, &[x11.root, 0b111])?;
    // a screen that just came in gets its name a moment later
    let mut looks = 0;
    loop {
        if let Some(name) = wanted() {
            looks = if x11.set_primary(&name)? { 0 } else { looks + 1 };
        } else {
            looks = 0;
        }
        let again = (1..10).contains(&looks);
        while !x11.wait_for_change(Some(if again { Duration::from_secs(1) } else { TAKEN_OVER }))? && !again {
            // gone from /tmp: cleaned up, Xwayland itself is still there
            if made().is_some_and(|now| ours != Some(now)) {
                return Err(ErrorKind::ConnectionReset.into());
            }
        }
        // one plug, several events
        while x11.wait_for_change(Some(Duration::from_millis(300)))? {}
    }
}

struct Connection {
    stream: UnixStream,
    root: u32,
    /// RandR's request number.
    randr: u8,
    /// An event came in while an answer was awaited.
    changed: bool,
}

fn odd(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, format!("X11: {what}"))
}

fn u16_at(bytes: &[u8], at: usize) -> Result<usize> {
    let bytes = bytes.get(at..at + 2).ok_or_else(|| odd("short answer"))?;
    Ok(usize::from(u16::from_le_bytes([bytes[0], bytes[1]])))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    let bytes = bytes.get(at..at + 4).ok_or_else(|| odd("short answer"))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

impl Connection {
    fn open(socket: &Path) -> Result<Self> {
        let stream = UnixStream::connect(socket).or_else(|error| {
            // /tmp cleaned up: Xwayland listens there too
            let name = SocketAddr::from_abstract_name(socket.as_os_str().as_encoded_bytes())?;
            UnixStream::connect_addr(&name).map_err(|_| error)
        })?;
        stream.set_read_timeout(Some(ANSWER))?;
        stream.set_write_timeout(Some(ANSWER))?;
        let mut x11 = Self { stream, root: 0, randr: 0, changed: false };

        // little endian, protocol 11.0, no authorization (Hyprland asks for none)
        x11.stream.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
        let mut head = [0; 8];
        x11.stream.read_exact(&mut head)?;
        let mut setup = vec![0; u16_at(&head, 6)? * 4];
        x11.stream.read_exact(&mut setup)?;
        if head[0] != 1 {
            return Err(odd("refused"));
        }
        let (vendor, formats) = (u16_at(&setup, 16)?, setup.get(21).copied().unwrap_or(0));
        x11.root = u32_at(&setup, 32 + vendor.next_multiple_of(4) + usize::from(formats) * 8)?;

        let name = b"RANDR\0\0\0";
        let mut query = vec![QUERY_EXTENSION, 0, 4, 0, 5, 0, 0, 0];
        query.extend_from_slice(name);
        x11.stream.write_all(&query)?;
        let answer = x11.answer()?;
        if answer[8] == 0 {
            return Err(odd("no RandR"));
        }
        x11.randr = answer[9];
        x11.ask(QUERY_VERSION, &[1, 5])?;
        Ok(x11)
    }

    fn request(&mut self, minor: u8, words: &[u32]) -> Result<()> {
        let mut bytes = vec![self.randr, minor];
        bytes.extend_from_slice(&(words.len() as u16 + 1).to_le_bytes());
        words.iter().for_each(|word| bytes.extend_from_slice(&word.to_le_bytes()));
        self.stream.write_all(&bytes)
    }

    fn ask(&mut self, minor: u8, words: &[u32]) -> Result<Vec<u8>> {
        self.request(minor, words)?;
        self.answer()
    }

    /// The next answer, events set aside. Requests go one at a time: it's the
    /// one to the last.
    fn answer(&mut self) -> Result<Vec<u8>> {
        loop {
            let mut packet = vec![0; 32];
            self.stream.read_exact(&mut packet)?;
            match packet[0] {
                0 => return Err(odd(&format!("error {} on request {}", packet[1], packet[8]))),
                1 => {
                    let rest = u32_at(&packet, 4)? as usize * 4;
                    if rest > 1 << 20 {
                        return Err(odd("answer too long"));
                    }
                    packet.resize(32 + rest, 0);
                    self.stream.read_exact(&mut packet[32..])?;
                    return Ok(packet);
                }
                _ => self.changed = true,
            }
        }
    }

    /// Outputs, with the name of their connector.
    fn outputs(&mut self) -> Result<Vec<(u32, String)>> {
        let all = self.ask(RESOURCES_CURRENT, &[self.root])?;
        let (time, crtcs, count) = (u32_at(&all, 12)?, u16_at(&all, 16)?, u16_at(&all, 18)?);
        let mut outputs = Vec::new();
        for i in 0..count {
            let id = u32_at(&all, 32 + (crtcs + i) * 4)?;
            // one that just went away isn't there to answer
            let Ok(info) = self.ask(OUTPUT_INFO, &[id, time]) else { continue };
            let lists = u16_at(&info, 26)? + u16_at(&info, 28)? + u16_at(&info, 32)?;
            let start = 36 + lists * 4;
            let name = info.get(start..start + u16_at(&info, 34)?).unwrap_or_default();
            outputs.push((id, String::from_utf8_lossy(name).into_owned()));
        }
        Ok(outputs)
    }

    fn primary(&mut self) -> Result<u32> {
        u32_at(&self.ask(GET_PRIMARY, &[self.root])?, 8)
    }

    fn set_primary(&mut self, name: &str) -> Result<bool> {
        let Some((id, _)) = self.outputs()?.into_iter().find(|(_, output)| output == name) else { return Ok(false) };
        if self.primary()? == id {
            return Ok(true);
        }
        self.request(SET_PRIMARY, &[self.root, id])?;
        // it has no answer of its own, this one comes after
        Ok(self.primary()? == id)
    }

    /// Waits for screens to change, at most this long. False if they didn't.
    fn wait_for_change(&mut self, at_most: Option<Duration>) -> Result<bool> {
        if std::mem::take(&mut self.changed) {
            return Ok(true);
        }
        self.stream.set_read_timeout(at_most)?;
        let mut packet = [0; 32];
        // whole packets only: an event is written in one go
        let read = self.stream.read_exact(&mut packet);
        self.stream.set_read_timeout(Some(ANSWER))?;
        match read {
            Ok(()) => Ok(true),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};

    const ROOT: u32 = 0x4a;
    const RANDR: u8 = 140;

    /// What a make-believe Xwayland has: its outputs, and the main one.
    #[derive(Default)]
    pub(crate) struct Screens {
        pub names: Vec<&'static str>,
        pub primary: Option<&'static str>,
        clients: Vec<UnixStream>,
    }

    /// Answers like Xwayland, on a socket of ours.
    pub(crate) fn xwayland(dir: &Path, names: &[&'static str]) -> (PathBuf, Arc<Mutex<Screens>>) {
        let socket = dir.join("X1");
        let listener = UnixListener::bind(&socket).unwrap();
        let screens = Arc::new(Mutex::new(Screens { names: names.to_vec(), ..Default::default() }));
        let shared = Arc::clone(&screens);
        std::thread::spawn(move || {
            for client in listener.incoming().map_while(Result::ok) {
                shared.lock().unwrap().clients.push(client.try_clone().unwrap());
                let screens = Arc::clone(&shared);
                std::thread::spawn(move || serve(client, &screens));
            }
        });
        (socket, screens)
    }

    impl Screens {
        /// Screens come and go, clients are told.
        pub(crate) fn now(&mut self, names: &[&'static str]) {
            self.names = names.to_vec();
            self.primary = self.primary.filter(|name| names.contains(name));
            let mut event = [0; 32];
            event[0] = 90;
            self.clients.retain_mut(|client| client.write_all(&event).is_ok());
        }

        fn gone(&mut self) {
            self.clients.drain(..).for_each(|client| client.shutdown(std::net::Shutdown::Both).unwrap());
        }
    }

    fn serve(mut client: UnixStream, screens: &Mutex<Screens>) -> Option<()> {
        let word = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        client.read_exact(&mut [0; 12]).ok()?;
        // "Test" as the vendor, one pixmap format, one screen
        let mut setup = vec![0; 32 + 4 + 8 + 40];
        (setup[16], setup[20], setup[21]) = (4, 1, 1);
        setup[32 + 4 + 8..32 + 4 + 8 + 4].copy_from_slice(&ROOT.to_le_bytes());
        let mut head = vec![1, 0, 11, 0, 0, 0, (setup.len() / 4) as u8, 0];
        head.append(&mut setup);
        client.write_all(&head).ok()?;

        loop {
            let mut head = [0; 4];
            client.read_exact(&mut head).ok()?;
            let mut body = vec![0; usize::from(u16::from_le_bytes([head[2], head[3]])) * 4 - 4];
            client.read_exact(&mut body).ok()?;
            let mut screens = screens.lock().unwrap();
            let mut answer = vec![0; 32];
            answer[0] = 1;
            match (head[0], head[1]) {
                (QUERY_EXTENSION, _) => {
                    assert_eq!(&body[4..9], b"RANDR");
                    (answer[8], answer[9]) = (1, RANDR);
                }
                (RANDR, QUERY_VERSION) => answer[8] = 1,
                (RANDR, SELECT_INPUT) => continue,
                (RANDR, RESOURCES_CURRENT) => {
                    assert_eq!(word(&body, 0), ROOT);
                    // one CRTC each
                    let count = screens.names.len() as u8;
                    (answer[16], answer[18]) = (count, count);
                    let ids = (0..u32::from(count)).map(|i| 200 + i).chain((0..u32::from(count)).map(|i| 100 + i));
                    ids.for_each(|id| answer.extend_from_slice(&id.to_le_bytes()));
                }
                (RANDR, OUTPUT_INFO) => {
                    let name = screens.names[word(&body, 0) as usize - 100].as_bytes();
                    // a CRTC and two modes before the name
                    answer.extend_from_slice(&[0; 4 + 3 * 4]);
                    (answer[26], answer[28], answer[34]) = (1, 2, name.len() as u8);
                    answer.extend_from_slice(name);
                    answer.resize(answer.len().next_multiple_of(4), 0);
                }
                (RANDR, SET_PRIMARY) => {
                    screens.primary = Some(screens.names[word(&body, 4) as usize - 100]);
                    continue;
                }
                (RANDR, GET_PRIMARY) => {
                    let at = screens.names.iter().position(|name| Some(*name) == screens.primary);
                    answer[8] = at.map_or(0, |at| 100 + at as u8);
                }
                other => panic!("unknown request {other:?}"),
            }
            let rest = (answer.len() as u32 - 32) / 4;
            answer[4..8].copy_from_slice(&rest.to_le_bytes());
            client.write_all(&answer).ok()?;
        }
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("never happened: {what}");
    }

    #[test]
    fn the_display_is_this_pcs_own() {
        assert_eq!(socket(":1"), Some(PathBuf::from("/tmp/.X11-unix/X1")));
        assert_eq!(socket(":0.0"), Some(PathBuf::from("/tmp/.X11-unix/X0")));
        assert_eq!((socket("other:0"), socket(":../x"), socket("")), (None, None, None));
    }

    #[test]
    fn the_main_screen_is_set_by_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let (socket, screens) = xwayland(dir.path(), &["DP-1", "HDMI-A-1"]);
        assert_eq!(primary(&socket).unwrap(), None);
        assert!(set_primary(&socket, "HDMI-A-1").unwrap());
        assert_eq!(screens.lock().unwrap().primary, Some("HDMI-A-1"));
        assert_eq!(primary(&socket).unwrap().as_deref(), Some("HDMI-A-1"));
        assert!(!set_primary(&socket, "DP-3").unwrap(), "not plugged in");
        assert_eq!(primary(&socket).unwrap().as_deref(), Some("HDMI-A-1"));
        assert!(primary(&dir.path().join("X2")).is_err(), "nobody there");
    }

    #[test]
    fn the_main_screen_is_put_back_when_it_is_lost() {
        let dir = tempfile::tempdir().unwrap();
        let (socket, screens) = xwayland(dir.path(), &["DP-1", "DP-2"]);
        let keeper = std::thread::spawn(move || keep_primary(&socket, || Some("DP-2".into())));
        let main = || screens.lock().unwrap().primary;
        until("set at the start", || main() == Some("DP-2"));
        screens.lock().unwrap().now(&["DP-1"]);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(main(), None);
        screens.lock().unwrap().now(&["DP-1", "DP-2"]);
        until("plugged back in", || main() == Some("DP-2"));
        // it comes in before its name does
        screens.lock().unwrap().now(&["DP-1", "XWAYLAND2"]);
        std::thread::sleep(Duration::from_millis(500));
        screens.lock().unwrap().names[1] = "DP-2";
        until("named after a while", || main() == Some("DP-2"));

        screens.lock().unwrap().gone();
        assert!(keeper.join().unwrap().is_err(), "Xwayland restarts: the caller starts over");
    }

    #[test]
    fn another_xwayland_takes_over() {
        let dir = tempfile::tempdir().unwrap();
        let (socket, screens) = xwayland(dir.path(), &["DP-1", "DP-2"]);
        let at = socket.clone();
        let keeper = std::thread::spawn(move || keep_primary(&at, || Some("DP-2".into())));
        until("set at the start", || screens.lock().unwrap().primary == Some("DP-2"));
        std::fs::remove_file(&socket).unwrap();
        std::thread::sleep(TAKEN_OVER + Duration::from_millis(300));
        assert!(!keeper.is_finished(), "/tmp cleaned up");
        let _new = UnixListener::bind(&socket).unwrap();
        assert!(keeper.join().unwrap().is_err(), "the old one is still running");
    }
}
