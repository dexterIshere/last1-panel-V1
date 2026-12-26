//! Updates for the AppImage install (`~/.local/bin/last1-panel`), same idea as
//! go-to-linux does for the package. The session service (`last1-panel-cli watch`)
//! hears about a release as soon as it's out (long poll on last1.fun,
//! wait_for_release). A critical one installs by itself, outside games; the others when
//! the user clicks (notification or the window's update button), unless go-to-linux is
//! there: it installs them by itself.
//!
//! Public manifest from last1.fun, signed (Ed25519, same key as go-to-linux).
//! Only a newer version gets in: download the AppImage, check size and hash,
//! then swap it in one go.
//!
//! Arch package from go-to-linux: same manifest, compared to the package version,
//! installed by go-to-linux (`update.sh --last1-panel`, no password for the active
//! session). Package without go-to-linux: pacman.

use crate::error::{CoreError, CoreResult};
use crate::exec::{Exec, SystemExec};
use crate::i18n::{colon, t};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SITE: &str = "https://last1.fun";
const PRODUCT: &str = "last1-panel";
/// last1.fun public key (linux/last1-public-key in the go-to-linux repo).
const PUBLIC_KEY: &str = "LDh9ERH5mg2iTfgydusH9g8mi662SPRDGJRg9aVgl0s=";
/// Release key (linux/last1-release-key in the go-to-linux repo), separate
/// from the site's license key. Its private half only lives on last1.fun, in
/// a file of its own: the site signs a release only for a publish token
/// limited to Last1 Panel, a version newer than the live one and files it
/// received in full.
const RELEASE_KEY: &str = "ZZkzqdmqdOkG38RW2CobPm8d1HodMUlBUa8bqKl2vRA=";

/// Release version of this build ("0.1.0.r42"), set by the AppImage CI.
/// Missing (local build, Arch package) means no update offered.
pub const RELEASE: Option<&str> = option_env!("LAST1_PANEL_RELEASE");

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Download {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub appimage: Download,
    /// Last version flagged critical by last1.fun (`criticalSince`, signed with
    /// the rest). Anything older gets replaced without waiting for a click.
    pub critical_since: Option<String>,
}

impl Release {
    /// `current` is missing a critical fix.
    pub fn critical_for(&self, current: &str) -> bool {
        self.critical_since.as_deref().is_some_and(|critical| newer(critical, current))
    }
}

#[derive(Deserialize)]
struct Manifest {
    typ: String,
    prd: String,
    rel: String,
    exp: i64,
    #[serde(default)]
    downloads: Vec<Download>,
    #[serde(default, rename = "criticalSince")]
    critical_since: Option<String>,
    /// The publisher's statement, signed with the release key.
    #[serde(default)]
    release: Option<String>,
}

/// What the publisher signed: every file of a release and its hash.
#[derive(Deserialize)]
struct ReleaseStatement {
    typ: String,
    v: u32,
    prd: String,
    rel: String,
    files: Vec<ReleaseFile>,
}

#[derive(Deserialize)]
struct ReleaseFile {
    name: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Response {
    manifest: String,
}

fn refused(fr: &str, en: &str) -> CoreError {
    CoreError::message(t(&format!("Liste de last1.fun refusée : {fr}"), &format!("last1.fun list refused: {en}")))
}

/// Does the built-in updater apply to this install?
pub fn enabled() -> bool {
    RELEASE.is_some() && !Path::new(crate::paths::SYSTEM_APP).exists() && crate::paths::user_appimage().is_file()
}

/// go-to-linux updater, used for Last1 Panel alone (`--last1-panel`).
pub const GTL_UPDATE: &str = "/usr/local/lib/gtl/update.sh";

/// Are we running from the package (/usr/bin)?
pub fn is_package() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.starts_with("/usr/bin"))
}

/// PC with go-to-linux: it updates the package, else the AppImage, by itself.
pub fn go_to_linux_here() -> bool {
    Path::new("/var/lib/gtl").is_dir() && Path::new(GTL_UPDATE).exists()
}

/// Package installed by go-to-linux, which knows how to update it.
pub fn by_go_to_linux() -> bool {
    is_package() && go_to_linux_here()
}

