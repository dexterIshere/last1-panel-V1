//! Before offering a system update, try it on this PC without installing anything.
//! The desktop packages that would change (Hyprland and its libs, Waybar...) get
//! downloaded from the system mirrors, signature checked with pacman's keys, and
//! unpacked in their own folder. Then the new Hyprland reads the player's current
//! config (`Hyprland --verify-config`, no screen opened).
//!
//! If it passes, the update can be offered. If it only passes once converted to Lua
//! (Hyprland 0.57 doesn't read `.conf` anymore), the conversion (hypr_convert.rs) is
//! tried too and the update gets offered with it. Otherwise it's held back with the
//! reason, which goes into the error reports so we can learn to handle it.
//!
//! Waybar: with Hyprland 0.57 its hyprland/* modules have to speak Lua (`hl.dsp...`).
//! Checked in the binary that would get installed, except on the Signal desktop where
//! go-to-linux swaps it itself (`gtl-waybar.hook`).

use crate::error::CoreError;
use crate::exec::Exec;
use crate::i18n::t;
use crate::system::packages;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Hyprland desktop packages: if any of them changes, we try the update.
pub const DESKTOP: [&str; 12] = [
    "hyprland",
    "aquamarine",
    "hyprutils",
    "hyprlang",
    "hyprgraphics",
    "hyprcursor",
    "hyprwire",
    "hyprland-qt-support",
    "hyprtoolkit",
    "xdg-desktop-portal-hyprland",
    "glaze",
    "waybar",
];

/// A pending update: `name old -> new` (checkupdates).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub name: String,
    pub from: String,
    pub to: String,
}

pub fn parse_pending(text: &str) -> Vec<Pending> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (name, from, arrow, to) = (words.next()?, words.next()?, words.next()?, words.next()?);
            (arrow == "->").then(|| Pending { name: name.into(), from: from.into(), to: to.into() })
        })
        .collect()
}

/// Why, in French then in English: the window may not speak the language of the service
/// that did the dry run.
pub type Reason = (String, String);

/// Reasons as one text, in the current language.
pub fn why(reasons: &[Reason]) -> String {
    reasons.iter().take(5).map(|(fr, en)| t(fr, en)).collect::<Vec<_>>().join(&t(" ; ", "; "))
}

/// What the dry run says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "verdict")]
pub enum Verdict {
    /// Nothing on the desktop changes, or it all passes as is.
    Ok,
    /// Passes once the config is converted to Lua.
    NeedsConversion,
    /// Held back, with why (for the player and the reports).
    Blocked { reasons: Vec<Reason> },
    /// Couldn't be tried this time (internet, mirror…), nothing says it would break: held
    /// back until the next try.
    Untried { reason: Reason },
}

/// Cached result: which update list it was for, and the verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub pending: Vec<Pending>,
    pub verdict: Verdict,
    /// Hyprland version tried, if there was one.
    pub hyprland: Option<String>,
}

impl Check {
    /// This update would break the desktop.
    pub fn holds_back(&self) -> bool {
        matches!(self.verdict, Verdict::Blocked { .. })
    }
}

/// The updates that touch the desktop.
pub fn desktop_changes(pending: &[Pending]) -> Vec<&Pending> {
    pending.iter().filter(|p| DESKTOP.contains(&p.name.as_str())).collect()
}

/// go-to-linux hook that puts a Lua-speaking Waybar on the Signal desktop after each
/// pacman transaction.
pub const GTL_WAYBAR_HOOK: &str = "/etc/pacman.d/hooks/gtl-waybar.hook";

/// Signal desktop, where go-to-linux swaps Waybar itself.
fn waybar_by_go_to_linux(by_gtl: bool) -> bool {
    by_gtl && Path::new(GTL_WAYBAR_HOOK).exists()
}

/// `hl.dsp` in Waybar's binary means its Hyprland modules speak Lua.
pub fn waybar_speaks_lua(binary: &[u8]) -> bool {
    binary.windows(6).any(|w| w == b"hl.dsp")
}

/// Waybar's config uses the Hyprland modules.
pub fn waybar_uses_hyprland(config_dir: &Path) -> bool {
    ["config", "config.jsonc", "config.json"]
        .iter()
        .any(|name| fs::read_to_string(config_dir.join(name)).is_ok_and(|text| text.contains("\"hyprland/")))
}

