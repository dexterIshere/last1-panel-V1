//! "Which game is this window of?", answered on the session bus: a KWin script can't look
//! into /proc by itself (display/kwin_main_screen.js). Hyprland's can.

use crate::games::screen::game_of;
use std::path::Path;
use std::time::Duration;
use zbus::blocking::{Connection, connection, fdo::DBusProxy};

const NAME: &str = "fun.last1.Panel";
const PATH: &str = "/Games";
const KWIN: &str = "org.kde.KWin";

struct Games;

#[zbus::interface(name = "fun.last1.Panel.Games")]
impl Games {
    /// Empty when it isn't one's.
    fn game_of(&self, pid: i32, class: &str) -> String {
        let pid = u64::try_from(pid).ok();
        pid.and_then(|pid| game_of(Path::new("/proc"), pid, class)).unwrap_or_default()
    }
}

/// Answers KWin as long as it's there.
pub fn serve() -> zbus::Result<()> {
    let bus = connection::Builder::session()?.name(NAME)?.serve_at(PATH, Games)?.build()?;
    while kwin_is_there(&bus)? {
        std::thread::sleep(Duration::from_secs(30));
    }
    Ok(())
}

fn kwin_is_there(bus: &Connection) -> zbus::Result<bool> {
    Ok(DBusProxy::new(bus)?.name_has_owner(KWIN.try_into()?)?)
}