/// Installed version: the package one ("0.1.0.r52-1" -> "0.1.0.r52"), else the
/// AppImage one (set by its CI).
pub fn installed_version(exec: &dyn Exec) -> Option<String> {
    if !is_package() {
        return RELEASE.map(str::to_string);
    }

    // "/usr/bin/last1-panel is owned by last1-panel-bin 0.1.0.r52-1"
    let output = exec.run("pacman", &["-Qo".into(), crate::paths::SYSTEM_APP.into()]).ok().filter(|o| o.success())?;
    package_version(output.stdout.split_whitespace().last()?)
}

/// Package version minus epoch and pkgrel.
fn package_version(version: &str) -> Option<String> {
    let version = version.rsplit_once('-').map_or(version, |(v, _)| v);
    let version = version.split_once(':').map_or(version, |(_, v)| v);
    (!version.is_empty()).then(|| version.to_string())
}

/// Let go-to-linux update us. It answers "updated X", "installed X", "up-to-date",
/// "unpublished" or "absent". Empty means an older go-to-linux updated everything
/// (itself, Last1 Panel, the system).
pub fn update_by_go_to_linux(exec: &dyn Exec) -> CoreResult<()> {
    let output = exec.run("pkexec", &[GTL_UPDATE.into(), "--last1-panel".into()])?;

    if output.status == 126 || output.status == 127 {
        return Err(CoreError::message(t(
            "Mise à jour refusée : rien n'a changé.",
            "Update refused: nothing changed.",
        )));
    }

    let answer = output.stdout.lines().last().unwrap_or_default().trim();
    if !output.success() || answer == "unpublished" || answer == "absent" {
        return Err(CoreError::message(t(
            "go-to-linux n'a pas pu mettre Last1 Panel à jour (Internet ?). Le détail est dans /var/log/gtl-update.log.",
            "go-to-linux could not update Last1 Panel (Internet?). Details are in /var/log/gtl-update.log.",
        )));
    }
    Ok(())
}

/// Unix time in seconds (manifest expiry).
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Installs `release`. Downloads the AppImage (unless it's already there from an
/// interrupted install), then runs it with `--integrate` so it drops the cli and
/// nvibrant itself, no window. Runs extracted, so no FUSE needed.
pub fn install(release: &Release) -> CoreResult<()> {
    let appimage = crate::paths::user_appimage();
    if sha256(&appimage).ok().as_deref() != Some(release.appimage.sha256.as_str()) {
        let exec = SystemExec { timeout: Duration::from_secs(3700), ..SystemExec::default() };
        download(&exec, release, &appimage)?;
    }

    integrate(&appimage, &crate::paths::cache_dir().join("extraction"))
}

/// Runs `appimage --integrate`, unpacked in `folder` (the AppImage runtime unpacks under
/// TMPDIR) rather than in the /tmp every account shares. `folder` is made new, for this
/// account only: nothing runs without it. The runtime can leave everything in there, so it
/// goes afterwards.
fn integrate(appimage: &Path, folder: &Path) -> CoreResult<()> {
    let failed = |detail: String| {
        CoreError::message(t(
            &format!("la nouvelle version ne s'est pas installée{detail}"),
            &format!("the new version did not install{detail}"),
        ))
    };
    let unusable = |error: std::io::Error| failed(format!(" ({}{}{error})", folder.display(), colon()));

    let parent = folder.parent().unwrap_or(folder);
    fs::create_dir_all(parent).map_err(unusable)?;
    // the window and the session service take turns
    let turn = fs::File::open(parent).map_err(unusable)?;
    let _ = turn.lock();

    // left by an install that was cut short
    let _ = fs::remove_dir_all(folder);
    fs::DirBuilder::new().mode(0o700).create(folder).map_err(unusable)?;

    let mut command = Command::new(appimage);
    command.arg("--integrate").stdin(Stdio::null());
    crate::exec::without_appimage_env(&mut command);
    let status = command.env("APPIMAGE_EXTRACT_AND_RUN", "1").env("TMPDIR", folder).status();
    let _ = fs::remove_dir_all(folder);
    if status?.success() { Ok(()) } else { Err(failed(String::new())) }
}

/// Payload of a "payload.signature" token (base64url) signed by `key`
/// (32 bytes, base64).
pub fn verify(token: &str, key: &str) -> CoreResult<Vec<u8>> {
    let (payload, signature) = token.split_once('.').ok_or_else(|| refused("format", "format"))?;
    let payload = URL_SAFE_NO_PAD.decode(payload).map_err(|_| refused("format", "format"))?;
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| refused("format", "format"))?;
    let signature = Signature::from_slice(&signature).map_err(|_| refused("signature", "signature"))?;
    let key: [u8; 32] =
        STANDARD.decode(key).ok().and_then(|bytes| bytes.try_into().ok()).ok_or_else(|| refused("clé", "key"))?;
    let key = VerifyingKey::from_bytes(&key).map_err(|_| refused("clé", "key"))?;
    key.verify_strict(&payload, &signature).map_err(|_| refused("signature", "signature"))?;
    Ok(payload)
}