/// What a tool that failed says, in its own words: the reasons go in both languages.
fn said(error: CoreError) -> String {
    match error {
        CoreError::ToolFailed { detail, .. } if !detail.trim().is_empty() => detail.trim().replace('\n', " / "),
        CoreError::ToolFailed { program, .. } => program,
        CoreError::MissingTool(program) => format!("{program}: command not found"),
        error => error.to_string(),
    }
}

/// Work folder: downloaded and unpacked packages.
pub struct Sandbox {
    pub dir: PathBuf,
}

impl Sandbox {
    pub fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    /// Urls of the `names` packages in the FULL system update, from the `dbpath` lists
    /// (checkupdates' ones), installing nothing. Has to be the whole update, not just
    /// these packages: Arch refuses a partial update as soon as a new lib breaks an
    /// installed package (driver, kernel...), and `pacman -Sp hyprland` then failed
    /// with nothing out. Returns pacman's error if nothing comes out.
    pub fn urls(exec: &dyn Exec, dbpath: &Path, names: &[&str]) -> Result<Vec<String>, String> {
        let args: Vec<String> = vec![
            "-Sup".into(),
            "--noconfirm".into(),
            "--dbpath".into(),
            dbpath.to_string_lossy().into_owned(),
            "--print-format".into(),
            "%n %l".into(),
        ];

        let output = exec.run("pacman", &args).map_err(|e| e.to_string())?;
        let urls = parse_urls(&output.stdout, names);
        if urls.is_empty() {
            let detail: Vec<&str> = output.stderr.lines().map(str::trim).filter(|l| !l.is_empty()).take(5).collect();
            return Err(if detail.is_empty() { format!("code {}", output.status) } else { detail.join(" / ") });
        }
        Ok(urls)
    }

    /// Downloads, checks the signature (pacman's keys) and unpacks.
    /// Returns a readable error on the first package that fails.
    pub fn fetch(&self, exec: &dyn Exec, urls: &[String], keyring: &Path) -> Result<(), String> {
        let packages = self.dir.join("packages");
        fs::create_dir_all(&packages).map_err(|e| e.to_string())?;
        fs::create_dir_all(self.root()).map_err(|e| e.to_string())?;

        for url in urls {
            let name = url.rsplit('/').next().unwrap_or("paquet").to_string();
            let file = packages.join(&name);
            let sig = packages.join(format!("{name}.sig"));
            for (from, to) in [(url.clone(), &file), (format!("{url}.sig"), &sig)] {
                if let Some(local) = from.strip_prefix("file://") {
                    fs::copy(local, to).map_err(|e| format!("{local}: {e}"))?;
                } else {
                    exec.run_ok(
                        "curl",
                        &["-fsSL".into(), "--retry".into(), "3".into(), "-o".into(), to.to_string_lossy().into(), from],
                    )
                    .map_err(said)?;
                }
            }

            exec.run_ok(
                "gpgv",
                &[
                    "--keyring".into(),
                    keyring.to_string_lossy().into(),
                    sig.to_string_lossy().into(),
                    file.to_string_lossy().into(),
                ],
            )
            .map_err(|e| format!("{name}: {}", said(e)))?;
            exec.run_ok(
                "bsdtar",
                &[
                    "-xf".into(),
                    file.to_string_lossy().into(),
                    "-C".into(),
                    self.root().to_string_lossy().into(),
                    "--exclude".into(),
                    ".*".into(),
                ],
            )
            .map_err(said)?;
        }
        Ok(())
    }

    /// The new Hyprland reads `config`: `Ok` on `config ok`, else its errors. None: not a
    /// word, it doesn't start here (a library that only comes with the whole update).
    pub fn verify_hyprland(&self, exec: &dyn Exec, config: &Path) -> Option<Result<(), String>> {
        let root = self.root();
        let binary = root.join("usr/bin/Hyprland");
        let output = exec
            .run(
                "env",
                &[
                    // nothing gets opened during the test (see hypr_migrate::verify)
                    "-u".into(),
                    "WAYLAND_DISPLAY".into(),
                    "-u".into(),
                    "DISPLAY".into(),
                    "-u".into(),
                    "HYPRLAND_INSTANCE_SIGNATURE".into(),
                    format!("LD_LIBRARY_PATH={}", root.join("usr/lib").display()),
                    binary.to_string_lossy().into(),
                    "--verify-config".into(),
                    "-c".into(),
                    config.to_string_lossy().into(),
                ],
            )
            .ok()
            .filter(|output| !output.stdout.trim().is_empty())?;
        Some(verify_result(output.status, &output.stdout))
    }
}

