//! What Hyprland complains about in the player's config: deprecated options
//! ("You are using 1 deprecated config option", on every login) and parse
//! errors (the red bar). Part of the performance report, so we can see what
//! breaks across PCs after a Hyprland update.

use crate::exec::Exec;
use crate::i18n::t;
use crate::system::diagnostic::{Check, Fix, Level};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Health {
    /// `hyprctl version`: "0.57.1".
    pub version: String,
    /// `hyprctl deprecated-config`: "option: explanation".
    pub deprecated: Vec<String>,
    /// `hyprctl configerrors`: "file:line: error".
    #[serde(rename = "configErrors")]
    pub config_errors: Vec<String>,
}

/// JSON list from `hyprctl -j ...`, empty lines dropped.
fn list(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(json)
        .unwrap_or_default()
        .into_iter()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

/// "Hyprland 0.57.1 built from branch ..." to "0.57.1".
fn version(text: &str) -> String {
    let json: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let tag = json["tag"].as_str().or_else(|| json["version"].as_str()).unwrap_or_default();
    tag.trim_start_matches('v').split('-').next().unwrap_or_default().to_string()
}

/// State of the running Hyprland (`-i 0` is the player's session, even
/// without HYPRLAND_INSTANCE_SIGNATURE in the service). `None` outside Hyprland.
pub fn read(exec: &dyn Exec) -> Option<Health> {
    let run = |what: &str| {
        exec.run("hyprctl", &["-i".to_string(), "0".to_string(), "-j".to_string(), what.to_string()])
            .ok()
            .filter(|out| out.success())
            .map(|out| out.stdout)
    };

    let version = version(&run("version")?);
    Some(Health {
        version,
        deprecated: list(&run("deprecated-config").unwrap_or_default()),
        config_errors: list(&run("configerrors").unwrap_or_default()),
    })
}

/// Version of the running Hyprland ("0.57.1"), `None` outside Hyprland.
pub fn running_version(exec: &dyn Exec) -> Option<String> {
    let args = ["-i", "0", "-j", "version"].map(String::from);
    let output = exec.run("hyprctl", &args).ok().filter(|out| out.success())?;
    Some(version(&output.stdout)).filter(|v| !v.is_empty())
}

/// Release of the running Hyprland, `None` for a build made between two of them
/// (hyprland-git: "v0.57.0-123-gabcdef").
pub fn running_release(exec: &dyn Exec) -> Option<[u32; 3]> {
    let args = ["-i", "0", "-j", "version"].map(String::from);
    let text = exec.run("hyprctl", &args).ok().filter(|out| out.success())?.stdout;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    if json["tag"].as_str().is_some_and(|tag| tag.contains("-g")) {
        return None;
    }
    let mut numbers = version(&text).split('.').map(|number| number.parse().ok()).collect::<Option<Vec<u32>>>()?;
    numbers.resize(3, 0);
    numbers.try_into().ok()
}

/// The player's config isn't the one Hyprland uses, for the Performance page:
/// session on Hyprland's example, or a hyprland.conf that 0.57 doesn't read.
/// `failed` says why Hyprland refused it when the session service carried it
/// over by itself (cli.rs, keep_hyprland_config).
pub fn check(running: &str, hypr_dir: &Path, failed: &Path) -> Option<Check> {
    let refused = std::fs::read_to_string(failed).ok().filter(|reason| !reason.trim().is_empty());
    let next_login =
        super::hypr_migrate::lost(hypr_dir) && (refused.is_some() || crate::system::update_check::needs_lua(running));
    if !super::hypr_lua::config_lost(hypr_dir) && !next_login {
        return None;
    }

    let mut detail = t(
        "Depuis sa version 0.57, Hyprland ne lit plus hyprland.conf : il démarre sur une configuration d'exemple (clavier, raccourcis, barre et applications de démarrage perdus). La vôtre est intacte, Last1 Panel la reprend au nouveau format.",
        "Since version 0.57, Hyprland no longer reads hyprland.conf: it starts on an example configuration (keyboard, shortcuts, bar and startup apps lost). Yours is intact, Last1 Panel carries it over to the new format.",
    );
    if let Some(reason) = refused {
        let reason: String = reason.trim().chars().take(300).collect();
        detail.push_str(&t(
            &format!(" Il a déjà essayé, Hyprland a refusé le résultat : {reason}"),
            &format!(" It already tried, Hyprland refused the result: {reason}"),
        ));
    }
    Some(Check {
        id: "hyprland-config",
        level: Level::Problem,
        title: t("Hyprland n'utilise plus votre configuration", "Hyprland no longer uses your configuration"),
        detail,
        fix: Some(Fix::HyprlandLua),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{FakeExec, Output};

    fn ok(stdout: &str) -> Output {
        Output { status: 0, stdout: stdout.into(), stderr: String::new() }
    }

    #[test]
    fn deprecated_options_and_errors_are_read() {
        let exec = FakeExec::new()
            .on_args(
                "hyprctl",
                &["-i", "0", "-j", "version"],
                ok(r#"{"branch": "v0.57.1", "tag": "v0.57.1", "version": "0.57.1"}"#),
            )
            .on_args(
                "hyprctl",
                &["-i", "0", "-j", "deprecated-config"],
                ok(r#"["dwindle:special_scale_factor: Use workspace rules to achieve the same effect"]"#),
            )
            .on_args("hyprctl", &["-i", "0", "-j", "configerrors"], ok("[\n\t\"\"\n]\n"));
        assert_eq!(
            read(&exec).unwrap(),
            Health {
                version: "0.57.1".into(),
                deprecated: vec!["dwindle:special_scale_factor: Use workspace rules to achieve the same effect".into()],
                config_errors: Vec::new(),
            }
        );
        assert!(read(&FakeExec::new().without("hyprctl")).is_none());
    }

    #[test]
    fn a_config_hyprland_does_not_use_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let failed = dir.path().join("failed.txt");
        let told = |running| check(running, dir.path(), &failed);
        // up to 0.56, hyprland.conf is the one
        std::fs::write(dir.path().join("hyprland.conf"), "bind = SUPER, Q, killactive\n").unwrap();
        assert_eq!(told("0.56.2"), None);
        assert_eq!(told("0.57.1").unwrap().fix, Some(Fix::HyprlandLua));
        // 0.57 installed, 0.56 still running: already refused, so lost at the next login
        std::fs::write(&failed, "ligne 12 : bind inconnu\n").unwrap();
        assert!(told("0.56.2").unwrap().detail.ends_with("bind inconnu"));
        // session on the example
        std::fs::write(dir.path().join("hyprland.lua"), "-- AUTOGENERATED HYPRLAND CONFIG.\n").unwrap();
        std::fs::remove_file(&failed).unwrap();
        assert!(told("0.57.1").unwrap().detail.ends_with("nouveau format."));
        // carried over since, an old refusal says nothing anymore
        std::fs::write(&failed, "ligne 12").unwrap();
        std::fs::write(dir.path().join("hyprland.lua"), "hl.bind({})\n").unwrap();
        assert_eq!(told("0.57.1"), None);
    }
}
