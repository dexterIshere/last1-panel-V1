//! Pictures already on this PC, for the window: a game's cover and its wide art from
//! Steam's own cache, a frame of a saved clip. Read only: nothing is written,
//! nothing is downloaded, and nothing found is not an error (the tile draws its own).

use last1_panel_core::clips;
use last1_panel_core::exec::{which, without_appimage_env};
use last1_panel_core::games::steam;
use last1_panel_core::paths::home_dir;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Steam's covers weigh a few hundred KB. Past this, it's something else.
const MAX: u64 = 4 * 1024 * 1024;
/// A frame takes a fraction of a second: past this, the video is broken.
const PATIENCE: Duration = Duration::from_secs(8);

/// Cover of a Steam game, as a `data:` URL.
#[tauri::command]
pub async fn game_cover(app_id: u32) -> Option<String> {
    read(move || cover(&steam::find_root(&home_dir())?, app_id)).await
}

/// Wide art of a Steam game, as a `data:` URL. No game given: the last one played that
/// has some.
#[tauri::command]
pub async fn game_scene(app_id: Option<u32>) -> Option<String> {
    read(move || {
        let steam = steam::find_root(&home_dir())?;
        match app_id {
            Some(app_id) => scene(&steam, app_id),
            None => steam::recently_played(&steam).iter().find_map(|game| scene(&steam, game.app_id)),
        }
    })
    .await
}

/// A frame of a video of the clips folder, as a `data:` URL.
#[tauri::command]
pub async fn clip_picture(path: String) -> Option<String> {
    read(move || frame(&which("ffmpeg")?, &clips::dir(&home_dir()), Path::new(&path))).await
}

/// Off the window thread.
async fn read(work: impl FnOnce() -> Option<String> + Send + 'static) -> Option<String> {
    tauri::async_runtime::spawn_blocking(work).await.ok().flatten()
}

fn cover(steam: &Path, app_id: u32) -> Option<String> {
    kept(steam, app_id, &["library_600x900.jpg", "library_capsule.jpg"])
}

fn scene(steam: &Path, app_id: u32) -> Option<String> {
    kept(steam, app_id, &["library_hero.jpg"])
}

/// Steam keeps them in `librarycache/<app>/`, sometimes one folder deeper (named after
/// the picture's hash), and in `librarycache/<app>_…` for older versions.
fn kept(steam: &Path, app_id: u32, names: &[&str]) -> Option<String> {
    let cache = steam.join("appcache/librarycache");
    let folder = cache.join(app_id.to_string());

    let mut deeper: Vec<PathBuf> = fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.is_dir())
        .collect();
    // the publisher changed the picture: the latest one
    deeper.sort_by_key(|path| std::cmp::Reverse(path.metadata().and_then(|meta| meta.modified()).ok()));

    std::iter::once(folder)
        .chain(deeper)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .chain(names.iter().map(|name| cache.join(format!("{app_id}_{name}"))))
        .find_map(|file| picture(&file))
}

fn picture(file: &Path) -> Option<String> {
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() <= MAX).then(|| fs::read(file).ok()).flatten().and_then(|bytes| data_url(&bytes))
}

fn frame(ffmpeg: &Path, folder: &Path, video: &Path) -> Option<String> {
    // resolved first: `..` or a link can't lead out of the folder
    let video = clips::inside(folder, video).filter(|path| path.is_file())?;
    // one second in, the picture is there; a shorter video has nothing at that point
    ["1", "0"].iter().find_map(|second| data_url(&grab(ffmpeg, second, &video)?))
}

/// One small JPEG on ffmpeg's output, at the lowest priority. `file` alone as a
/// protocol: a video can't send ffmpeg to the network.
fn grab(ffmpeg: &Path, second: &str, video: &Path) -> Option<Vec<u8>> {
    let mut command = Command::new("nice");
    command
        .args(["-n", "19"])
        .arg(ffmpeg)
        .args(["-nostdin", "-v", "error", "-threads", "1", "-protocol_whitelist", "file", "-ss", second, "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-an", "-vf", "scale=480:-2", "-c:v", "mjpeg", "-q:v", "4", "-f", "image2pipe"])
        .args(["-protocol_whitelist", "pipe", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    without_appimage_env(&mut command);
    let mut child = command.spawn().ok()?;

    let output = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        output.take(MAX).read_to_end(&mut bytes).ok().map(|_| bytes)
    });
    let started = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let bytes = reader.join().ok().flatten()?;
    (done && !bytes.is_empty()).then_some(bytes)
}