/// `name url` lines from `pacman -Sup --print-format '%n %l'`: urls of the `names` packages.
pub fn parse_urls(stdout: &str, names: &[&str]) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|line| line.trim().split_once(' '))
        .filter(|(name, url)| names.contains(name) && url.contains("://"))
        .map(|(_, url)| url.trim().to_string())
        .collect()
}

/// `Hyprland --verify-config` output: `config ok` and exit 0, else the errors after
/// `Config parsing result`.
pub fn verify_result(status: i32, stdout: &str) -> Result<(), String> {
    let result = stdout.split("Config parsing result:").nth(1).map(str::trim).unwrap_or(stdout.trim());
    if status == 0 && result.contains("config ok") {
        Ok(())
    } else {
        Err(result.lines().take(15).collect::<Vec<_>>().join("\n"))
    }
}

/// Hyprland version that only takes Lua (0.57 and up).
pub fn needs_lua(version: &str) -> bool {
    let mut parts = version.split(['.', '-', ':']).filter_map(|p| p.parse::<u32>().ok());
    matches!((parts.next(), parts.next()), (Some(major), Some(minor)) if major > 0 || minor >= 57)
}

/// Package lists kept by checkupdates (pacman-contrib), depending on its version:
/// `checkup-db-<uid>` or `checkup-db-<user>`.
pub fn checkupdates_db() -> Option<PathBuf> {
    let tmp = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    // SAFETY: getuid has no side effects.
    let uid = unsafe { libc::getuid() };
    let user = std::env::var("USER").unwrap_or_default();
    [
        std::env::var("CHECKUPDATES_DB").ok(),
        Some(format!("{tmp}/checkup-db-{uid}")),
        Some(format!("{tmp}/checkup-db-{user}")),
    ]
    .into_iter()
    .flatten()
    .map(PathBuf::from)
    .find(|p| p.join("sync").is_dir())
}

/// Hyprland's main config: your own hyprland.lua, else hyprland.conf.
pub fn main_config(hypr_dir: &Path) -> Option<PathBuf> {
    let lua = hypr_dir.join("hyprland.lua");
    let generated = fs::read_to_string(&lua).is_ok_and(|t| t.contains(crate::display::hypr_lua::AUTOGENERATED));
    if lua.exists() && !generated {
        return Some(lua);
    }
    let conf = hypr_dir.join("hyprland.conf");
    conf.exists().then_some(conf)
}

/// Pacman's keys (package signatures).
const KEYRING: &str = "/etc/pacman.d/gnupg/pubring.gpg";

/// The conversion leaves lines out. Its notes, at the end of each, are in French.
fn incomplete(lines: &[String]) -> Reason {
    let some: Vec<&str> = lines.iter().take(5).map(String::as_str).collect();
    let bare: Vec<&str> = some.iter().map(|line| line.rsplit_once(" (").map_or(*line, |(line, _)| line)).collect();
    (
        format!("conversion en Lua incomplète ({} lignes) : {}", lines.len(), some.join(" ; ")),
        format!("conversion to Lua incomplete ({} lines): {}", lines.len(), bare.join("; ")),
    )
}

fn waybar_too_old() -> Reason {
    (
        "Waybar ne sait pas encore piloter Hyprland 0.57 (bureaux et clics de la barre sans effet)".into(),
        "Waybar can't control Hyprland 0.57 yet (the bar's workspaces and clicks do nothing)".into(),
    )
}

