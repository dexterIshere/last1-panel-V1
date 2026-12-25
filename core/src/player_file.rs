//! Files the player owns (desktop config, settings): read without losing a
//! byte, written only when something really changes (Hyprland reloads the
//! whole desktop as soon as one of its files is written), never half-written,
//! and copied before a rewrite nobody asked for.

use crate::error::{CoreError, CoreResult};
use crate::i18n::t;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Bytes that aren't UTF-8 (an old Latin-1 accent) go through the text as
/// characters nobody uses (end of the last private plane), and come back as
/// they were in the file.
const STRAY: u32 = 0x10_FE00;

fn is_stray(c: char) -> bool {
    (STRAY..STRAY + 256).contains(&(c as u32))
}

/// Text of these bytes, stray ones kept (see `STRAY`).
fn decode(bytes: &[u8]) -> CoreResult<String> {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        if chunk.valid().contains(is_stray) {
            return Err(CoreError::message(t("fichier illisible", "unreadable file")));
        }
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().filter_map(|byte| char::from_u32(STRAY + u32::from(*byte))));
    }
    Ok(text)
}

fn encode(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut buffer = [0; 4];
    for c in text.chars() {
        if is_stray(c) {
            bytes.push((c as u32 - STRAY) as u8);
        } else {
            bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        }
    }
    bytes
}

fn error(path: &Path, error: impl std::fmt::Display) -> CoreError {
    CoreError::message(format!("{} : {error}", path.display()))
}

/// The whole file, empty if there's none. A file that's there but can't be
/// read is an error: nothing may be written over it.
pub fn read(path: &Path) -> CoreResult<String> {
    match fs::read(path) {
        Ok(bytes) => decode(&bytes).map_err(|e| error(path, e)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(error(path, e)),
    }
}

/// Writes `text` (from `read`, or ours), all of it or nothing. True if the
/// file changed: same content, nothing touched.
pub fn write(path: &Path, text: &str) -> CoreResult<bool> {
    static WRITES: AtomicU64 = AtomicU64::new(0);

    let bytes = encode(text);
    if fs::read(path).is_ok_and(|current| current == bytes) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    // a link (dotfiles kept elsewhere) stays a link, its target is what changes
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if target == path && fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink()) {
        fs::write(path, bytes).map_err(|e| error(path, e))?;
        return Ok(true);
    }

    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let write = WRITES.fetch_add(1, Ordering::Relaxed);
    let temporary = target.with_file_name(format!(".{name}.last1-panel.{}-{write}", std::process::id()));
    let placed = (|| {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(&bytes)?;
        if let Ok(meta) = fs::metadata(&target) {
            fs::set_permissions(&temporary, meta.permissions())?;
        }
        file.sync_all()?;
        fs::rename(&temporary, &target)
    })();
    if placed.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    placed.map_err(|e| error(path, e))?;
    Ok(true)
}

/// Copies the file next to it (`.last1-panel.bak`, then `.2.bak`...) before a
/// rewrite. Earlier copies stay: the first one is the player's original.
/// `None` when there's nothing to copy.
pub fn keep_copy(path: &Path) -> CoreResult<Option<PathBuf>> {
    let current = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(path, e)),
    };
    for n in 1.. {
        let copy = copy_path(path, n);
        match fs::read(&copy) {
            Ok(kept) if kept == current => return Ok(Some(copy)),
            Ok(_) => continue,
            Err(e) if e.kind() != ErrorKind::NotFound => continue,
            Err(_) => {}
        }
        fs::copy(path, &copy).map_err(|e| error(path, e))?;
        return Ok(Some(copy));
    }
    Ok(None)
}

fn copy_path(path: &Path, n: u32) -> PathBuf {
    let number = if n == 1 { String::new() } else { format!("{n}.") };
    PathBuf::from(format!("{}.last1-panel.{number}bak", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn stray_bytes_come_back_as_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprland.conf");
        assert_eq!(read(&path).unwrap(), "", "no file yet");

        // Latin-1 accent, and a Nerd Font icon from the usual private zone
        let original = b"# r\xe9glages \xef\x80\x80 \xf3\xb0\x80\x80\nbind = SUPER, Q, killactive\n";
        fs::write(&path, original).unwrap();
        let text = read(&path).unwrap();
        assert!(text.ends_with("killactive\n") && text.contains('\u{f000}'));
        assert!(!write(&path, &text).unwrap(), "same content");
        assert!(write(&path, &(text + "source = a\n")).unwrap());
        assert_eq!(fs::read(&path).unwrap(), [&original[..], b"source = a\n"].concat());

        // unreadable: an error, never an empty text to write back
        fs::create_dir(dir.path().join("folder")).unwrap();
        assert!(read(&dir.path().join("folder")).is_err());
    }

    #[test]
    fn same_content_never_touches_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/last1-panel-mouse.lua");
        assert!(write(&path, "x\n").unwrap());
        let before = fs::metadata(&path).unwrap();
        assert!(!write(&path, "x\n").unwrap());
        let after = fs::metadata(&path).unwrap();
        assert_eq!((before.ino(), before.mtime_nsec()), (after.ino(), after.mtime_nsec()));
    }

    #[test]
    fn links_and_permissions_survive() {
        let dir = tempfile::tempdir().unwrap();
        let (real, link) = (dir.path().join("dotfiles.conf"), dir.path().join("hyprland.conf"));
        fs::write(&real, "a\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "b\n").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "b\n");
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "nothing left behind");
    }

    #[test]
    fn every_original_keeps_its_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hyprland.lua");
        assert_eq!(keep_copy(&path).unwrap(), None);
        fs::write(&path, "first").unwrap();
        assert_eq!(keep_copy(&path).unwrap().unwrap(), dir.path().join("hyprland.lua.last1-panel.bak"));
        assert_eq!(keep_copy(&path).unwrap().unwrap(), dir.path().join("hyprland.lua.last1-panel.bak"));
        fs::write(&path, "second").unwrap();
        assert_eq!(keep_copy(&path).unwrap().unwrap(), dir.path().join("hyprland.lua.last1-panel.2.bak"));
        assert_eq!(fs::read_to_string(dir.path().join("hyprland.lua.last1-panel.bak")).unwrap(), "first");
    }
}