/// Only what is a picture: its first bytes say so, not its name.
fn data_url(bytes: &[u8]) -> Option<String> {
    let kind = match bytes {
        [0xFF, 0xD8, 0xFF, ..] => "jpeg",
        [0x89, b'P', b'N', b'G', ..] => "png",
        _ => return None,
    };
    Some(format!("data:image/{kind};base64,{}", base64(bytes)))
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let three = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let bits = u32::from_be_bytes([0, three[0], three[1], three[2]]);
        for place in 0..4 {
            let letter = LETTERS[(bits >> (18 - 6 * place)) as usize & 63] as char;
            text.push(if place <= chunk.len() { letter } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1];
    const URL: &str = "data:image/jpeg;base64,/9j/4AE=";

    fn write(file: &Path, bytes: &[u8]) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }

    #[test]
    fn base64_is_the_usual_one() {
        for (bytes, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(bytes.as_bytes()), text);
        }
        assert_eq!(base64(&[0xFB, 0xFF, 0xFE]), "+//+");
    }

    #[test]
    fn the_cover_is_found_wherever_steam_keeps_it() {
        for place in [
            "appcache/librarycache/570/library_600x900.jpg",
            "appcache/librarycache/570/0a1b2c/library_600x900.jpg",
            "appcache/librarycache/570/0a1b2c/library_capsule.jpg",
            "appcache/librarycache/570_library_600x900.jpg",
        ] {
            let steam = tempfile::tempdir().unwrap();
            write(&steam.path().join(place), JPEG);
            assert_eq!(cover(steam.path(), 570).as_deref(), Some(URL), "{place}");
            assert_eq!(cover(steam.path(), 57), None);
        }
    }

    #[test]
    fn the_wide_art_is_not_the_cover() {
        for place in ["570/library_hero.jpg", "570/0a1b2c/library_hero.jpg", "570_library_hero.jpg"] {
            let steam = tempfile::tempdir().unwrap();
            write(&steam.path().join("appcache/librarycache").join(place), JPEG);
            assert_eq!(scene(steam.path(), 570).as_deref(), Some(URL), "{place}");
            assert_eq!(cover(steam.path(), 570), None, "{place}");
        }
    }

    #[test]
    fn what_is_not_a_picture_is_not_sent() {
        let steam = tempfile::tempdir().unwrap();
        let file = steam.path().join("appcache/librarycache/570/library_600x900.jpg");
        write(&file, b"<html>");
        assert_eq!(cover(steam.path(), 570), None);
        write(&file, &[JPEG, &vec![0; MAX as usize]].concat());
        assert_eq!(cover(steam.path(), 570), None);
    }

    /// Stands for ffmpeg: gives a picture only from `second`.
    fn tool(dir: &Path, second: &str) -> PathBuf {
        let path = dir.join("ffmpeg");
        let script =
            format!("#!/bin/sh\ncase \"$*\" in *'-ss {second} '*) printf '\\377\\330\\377\\340\\001';; esac\n");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn a_frame_comes_from_the_clips_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        let (clips, ffmpeg) = (dir.path().join("clips"), tool(dir.path(), "1"));
        write(&clips.join("a.mp4"), b"video");
        write(&dir.path().join("private.mp4"), b"video");
        assert_eq!(frame(&ffmpeg, &clips, &clips.join("a.mp4")).as_deref(), Some(URL));
        assert_eq!(frame(&ffmpeg, &clips, &clips.join("../private.mp4")), None);
        assert_eq!(frame(&ffmpeg, &clips, &dir.path().join("private.mp4")), None);
        assert_eq!(frame(&ffmpeg, &clips, &clips), None);
        assert_eq!(frame(&ffmpeg, &clips, &clips.join("gone.mp4")), None);
    }

    #[test]
    fn a_video_under_a_second_still_has_its_frame() {
        let dir = tempfile::tempdir().unwrap();
        let (clips, ffmpeg) = (dir.path().join("clips"), tool(dir.path(), "0"));
        write(&clips.join("short.mp4"), b"video");
        assert_eq!(frame(&ffmpeg, &clips, &clips.join("short.mp4")).as_deref(), Some(URL));
    }
}