/// Smaller check, nothing downloaded: does Hyprland move to Lua, is the conversion
/// complete and read by the installed Hyprland, does the installed Waybar speak Lua?
fn without_sandbox(exec: &dyn Exec, pending: Vec<Pending>, home: &Path, hyprland: Option<String>) -> Check {
    let hypr_dir = home.join(".config/hypr");
    let mut reasons = Vec::new();
    let mut conversion = false;
    let by_gtl =
        crate::display::hypr_migrate::by_go_to_linux(&hypr_dir, Path::new(crate::display::hypr_migrate::GTL_HOOK));

    if hyprland.as_deref().is_some_and(needs_lua) {
        if !by_gtl && main_config(&hypr_dir).is_some_and(|c| c.extension().is_some_and(|e| e == "conf")) {
            match crate::display::hypr_migrate::prepare(home) {
                Ok((lua, _, _)) => {
                    let file = crate::paths::cache_dir().join("update-check-converted.lua");
                    match crate::display::hypr_migrate::write_verified(exec, None, &file, &lua) {
                        Ok(_) => conversion = true,
                        Err(errors) => reasons.push((
                            format!("conversion en Lua refusée par le Hyprland installé : {errors}"),
                            format!("conversion to Lua refused by the installed Hyprland: {errors}"),
                        )),
                    }
                }
                Err(missing) => reasons.push(incomplete(&missing)),
            }
        }

        if !waybar_by_go_to_linux(by_gtl)
            && waybar_uses_hyprland(&home.join(".config/waybar"))
            && fs::read("/usr/bin/waybar").is_ok_and(|b| !waybar_speaks_lua(&b))
        {
            reasons.push(waybar_too_old());
        }
    }

    let verdict = if !reasons.is_empty() {
        Verdict::Blocked { reasons }
    } else if conversion {
        Verdict::NeedsConversion
    } else {
        Verdict::Ok
    };
    Check { pending, verdict, hyprland }
}

/// The full dry run: `pending` (checkupdates), the player's `home`, `work` folder
/// (wiped first), pacman's `keyring`.
fn run(
    exec: &dyn Exec,
    pending: Vec<Pending>,
    home: &Path,
    work: &Path,
    dbpath: Option<&Path>,
    keyring: &Path,
) -> Check {
    let desktop: Vec<&str> = desktop_changes(&pending).iter().map(|p| p.name.as_str()).collect();
    let hyprland = pending.iter().find(|p| p.name == "hyprland").map(|p| p.to.clone());
    let untried = |fr: &str, en: &str, pending: Vec<Pending>, hyprland: Option<String>| Check {
        pending,
        verdict: Verdict::Untried { reason: (fr.into(), en.into()) },
        hyprland,
    };
    let hypr_dir = home.join(".config/hypr");

    if desktop.is_empty() || exec.which("Hyprland").is_none() {
        return Check { pending, verdict: Verdict::Ok, hyprland };
    }
    let Some(dbpath) = dbpath else {
        return untried("listes de paquets introuvables", "package lists not found", pending, hyprland);
    };

    // can't read pacman's keys: never run a downloaded package. Check the conversion with
    // the installed Hyprland instead (reads Lua since 0.55), and the bar with the installed Waybar
    if fs::File::open(keyring).is_err() {
        return without_sandbox(exec, pending, home, hyprland);
    }

    let _ = fs::remove_dir_all(work);
    let sandbox = Sandbox { dir: work.to_path_buf() };
    let urls = match Sandbox::urls(exec, dbpath, &desktop) {
        Ok(urls) => urls,
        Err(error) => {
            let said = format!("pacman: {error}");
            return untried(&said, &said, pending, hyprland);
        }
    };
    if let Err(said) = sandbox.fetch(exec, &urls, keyring) {
        return untried(&said, &said, pending, hyprland);
    }

    let mut reasons = Vec::new();
    let mut verdict_conversion = false;

    // the new Hyprland reads the current config, or its conversion. On the Signal
    // desktop go-to-linux converts it itself during the update (pacman hook)
    let by_gtl =
        crate::display::hypr_migrate::by_go_to_linux(&hypr_dir, Path::new(crate::display::hypr_migrate::GTL_HOOK));
    if let Some(config) = main_config(&hypr_dir).filter(|_| !by_gtl) {
        let has_binary = sandbox.root().join("usr/bin/Hyprland").exists();
        let target = if has_binary { Some(sandbox.root()) } else { None };
        match target {
            None => {} // Hyprland itself doesn't change, only its libs, tested with it
            Some(_) => match sandbox.verify_hyprland(exec, &config) {
                None => return without_sandbox(exec, pending, home, hyprland),
                Some(Ok(())) => {}
                Some(Err(errors)) if config.extension().is_some_and(|e| e == "conf") => {
                    let parsed = crate::display::hypr_conf::Config::read(&config, home);
                    let conversion = crate::display::hypr_convert::convert(&parsed);
                    let converted = work.join("converted/hyprland.lua");
                    let _ = fs::create_dir_all(work.join("converted"));
                    let root = sandbox.root();
                    match crate::display::hypr_migrate::write_verified(exec, Some(&root), &converted, &conversion.lua)
                        .map(|_| ())
                    {
                        Ok(()) if conversion.skipped.is_empty() && parsed.problems.is_empty() => {
                            verdict_conversion = true
                        }
                        Ok(()) => reasons.push(incomplete(&[parsed.problems, conversion.skipped].concat())),
                        Err(converted) => {
                            let version = hyprland.clone().unwrap_or_default();
                            reasons.push((
                                format!("Hyprland {version} refuse la configuration ({errors}) et sa conversion ({converted})"),
                                format!("Hyprland {version} refuses the configuration ({errors}) and its conversion ({converted})"),
                            ));
                        }
                    }
                }
                Some(Err(errors)) => {
                    let version = hyprland.clone().unwrap_or_default();
                    reasons.push((
                        format!("Hyprland {version} refuse la configuration : {errors}"),
                        format!("Hyprland {version} refuses the configuration: {errors}"),
                    ));
                }
            },
        }
    }

    // Waybar with Hyprland 0.57: its modules have to speak Lua
    let lua_era = hyprland.as_deref().is_some_and(needs_lua);
    if lua_era && !waybar_by_go_to_linux(by_gtl) && waybar_uses_hyprland(&home.join(".config/waybar")) {
        let candidate = sandbox.root().join("usr/bin/waybar");
        let binary = if candidate.exists() { candidate } else { PathBuf::from("/usr/bin/waybar") };
        if fs::read(&binary).is_ok_and(|b| !waybar_speaks_lua(&b)) {
            reasons.push(waybar_too_old());
        }
    }

    let verdict = if !reasons.is_empty() {
        Verdict::Blocked { reasons }
    } else if verdict_conversion {
        Verdict::NeedsConversion
    } else {
        Verdict::Ok
    };
    Check { pending, verdict, hyprland }
}

