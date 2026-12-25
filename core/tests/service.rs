//! The session service as systemd runs it (packaging/last1-panel-apply.service).

use std::fs;
use std::process::Command;

const UNIT: &str = include_str!("../../packaging/last1-panel-apply.service");

/// Stopped in the middle of a game, whatever stopped it: what the game had changed goes back.
#[test]
fn stopping_mid_game_gives_everything_back() {
    let stop = UNIT.lines().find_map(|line| line.strip_prefix("ExecStopPost=-/usr/bin/last1-panel-cli ")).unwrap();
    let home = tempfile::tempdir().unwrap();
    let limit = home.path().join("constraint_0_power_limit_uw");
    fs::write(&limit, "90000000").unwrap();
    let kept = home.path().join(".cache/last1-panel/power-limit.txt");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::write(&kept, format!("{} 45000000\n", limit.display())).unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_last1-panel-cli"))
        .args(stop.split(' '))
        .env_clear()
        .env("HOME", home.path())
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(fs::read_to_string(&limit).unwrap(), "45000000");
    assert!(!kept.exists());
}