/// Release version + its AppImage, from a verified payload. The AppImage must
/// also be in the publisher's statement signed with `release_key`.
pub fn parse_release(payload: &[u8], now: i64, release_key: &str) -> CoreResult<Release> {
    let manifest: Manifest = serde_json::from_slice(payload).map_err(|_| refused("contenu", "content"))?;
    if manifest.typ != "manifest" || manifest.prd != PRODUCT {
        return Err(refused("pas celle de Last1 Panel", "not Last1 Panel's"));
    }

    if manifest.exp <= now {
        return Err(refused("expirée (heure du PC ?)", "expired (PC clock?)"));
    }

    let appimage = manifest
        .downloads
        .into_iter()
        .find(|d| d.name.ends_with(".AppImage") && !d.name.contains('/') && d.sha256.len() == 64)
        .ok_or_else(|| refused("AppImage absente", "no AppImage"))?;
    let token = manifest
        .release
        .as_deref()
        .ok_or_else(|| refused("signature de l'éditeur absente", "publisher's signature missing"))?;
    let statement: ReleaseStatement = serde_json::from_slice(&verify(token, release_key)?)
        .map_err(|_| refused("signature de l'éditeur", "publisher's signature"))?;
    let signed = statement.typ == "release"
        && statement.v == 1
        && statement.prd == PRODUCT
        && statement.rel == manifest.rel
        && statement.files.iter().any(|f| f.name == appimage.name && f.sha256 == appimage.sha256);
    if !signed {
        return Err(refused("signature de l'éditeur", "publisher's signature"));
    }
    Ok(Release { version: manifest.rel, appimage, critical_since: manifest.critical_since })
}

/// Is `candidate` newer than `current`? Versions look like "0.1.0.r42": numbers
/// compare as numbers, letters as text.
pub fn newer(candidate: &str, current: &str) -> bool {
    fn parts(version: &str) -> Vec<Result<u64, String>> {
        let mut parts = Vec::new();
        let mut chars = version.chars().peekable();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() {
                let mut digits = String::new();
                while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                    digits.push(d);
                    chars.next();
                }
                parts.push(Ok(digits.parse().unwrap_or(u64::MAX)));
            } else if c.is_ascii_alphabetic() {
                let mut letters = String::new();
                while let Some(&l) = chars.peek().filter(|l| l.is_ascii_alphabetic()) {
                    letters.push(l);
                    chars.next();
                }
                parts.push(Err(letters));
            } else {
                chars.next();
            }
        }
        parts
    }

    let (a, b) = (parts(candidate), parts(current));
    for (x, y) in a.iter().zip(&b) {
        let order = match (x, y) {
            (Ok(x), Ok(y)) => x.cmp(y),
            (Err(x), Err(y)) => x.cmp(y),
            // numbers beat letters (1.0.1 > 1.0.rc)
            (Ok(_), Err(_)) => Ordering::Greater,
            (Err(_), Ok(_)) => Ordering::Less,
        };
        if order != Ordering::Equal {
            return order == Ordering::Greater;
        }
    }

    a.len() > b.len()
}