/// Last dry run's file (Last1 Panel cache).
const SAVED: &str = "update-check.json";

/// Dry run folder: unpacked packages (`root`) and conversion.
pub fn work_dir() -> PathBuf {
    crate::paths::cache_dir().join("update-check")
}

fn load(saved: &Path) -> Option<Check> {
    serde_json::from_str(&fs::read_to_string(saved).ok()?).ok()
}

/// Runs the dry run for the updates checkupdates kept, and saves it.
pub fn check_now(exec: &dyn Exec) -> Check {
    let cache = crate::paths::cache_dir();
    // its package lists go with /tmp at every boot, and nothing can be tried without them
    if checkupdates_db().is_none() {
        packages::refresh(exec, &cache.join("updates.txt"));
    }
    check_in(&cache, |pending| {
        run(exec, pending, &crate::paths::home_dir(), &work_dir(), checkupdates_db().as_deref(), Path::new(KEYRING))
    })
}

/// `check_now`, with the updates list and the last dry run in `cache`.
fn check_in(cache: &Path, run: impl FnOnce(Vec<Pending>) -> Check) -> Check {
    let pending = parse_pending(&fs::read_to_string(cache.join("updates.txt")).unwrap_or_default());
    let saved = cache.join(SAVED);
    // same list as last time: no point downloading it all again, unless nothing could be tried
    if let Some(previous) = load(&saved).filter(|c| c.pending == pending)
        && !matches!(previous.verdict, Verdict::Untried { .. })
    {
        return previous;
    }

    let check = run(pending);
    if let Ok(text) = serde_json::to_string(&check) {
        let _ = fs::write(saved, text);
    }
    check
}

