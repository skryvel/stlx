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

#[test]
fn a_bare_command_is_inspect_and_still_launches_without_a_display() {
    // No display here, so the window cannot open — and the game must run
    // anyway (spec §9).
    let out = run_stlx(&["/bin/echo", "PLAYED"], &[("WAYLAND_DISPLAY", ""), ("DISPLAY", "")]);
    assert_eq!(stdout(&out), "PLAYED");
}

#[test]
fn a_misspelled_mode_never_becomes_an_executable() {
    let out = run_stlx(&["isnpect", "/bin/echo", "PLAYED"], &[]);
    assert_eq!(out.status.code(), Some(2), "should be a usage error");
    assert!(!stdout(&out).contains("PLAYED"));
}

#[test]
fn diff_needs_two_snapshots_and_says_so() {
    let out = run_stlx(&["diff", "424242"], &[("HOME", "/nonexistent")]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("diff needs two"), "{err}");
}

#[test]
fn diff_reports_what_changed_between_two_launches() {
    let tmp = std::env::temp_dir().join(format!("stlx-diff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let base: &[(&str, &str)] = &[("XDG_STATE_HOME", tmp.to_str().unwrap()), ("SteamAppId", "5150")];

    // Two launches differing in one launch-affecting variable.
    let mut first = base.to_vec();
    first.push(("PROTON_LOG", "0"));
    assert!(run_stlx(&["snap", "/bin/true"], &first).status.success());

    // recorded_at_unix is epoch SECONDS, so force a distinct timestamp.
    std::thread::sleep(std::time::Duration::from_millis(1100));

    let mut second = base.to_vec();
    second.push(("PROTON_LOG", "1"));
    assert!(run_stlx(&["snap", "/bin/true"], &second).status.success());

    let out = run_stlx(&["diff", "5150"], base);
    let text = stdout(&out);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("ENVIRONMENT"), "{text}");
    assert!(text.contains("PROTON_LOG"), "{text}");
    assert!(text.contains("LOGS"), "expected the proton log to flip on: {text}");
}

#[test]
fn configured_wrappers_actually_wrap_the_command() {
    // The bug this guards: wrappers were applied to the snapshot's view of the
    // command while the exec still used the original, so the snapshot claimed
    // a wrapper had run when it had not.
    let tmp = std::env::temp_dir().join(format!("stlx-wrap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let cfg_dir = tmp.join("stlx");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    // `env` as a wrapper: it runs the rest of the command and is always present.
    std::fs::write(
        cfg_dir.join("config.toml"),
        "version = 1\n\n[defaults]\nwrappers = [\"/usr/bin/env\"]\n",
    )
    .unwrap();

    let out = run_stlx(
        &["snap", "/bin/echo", "WRAPPED"],
        &[("XDG_CONFIG_HOME", tmp.to_str().unwrap())],
    );
    assert_eq!(stdout(&out), "WRAPPED", "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn an_unparseable_config_is_loud_and_still_launches() {
    let tmp = std::env::temp_dir().join(format!("stlx-badcfg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let cfg_dir = tmp.join("stlx");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(cfg_dir.join("config.toml"), "this is not toml {{{").unwrap();

    let out = run_stlx(
        &["snap", "/bin/echo", "PLAYED"],
        &[("XDG_CONFIG_HOME", tmp.to_str().unwrap())],
    );
    assert_eq!(stdout(&out), "PLAYED", "config must never block a launch");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("moved to"), "the move-aside must be reported: {err}");
}