/// The online release, if it's newer than what's installed.
pub fn check(exec: &dyn Exec, now: i64) -> CoreResult<Option<Release>> {
    let Some(current) = installed_version(exec) else { return Ok(None) };
    let current = current.as_str();

    let output = exec.run_ok(
        "curl",
        &["-fsS", "--proto", "=https", "--max-time", "60", &format!("{SITE}/api/public/{PRODUCT}/manifest")]
            .map(String::from),
    )?;

    let response: Response = serde_json::from_str(&output.stdout).map_err(|_| refused("réponse", "answer"))?;
    let release = parse_release(&verify(&response.manifest, PUBLIC_KEY)?, now, RELEASE_KEY)?;
    Ok(newer(&release.version, current).then_some(release))
}

/// How the release stream ended.
#[derive(Debug, PartialEq, Eq)]
pub enum StreamEnd {
    /// Connection closed (network, server restart): reconnect.
    Closed,
    /// last1.fun doesn't have it (old server): fall back to long polling.
    Unavailable,
}

/// last1.fun release stream: one connection kept open. The server pushes the
/// current version on connect, then on every release (`data: {"versions":{...}}`),
/// plus a ping every 50s (`: ping`). No polling, nothing respawned, curl just sits
/// on the socket. Nothing at all for 3 min, pings included: the connection died
/// silently, so we drop it. `on_version` runs for each version received.
pub fn stream_releases(on_version: &mut dyn FnMut(String)) -> StreamEnd {
    stream_from(&format!("{SITE}/api/public/releases/stream?{PRODUCT}"), "=https", Duration::from_secs(180), on_version)
}