/// The last dry run, if it's about the updates waiting now.
pub fn latest(exec: &dyn Exec) -> Option<Check> {
    let cache = crate::paths::cache_dir();
    let check = load(&cache.join(SAVED))?;
    applies_to(&check, &packages::upgradable(exec, &cache.join("updates.txt"))).then_some(check)
}

/// Does this dry run match these updates (names)?
fn applies_to(check: &Check, updates: &[String]) -> bool {
    let mut a: Vec<&str> = check.pending.iter().map(|p| p.name.as_str()).collect();
    let mut b: Vec<&str> = updates.iter().map(String::as_str).collect();
    a.sort_unstable();
    b.sort_unstable();
    a == b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};

    #[test]
    fn pending_desktop_and_verdicts() {
        let pending = parse_pending(
            "hyprland 0.56.2-4 -> 0.57.1-1\nfirefox 140.0-1 -> 141.0-1\nlinux-firmware-nvidia 1-1 -> 2-1\nwaybar 0.15.0-3 -> 0.15.0-4\n",
        );
        assert_eq!(pending.len(), 4);
        let names: Vec<&str> = desktop_changes(&pending).iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["hyprland", "waybar"]);
        assert!(needs_lua("0.57.1-1") && needs_lua("1.0.0-1") && !needs_lua("0.56.2-4"));
        assert!(waybar_speaks_lua(b"\0buildLuaDispatch hl.dsp.focus({ workspace = \0"));
        assert!(!waybar_speaks_lua(b"dispatch workspace "));
        let ok = "Welcome\n\n======== Config parsing result:\n\nconfig ok\n";
        assert_eq!(verify_result(0, ok), Ok(()));
        let bad = "\n\n======== Config parsing result:\n\nhyprland.lua:2: unexpected symbol near 'monitor'\n";
        assert_eq!(verify_result(1, bad), Err("hyprland.lua:2: unexpected symbol near 'monitor'".to_string()));
        let check = Check {
            pending,
            verdict: Verdict::Blocked { reasons: vec![waybar_too_old()] },
            hyprland: Some("0.57.1-1".into()),
        };
        let json = serde_json::to_string(&check).unwrap();
        assert!(json.contains("\"verdict\":\"blocked\""), "{json}");
    }

    /// The mirror was down: that's no verdict, the same updates are tried again next time.
    #[test]
    fn a_dry_run_that_could_not_run_is_done_again() {
        let dir = tempfile::tempdir().unwrap();
        let updates = "hyprland 0.56.2-4 -> 0.57.1-1\n";
        fs::write(dir.path().join("updates.txt"), updates).unwrap();
        // the next dry run gives `next`: what comes out, and if it ran at all
        let try_again = |next: Verdict| {
            let mut ran = false;
            let check = check_in(dir.path(), |pending| {
                ran = true;
                Check { pending, verdict: next, hyprland: None }
            });
            (check.verdict, ran)
        };
        let down = Verdict::Untried { reason: ("curl: (6)".into(), "curl: (6)".into()) };
        let refused = Verdict::Blocked { reasons: vec![waybar_too_old()] };
        assert_eq!(try_again(down.clone()), (down.clone(), true));
        assert_eq!(try_again(down.clone()), (down, true));
        assert_eq!(try_again(refused.clone()), (refused.clone(), true));
        // tried: the same answer until the updates change
        assert_eq!(try_again(Verdict::Ok), (refused, false));
        fs::write(dir.path().join("updates.txt"), "hyprland 0.56.2-4 -> 0.57.2-1\n").unwrap();
        assert_eq!(try_again(Verdict::Ok), (Verdict::Ok, true));

        // older versions kept a mirror down as a refusal
        let old = r#"{"pending":[{"name":"hyprland","from":"0.56.2-4","to":"0.57.2-1"}],"verdict":{"verdict":"blocked","reasons":["essai impossible : curl"]},"hyprland":null}"#;
        fs::write(dir.path().join(SAVED), old).unwrap();
        assert_eq!(try_again(Verdict::NeedsConversion), (Verdict::NeedsConversion, true));
    }

    /// Tools of a PC, where unpacking a package gives the new Hyprland.
    struct Pc(FakeExec);

    impl Exec for Pc {
        fn run(&self, program: &str, args: &[String]) -> crate::error::CoreResult<Output> {
            if program == "bsdtar" {
                let bin = Path::new(&args[3]).join("usr/bin");
                fs::create_dir_all(&bin).unwrap();
                fs::write(bin.join("Hyprland"), "").unwrap();
            }
            self.0.run(program, args)
        }

        fn which(&self, program: &str) -> Option<PathBuf> {
            self.0.which(program)
        }
    }

    #[test]
    fn a_refusal_is_not_a_dry_run_that_could_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        fs::create_dir_all(path("home/.config/hypr")).unwrap();
        fs::write(path("home/.config/hypr/hyprland.lua"), "hl.config({})\n").unwrap();
        for file in ["keys", "hyprland.pkg", "hyprland.pkg.sig"] {
            fs::write(path(file), "").unwrap();
        }
        let list = format!("hyprland file://{}\n", path("hyprland.pkg").display());
        let dry_run = |exec: FakeExec| {
            let pending = parse_pending("hyprland 0.57.1-1 -> 0.57.2-1\n");
            run(&Pc(exec), pending, &path("home"), &path("work"), Some(dir.path()), &path("keys")).verdict
        };
        let failed = |stderr: &str| Output { status: 1, stderr: stderr.into(), ..Output::default() };
        let untried = |said: &str| Verdict::Untried { reason: (said.into(), said.into()) };

        // pacman can't list it, the signature can't be checked: nothing was tried
        let exec = FakeExec::new().on_output("pacman", failed("error: could not resolve host\n"));
        assert_eq!(dry_run(exec), untried("pacman: error: could not resolve host"));
        let exec = FakeExec::new().on("pacman", &list).on_output("gpgv", failed("gpgv: no key\ngpgv: sorry\n"));
        assert_eq!(dry_run(exec), untried("hyprland.pkg: gpgv: no key / gpgv: sorry"));

        // the new Hyprland reads the configuration, or not
        let says = |text: &str| {
            FakeExec::new().on("pacman", &list).on("env", &format!("======== Config parsing result:\n\n{text}\n"))
        };
        assert_eq!(dry_run(says("config ok")), Verdict::Ok);
        let Verdict::Blocked { reasons } = dry_run(says("hyprland.lua:1: no such option")) else { panic!("refused") };
        assert_eq!(reasons[0].0, "Hyprland 0.57.2-1 refuse la configuration : hyprland.lua:1: no such option");
        assert_eq!(reasons[0].1, "Hyprland 0.57.2-1 refuses the configuration: hyprland.lua:1: no such option");
        // it needs a library that comes with the whole update: not a refusal
        let missing = Output { status: 127, stderr: "libfoo.so.3: cannot open".into(), ..Output::default() };
        assert_eq!(dry_run(FakeExec::new().on("pacman", &list).on_output("env", missing)), Verdict::Ok);
    }

    #[test]
    fn reasons_in_both_languages() {
        let lines: Vec<String> =
            (1..8).map(|n| format!("hyprland.conf:{n} bind = (x) (raccourci sans équivalent)")).collect();
        let (fr, en) = incomplete(&lines);
        assert!(
            fr.starts_with("conversion en Lua incomplète (7 lignes) : hyprland.conf:1 bind = (x) (raccourci"),
            "{fr}"
        );
        assert_eq!(fr.matches("bind").count(), 5);
        assert!(
            en.starts_with("conversion to Lua incomplete (7 lines): hyprland.conf:1 bind = (x); hyprland.conf:2"),
            "{en}"
        );
        assert_eq!(why(&[(fr.clone(), en), waybar_too_old()]), format!("{fr} ; {}", waybar_too_old().0));
    }

    #[test]
    fn urls_from_full_upgrade() {
        let out = "linux-headers https://m/linux-headers-7.4-1.pkg.tar.zst\nhyprland https://m/hyprland-0.57.1-1.pkg.tar.zst\nwaybar file:///var/cache/pacman/pkg/waybar-0.15.0-4.pkg.tar.zst\n:: warning\n";
        assert_eq!(
            parse_urls(out, &["hyprland", "waybar"]),
            ["https://m/hyprland-0.57.1-1.pkg.tar.zst", "file:///var/cache/pacman/pkg/waybar-0.15.0-4.pkg.tar.zst"]
        );
        assert!(parse_urls("", &["hyprland"]).is_empty());
    }
}
