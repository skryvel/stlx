//! End-to-end tests for the binary.
//!
//! These exist mainly to defend the cardinal rule (spec §9): whatever goes
//! wrong, the game still launches.

use std::process::{Command, Output};

fn run_stlx(args: &[&str], env: &[(&str, &str)]) -> Output {
    let tmp = std::env::temp_dir().join(format!("stlx-cli-{}", std::process::id()));
    // CARGO_BIN_EXE_ removes any dependency on a prior `cargo build`.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_stlx"));
    cmd.args(args);
    // Never write into the developer's real state directory.
    cmd.env("XDG_STATE_HOME", &tmp);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn execs_the_command_even_when_the_state_dir_is_unwritable() {
    let out = run_stlx(&["snap", "/bin/echo", "PLAYED"], &[("XDG_STATE_HOME", "/proc")]);
    assert_eq!(stdout(&out), "PLAYED");
    assert!(out.status.success());
}

#[test]
fn execs_the_command_even_when_the_engine_panics() {
    let out = run_stlx(&["snap", "/bin/echo", "PLAYED"], &[("STLX_PANIC_FOR_TEST", "1")]);
    assert_eq!(stdout(&out), "PLAYED");
}

#[test]
fn execs_the_command_when_flags_precede_it() {
    // Regression: a hardcoded argv offset made the flag the executable, exec
    // failed, and the game never launched.
    let out = run_stlx(&["snap", "--no-redact", "/bin/echo", "PLAYED"], &[]);
    assert_eq!(stdout(&out), "PLAYED");
}

#[test]
fn execs_the_command_despite_an_unknown_flag() {
    // A typo saved in launch options must not permanently stop a game.
    let out = run_stlx(&["snap", "--tpyo", "/bin/echo", "PLAYED"], &[]);
    assert_eq!(stdout(&out), "PLAYED");
}

#[test]
fn propagates_the_child_exit_code() {
    let out = run_stlx(&["snap", "/bin/false"], &[]);
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn last_on_an_unknown_appid_explains_itself_and_does_not_panic() {
    let out = run_stlx(&["last", "999999999"], &[("HOME", "/nonexistent")]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("never launched under stlx"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn snap_then_last_round_trips() {
    let tmp = std::env::temp_dir().join(format!("stlx-roundtrip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let env: &[(&str, &str)] = &[("XDG_STATE_HOME", tmp.to_str().unwrap()), ("SteamAppId", "7777")];

    let played = run_stlx(&["snap", "/bin/echo", "PLAYED"], env);
    assert_eq!(stdout(&played), "PLAYED");

    let report = run_stlx(&["last", "7777"], env);
    assert!(report.status.success(), "{}", String::from_utf8_lossy(&report.stderr));
    let text = stdout(&report);
    assert!(text.contains("7777"), "{text}");
    assert!(text.contains("COMMANDS"), "{text}");
}