fn stream_from(url: &str, proto: &str, silence: Duration, on_version: &mut dyn FnMut(String)) -> StreamEnd {
    // no --speed-limit, pings (a few bytes a minute) would fall under any minimum rate
    let mut command = Command::new("curl");
    command
        .args(["-fsSN", "--proto", proto, "--keepalive-time", "60", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::exec::without_appimage_env(&mut command);
    let Ok(mut child) = command.spawn() else { return StreamEnd::Unavailable };

    // read lines on another thread so we can time the silence here
    let (send, lines) = std::sync::mpsc::channel();
    let reader = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        })
    });

    let mut answered = false;
    loop {
        match lines.recv_timeout(silence) {
            Ok(line) => {
                if let Some(version) = stream_version(&line) {
                    answered = true;
                    on_version(version);
                } else if line.starts_with(':') {
                    answered = true;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let status = child.wait();
    if let Some(reader) = reader {
        let _ = reader.join();
    }

    // 22 = HTTP error (404: no stream on this server)
    match status {
        Ok(status) if status.code() == Some(22) && !answered => StreamEnd::Unavailable,
        _ => StreamEnd::Closed,
    }
}

/// Our version from a stream line (`data: {"versions":...}`).
fn stream_version(line: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line.strip_prefix("data:")?.trim()).ok()?;
    value["versions"][PRODUCT].as_str().map(str::to_string)
}

/// Waits for a version other than `seen` (last one we saw online, empty at first).
/// last1.fun answers right away if there's one, else as soon as it's published
/// (long poll, 80s max). Some: the online version. None: nothing new, ask again
/// right away. Error (429 too many waiters, no internet): ask again in a minute.
pub fn wait_for_release(exec: &dyn Exec, seen: &str) -> CoreResult<Option<String>> {
    let url = format!("{SITE}/api/public/releases/wait?{PRODUCT}={seen}");
    let output = exec.run(
        "curl",
        &["-sS", "--proto", "=https", "--max-time", "100", "-w", "\n%{http_code}", &url].map(String::from),
    )?;

    let (body, status) = output.stdout.trim_end().rsplit_once('\n').unwrap_or(("", output.stdout.trim()));
    match status.trim() {
        "204" => Ok(None),
        "200" => {
            let value: serde_json::Value = serde_json::from_str(body).map_err(|_| refused("réponse", "answer"))?;
            value["versions"][PRODUCT]
                .as_str()
                .map(|version| Some(version.to_string()))
                .ok_or_else(|| refused("réponse", "answer"))
        }
        other => Err(CoreError::message(format!("last1.fun{}{other}", colon()))),
    }
}

/// Downloads `release`'s AppImage and swaps `target` in one go. Nothing gets
/// replaced if size or hash is off.
pub fn download(exec: &dyn Exec, release: &Release, target: &Path) -> CoreResult<()> {
    // go-to-linux downloads to `.download`: never both in one file
    let temporary = target.with_extension("update");

    // ask=1 means the user clicked. last1.fun stopped serving the AppImage to old
    // versions that installed it without asking
    let url = format!("{SITE}/api/public/{PRODUCT}/files/{}?ask=1", release.appimage.name);
    let fetched = exec
        .run_ok(
            "curl",
            &["-fsS", "--proto", "=https", "--max-time", "3600", "-o", &temporary.to_string_lossy(), &url]
                .map(String::from),
        )
        .map_err(|error| {
            CoreError::message(format!(
                "{} ({error})",
                t(
                    "Téléchargement de la mise à jour impossible. Si ça continue, retéléchargez Last1 Panel sur last1.fun/last1-panel et ouvrez-le une fois",
                    "The update could not be downloaded. If this keeps happening, download Last1 Panel again from last1.fun/last1-panel and open it once",
                )
            ))
        });

    let result = fetched.and_then(|_| install_download(&temporary, target, &release.appimage));
    let _ = fs::remove_file(&temporary);
    result
}

/// Checks the downloaded file, makes it executable, then moves it over `target`.
pub fn install_download(temporary: &Path, target: &Path, expected: &Download) -> CoreResult<()> {
    let size = fs::metadata(temporary)?.len();
    if size != expected.size || sha256(temporary)? != expected.sha256 {
        return Err(CoreError::message(t(
            "AppImage téléchargée différente de celle publiée : pas installée.",
            "Downloaded AppImage differs from the published one: not installed.",
        )));
    }

    fs::set_permissions(temporary, fs::Permissions::from_mode(0o755))?;
    fs::rename(temporary, target)?;
    Ok(())
}

/// SHA-256 of a file, hex.
pub fn sha256(path: &Path) -> CoreResult<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];

    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn sign(key: &SigningKey, payload: &str) -> String {
        let signature = key.sign(payload.as_bytes());
        format!("{}.{}", URL_SAFE_NO_PAD.encode(payload), URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    fn publisher() -> SigningKey {
        SigningKey::from_bytes(&[9; 32])
    }

    fn publisher_key() -> String {
        STANDARD.encode(publisher().verifying_key().to_bytes())
    }

    fn statement(product: &str, rel: &str, sha: &str) -> String {
        sign(
            &publisher(),
            &format!(
                r#"{{"typ":"release","v":1,"prd":"{product}","rel":"{rel}","files":[{{"name":"Last1Panel_0.1.0.r12_amd64.AppImage","sha256":"{sha}"}},{{"name":"last1-panel-0.1.0.r12-1-x86_64.pkg.tar.zst","sha256":"{}"}}]}}"#,
                "b".repeat(64)
            ),
        )
    }

    fn manifest_with(product: &str, exp: i64, release: Option<&str>) -> String {
        let release = release.map(|token| format!(r#","release":"{token}""#)).unwrap_or_default();
        format!(
            r#"{{"typ":"manifest","v":1,"prd":"{product}","rel":"0.1.0.r12","mid":"","iat":1,"exp":{exp},"files":[],"downloads":[{{"name":"Last1Panel_0.1.0.r12_amd64.AppImage","size":11,"sha256":"{}"}},{{"name":"last1-panel-0.1.0.r12-1-x86_64.pkg.tar.zst","size":5,"sha256":"{}"}}]{release}}}"#,
            "a".repeat(64),
            "b".repeat(64)
        )
    }

    fn manifest(product: &str, exp: i64) -> String {
        manifest_with(product, exp, Some(&statement(product, "0.1.0.r12", &"a".repeat(64))))
    }

    #[test]
    fn server_tokens_are_verified() {
        // token signed by the Go server (same vector as go-to-linux's tests)
        let key = "7y8ObZhLppBDpF+ONDpTyYKSyhUfmEbdRN3SXEsZJ1o=";
        let proof = "eyJ0eXAiOiJhY2Nlc3MiLCJ2IjoxLCJwcmQiOiJnby10by1saW51eCIsInVpZCI6NywiaWF0IjoxODAwMDAwMDAwLCJleHAiOjE4MDA2MDQ4MDB9.h8_Gokv2Hhs2KT-FFspsDXLSoDUmP3bfQcMkDhf_pSaF6nAwF0LQlBDntUGdtTkqznouJMpL1nJVBt6_SNMbDA";
        let payload = verify(proof, key).unwrap();
        assert!(String::from_utf8(payload).unwrap().contains(r#""prd":"go-to-linux""#));
        // tampered payload, wrong key, cut signature: refused
        let forged =
            format!("{}.{}", URL_SAFE_NO_PAD.encode(br#"{"typ":"manifest"}"#), proof.split_once('.').unwrap().1);
        assert!(verify(&forged, key).is_err());
        assert!(verify(proof, PUBLIC_KEY).is_err());
        assert!(verify(&proof[..proof.len() - 6], key).is_err());
        assert!(verify("not a token", key).is_err());
    }

    #[test]
    fn release_comes_from_a_signed_current_list() {
        let signing = SigningKey::from_bytes(&[7; 32]);
        let key = STANDARD.encode(signing.verifying_key().to_bytes());
        let payload = verify(&sign(&signing, &manifest("last1-panel", 2000)), &key).unwrap();
        let release = parse_release(&payload, 1000, &publisher_key()).unwrap();
        assert_eq!(release.version, "0.1.0.r12");
        assert_eq!(release.appimage.name, "Last1Panel_0.1.0.r12_amd64.AppImage");
        // expired, or another product's manifest: refused
        assert!(parse_release(&payload, 2000, &publisher_key()).is_err());
        let other = verify(&sign(&signing, &manifest("soundfence", 2000)), &key).unwrap();
        assert!(parse_release(&other, 1000, &publisher_key()).is_err());
    }

    #[test]
    fn the_site_alone_cannot_hand_out_an_appimage() {
        let site = SigningKey::from_bytes(&[7; 32]);
        let site_key = STANDARD.encode(site.verifying_key().to_bytes());
        let parse = |manifest: String| {
            parse_release(&verify(&sign(&site, &manifest), &site_key).unwrap(), 1000, &publisher_key())
        };
        // no publisher statement
        assert!(parse(manifest_with("last1-panel", 2000, None)).is_err());
        // statement signed by the site's key, not the release key
        let by_site = sign(
            &site,
            &format!(
                r#"{{"typ":"release","v":1,"prd":"last1-panel","rel":"0.1.0.r12","files":[{{"name":"Last1Panel_0.1.0.r12_amd64.AppImage","sha256":"{}"}}]}}"#,
                "a".repeat(64)
            ),
        );
        assert!(parse(manifest_with("last1-panel", 2000, Some(&by_site))).is_err());
        // another hash, another version, another product
        let tampered = statement("last1-panel", "0.1.0.r12", &"c".repeat(64));
        assert!(parse(manifest_with("last1-panel", 2000, Some(&tampered))).is_err());
        let older = statement("last1-panel", "0.1.0.r11", &"a".repeat(64));
        assert!(parse(manifest_with("last1-panel", 2000, Some(&older))).is_err());
        let product = statement("go-to-linux", "0.1.0.r12", &"a".repeat(64));
        assert!(parse(manifest_with("last1-panel", 2000, Some(&product))).is_err());
        // the real one
        assert!(parse(manifest("last1-panel", 2000)).is_ok());
    }

    #[test]
    fn only_newer_versions_are_installed() {
        assert!(newer("0.1.0.r10", "0.1.0.r9"));
        assert!(newer("0.2.0.r1", "0.1.0.r50"));
        assert!(newer("0.1.0.r9", "0.1.0"));
        assert!(!newer("0.1.0.r9", "0.1.0.r9"));
        assert!(!newer("0.1.0.r8", "0.1.0.r9"));
        assert!(!newer("0.1.0", "0.1.0.r9"));
    }

    #[test]
    fn refused_download_says_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("last1-panel");
        fs::write(&target, b"old").unwrap();
        let name = "Last1Panel_0.1.0.r30_amd64.AppImage";
        let temporary = target.with_extension("update").to_string_lossy().into_owned();
        let url = format!("{SITE}/api/public/{PRODUCT}/files/{name}?ask=1");
        let refused = crate::exec::Output {
            status: 22,
            stdout: String::new(),
            stderr: "curl: (22) The requested URL returned error: 404".into(),
        };
        let exec = crate::exec::FakeExec::new().on_args(
            "curl",
            &["-fsS", "--proto", "=https", "--max-time", "3600", "-o", &temporary, &url],
            refused,
        );
        let release = Release {
            version: "0.1.0.r30".into(),
            appimage: Download { name: name.into(), size: 1, sha256: "0".repeat(64) },
            critical_since: None,
        };
        let error = download(&exec, &release, &target).unwrap_err().to_string();
        assert!(error.contains("last1.fun/last1-panel") && error.contains("404"), "{error}");
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn downloads_are_checked_before_replacing() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("last1-panel");
        fs::write(&target, b"old").unwrap();
        let temporary = dir.path().join("last1-panel.download");
        fs::write(&temporary, b"appimage v2").unwrap();
        let good = Download {
            name: "Last1Panel_0.1.0.r12_amd64.AppImage".into(),
            size: 11,
            sha256: sha256(&temporary).unwrap(),
        };

        let wrong = Download { sha256: "0".repeat(64), ..good.clone() };
        assert!(install_download(&temporary, &target, &wrong).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        let short = Download { size: 10, ..good.clone() };
        assert!(install_download(&temporary, &target, &short).is_err());

        install_download(&temporary, &target, &good).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"appimage v2");
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(!temporary.exists());
    }

    /// The AppImage unpacks in a new folder only this account can open, never in the
    /// shared /tmp, and nothing is left of it.
    #[test]
    fn the_appimage_unpacks_in_a_folder_of_our_own() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("cache/last1-panel/extraction");
        // stand-in for the AppImage runtime: notes where it would unpack, then unpacks
        let appimage = dir.path().join("last1-panel");
        let notes = dir.path().join("notes");
        fs::write(
            &appimage,
            format!(
                "#!/bin/sh\necho \"$1 $APPIMAGE_EXTRACT_AND_RUN $TMPDIR $(stat -c %a \"$TMPDIR\") [$(ls -A \"$TMPDIR\")]\" >> {}\n\
                 mkdir \"$TMPDIR/appimage_extracted_1\"\necho app > \"$TMPDIR/appimage_extracted_1/AppRun\"\nexit $(cat {})\n",
                notes.display(),
                dir.path().join("code").display()
            ),
        )
        .unwrap();
        fs::set_permissions(&appimage, fs::Permissions::from_mode(0o755)).unwrap();
        let expected = format!("--integrate 1 {} 700 []\n", folder.display());

        // first time, then with what an install cut short left behind, open to everyone
        fs::write(dir.path().join("code"), "0").unwrap();
        for _ in 0..2 {
            integrate(&appimage, &folder).unwrap();
            assert_eq!(fs::read_to_string(&notes).unwrap(), expected);
            assert!(!folder.exists(), "nothing left");
            fs::remove_file(&notes).unwrap();
            fs::create_dir_all(folder.join("appimage_extracted_1")).unwrap();
            fs::write(folder.join("appimage_extracted_1/AppRun"), "other").unwrap();
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).unwrap();
        }

        // the install fails: said, and nothing left either
        fs::write(dir.path().join("code"), "1").unwrap();
        assert!(integrate(&appimage, &folder).is_err());
        assert_eq!(fs::read_to_string(&notes).unwrap(), expected);
        assert!(!folder.exists());
        fs::remove_file(&notes).unwrap();

        // a link in its place goes, not what it points to
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::write(elsewhere.join("kept"), "").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
        fs::write(dir.path().join("code"), "0").unwrap();
        integrate(&appimage, &folder).unwrap();
        assert_eq!(fs::read_to_string(&notes).unwrap(), expected);
        assert!(elsewhere.join("kept").exists());
        fs::remove_file(&notes).unwrap();

        // no folder of our own: nothing runs
        fs::write(&folder, "").unwrap();
        assert!(integrate(&appimage, &folder).is_err());
        assert!(!notes.exists());
    }

    #[test]
    fn package_version_without_epoch_or_release() {
        assert_eq!(package_version("0.1.0.r52-1").as_deref(), Some("0.1.0.r52"));
        assert_eq!(package_version("1:0.1.0.r52-3").as_deref(), Some("0.1.0.r52"));
        assert_eq!(package_version("-1"), None);
    }

    #[test]
    fn waits_for_a_new_release() {
        use crate::exec::{FakeExec, Output};
        let answer = |stdout: &str| {
            FakeExec::new().on_args(
                "curl",
                &[
                    "-sS",
                    "--proto",
                    "=https",
                    "--max-time",
                    "100",
                    "-w",
                    "\n%{http_code}",
                    "https://last1.fun/api/public/releases/wait?last1-panel=0.1.0.r58",
                ],
                Output { status: 0, stdout: stdout.into(), ..Default::default() },
            )
        };
        let published = answer("{\"versions\":{\"last1-panel\":\"0.1.0.r59\"}}\n200");
        assert_eq!(wait_for_release(&published, "0.1.0.r58").unwrap().as_deref(), Some("0.1.0.r59"));
        assert_eq!(wait_for_release(&answer("\n204"), "0.1.0.r58").unwrap(), None);
        assert!(wait_for_release(&answer("too many\n429"), "0.1.0.r58").is_err());
    }

    #[test]
    fn release_stream_is_read_as_it_comes() {
        use std::io::{BufRead, BufReader, Write};
        // local stream server: version on connect, a ping, a release, then close
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let mut stream = stream;
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n")
                .unwrap();
            for chunk in [
                "data: {\"versions\":{\"last1-panel\":\"0.1.0.r59\"}}\n\n",
                ": ping\n\n",
                "data: {\"versions\":{\"last1-panel\":\"0.1.0.r60\"}}\n\n",
            ] {
                stream.write_all(chunk.as_bytes()).unwrap();
                stream.flush().unwrap();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        let mut versions = Vec::new();
        let silence = std::time::Duration::from_secs(5);
        let end =
            stream_from(&format!("http://{address}/stream"), "=http", silence, &mut |version| versions.push(version));
        server.join().unwrap();
        assert_eq!(end, StreamEnd::Closed);
        assert_eq!(versions, ["0.1.0.r59", "0.1.0.r60"]);

        // no stream on this server (404): long poll instead
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut request);
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let end = stream_from(&format!("http://{address}/stream"), "=http", silence, &mut |_| {});
        server.join().unwrap();
        assert_eq!(end, StreamEnd::Unavailable);

        // slow pings (8 bytes now and then) keep it alive, then dead air: cut after the allowed silence
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut request);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n").unwrap();
            stream.write_all(b"data: {\"versions\":{\"last1-panel\":\"0.1.0.r61\"}}\n\n").unwrap();
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(700));
                stream.write_all(b": ping\n\n").unwrap();
            }
            // keep the connection open, say nothing
            std::thread::sleep(std::time::Duration::from_secs(4));
        });
        let started = std::time::Instant::now();
        let mut versions = Vec::new();
        let silence = std::time::Duration::from_secs(1);
        let end =
            stream_from(&format!("http://{address}/stream"), "=http", silence, &mut |version| versions.push(version));
        let lasted = started.elapsed();
        assert_eq!((end, versions.as_slice()), (StreamEnd::Closed, ["0.1.0.r61".to_string()].as_slice()));
        // pings (2.1s) kept it up, the silence cut it
        assert!(
            lasted >= std::time::Duration::from_millis(2900) && lasted < std::time::Duration::from_secs(4),
            "{lasted:?}"
        );
        server.join().unwrap();
    }

    #[test]
    fn critical_release_is_installed_without_asking() {
        let release = Release {
            version: "0.1.0.r130".into(),
            appimage: Download { name: "Last1Panel_0.1.0.r130_amd64.AppImage".into(), size: 1, sha256: "0".repeat(64) },
            critical_since: Some("0.1.0.r127".into()),
        };
        assert!(release.critical_for("0.1.0.r123"));
        assert!(!release.critical_for("0.1.0.r127"), "already fixed");
        assert!(!Release { critical_since: None, ..release }.critical_for("0.1.0.r1"));
    }
}
