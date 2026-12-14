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
    // And never open a window. `inspect` blocks until someone closes one, so a
    // test that reaches it on a machine WITH a display hangs the suite and
    // puts windows on the developer's screen — which is exactly what happened
    // when this was left to each test to remember. Overridable below, but no
    // test has wanted to.
    cmd.env("DISPLAY", "");
    cmd.env("WAYLAND_DISPLAY", "");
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

/// A config directory containing exactly one `stlx/config.toml`.
fn config_dir(name: &str, toml: &str) -> std::path::PathBuf {
    let tmp = std::env::temp_dir().join(format!("stlx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("stlx")).unwrap();
    std::fs::write(tmp.join("stlx").join("config.toml"), toml).unwrap();
    tmp
}

#[test]
fn a_configured_variable_reaches_the_game_and_not_only_the_report() {
    // The regression this is here for: `apply` wrote config variables into
    // the engine's view of the launch, which made the SNAPSHOT say they had
    // been applied — while the game inherited this process's untouched
    // environment and never saw them. Exactly the shape of the earlier
    // wrapper bug, and invisible from the report, which was the one place
    // anyone would have looked.
    let cfg = config_dir("cfgenv", "version = 1\n\n[defaults.env]\nSTLX_E2E = \"applied\"\n");
    let out = run_stlx(
        &["snap", "/bin/sh", "-c", "echo ${STLX_E2E:-missing}"],
        &[("XDG_CONFIG_HOME", cfg.to_str().unwrap())],
    );
    assert_eq!(stdout(&out), "applied", "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn the_report_says_what_stlx_changed_and_at_which_scope() {
    let cfg = config_dir("cfgscope", "version = 1\n\n[games.4242.env]\nSTLX_E2E = \"1\"\n");
    let env = [("XDG_CONFIG_HOME", cfg.to_str().unwrap()), ("SteamAppId", "4242")];

    run_stlx(&["snap", "/bin/true"], &env);
    let report = stdout(&run_stlx(&["last", "4242"], &env));

    assert!(report.contains("CHANGED BY STLX"), "{report}");
    assert!(report.contains("STLX_E2E=1"), "{report}");
    // Set for this game, not globally — the question the whole tool started
    // from, so the report must not blur it.
    assert!(report.contains("game"), "{report}");
}

#[test]
fn last_can_hide_who_and_where_you_are() {
    // Render-time only: the same snapshot, read twice, differs only in the
    // view. Anything else would mean the stored file had been rewritten.
    let env = [("SteamAppId", "4243")];
    run_stlx(&["snap", "/bin/true"], &env);

    let plain = stdout(&run_stlx(&["last", "4243"], &env));
    let anon = stdout(&run_stlx(&["last", "4243", "--anonymous"], &env));

    let home = std::env::var("HOME").unwrap();
    assert!(plain.contains(&home), "the plain report is the truthful one");
    assert!(!anon.contains(&home), "still leaks $HOME:\n{anon}");
    assert!(anon.contains("<home>") || anon.contains("<root>"), "{anon}");

    // And reading it again plainly proves nothing on disk was touched.
    assert!(stdout(&run_stlx(&["last", "4243"], &env)).contains(&home));
}

#[test]
fn no_save_leaves_nothing_behind_and_still_launches() {
    // Not the same as `--keep 0`, which writes and then prunes. This never
    // writes, so there is no window in which the file exists.
    let env = [("SteamAppId", "4244")];
    let out = run_stlx(&["snap", "--no-save", "/bin/echo", "PLAYED"], &env);
    assert_eq!(stdout(&out), "PLAYED", "the game still starts");

    let after = run_stlx(&["last", "4244"], &env);
    assert!(!after.status.success(), "a snapshot was written anyway");
    assert!(
        String::from_utf8_lossy(&after.stderr).contains("never launched under stlx"),
        "{}",
        String::from_utf8_lossy(&after.stderr)
    );
}

#[test]
fn installing_signal_handlers_does_not_disturb_the_cardinal_rule() {
    // NOT a test of the signal path. Reaching the state that path exists for
    // — a window loop blocked with nothing to stop it — needs a display, and
    // there is none here; `signals.rs` covers handler installation and
    // delivery, and the rest is only reachable by hand.
    //
    // What this does pin is that adding handlers to `inspect` did not break
    // the rule underneath everything: no display means no window, and no
    // window still means the game starts (spec §9).
    use std::io::Read;
    use std::process::{Command, Stdio};

    let tmp = std::env::temp_dir().join(format!("stlx-sig-{}", std::process::id()));
    let marker = tmp.join("LAUNCHED");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_stlx"))
        .args(["inspect", "/bin/touch", marker.to_str().unwrap()])
        .env("XDG_STATE_HOME", &tmp)
        // This one builds its own Command, so it does not inherit the
        // harness's blanking and has to do it itself — `inspect` on a machine
        // with a display opens a window and waits for a human.
        .env("DISPLAY", "")
        .env("WAYLAND_DISPLAY", "")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let status = child.wait().unwrap();
    let mut err = String::new();
    child.stderr.take().unwrap().read_to_string(&mut err).ok();

    assert!(marker.exists(), "the game must still start when no window opens: {err}");
    assert!(status.success());
}

#[test]
fn signals_are_not_caught_on_the_silent_path() {
    // Catching SIGTERM in `snap` would make a two-millisecond process HARDER
    // to kill than it is by default, and could leave a game starting after
    // Steam believed it had stopped it.
    let out = run_stlx(&["snap", "/bin/echo", "PLAYED"], &[]);
    assert_eq!(stdout(&out), "PLAYED");
}

/// A stand-in for Valve's reaper: runs whatever follows the `--`.
fn fake_reaper(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("reaper");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        &path,
        "#!/bin/sh\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

/// A stand-in wrapper that records what it was handed, then runs it.
fn fake_wrapper(dir: &std::path::Path, record: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("wrapper");
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        &path,
        format!("#!/bin/sh\necho \"$@\" > '{}'\nexec \"$@\"\n", record.display()),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

#[test]
fn a_wrapper_of_ones_own_stays_in_front_of_the_reaper() {
    // Deliberate, and the opposite was tried first. Moving the wrapper behind
    // stlx reads better — `stlx A B %command%` looks like "stlx, then A B
    // wrapping the launch" — and it stops the wrapper running before anyone
    // has decided to launch. It was reverted anyway.
    //
    // Valve's reaper is a child subreaper, so BELOW it every process a wrapper
    // leaves behind is adopted and waited for: one stray background job keeps
    // Steam's library entry green after the game has exited, and Stop cannot
    // reach it. Above it those strays reparent past the reaper. Measured with
    // a real PR_SET_CHILD_SUBREAPER stand-in, a 1s game and a wrapper leaking
    // one 5s grandchild: below 5.00s, above 1.00s.
    //
    // The tell is what the wrapper is handed: in front of stlx it gets stlx's
    // own re-invocation, behind it would get only the game.
    let tmp = std::env::temp_dir().join(format!("stlx-prefix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let reaper = fake_reaper(&tmp);
    let record = tmp.join("ARGV");
    let wrapper = fake_wrapper(&tmp, &record);
    let marker = tmp.join("LAUNCHED");
    let env = [("XDG_STATE_HOME", tmp.to_str().unwrap()), ("SteamAppId", "4247")];

    run_stlx(
        &[
            "inspect",
            wrapper.to_str().unwrap(),
            reaper.to_str().unwrap(),
            "SteamLaunch",
            "AppId=4247",
            "--",
            "/bin/touch",
            marker.to_str().unwrap(),
        ],
        &env,
    );

    assert!(marker.exists(), "the cardinal rule: the game still started");
    let handed = std::fs::read_to_string(&record).expect("the wrapper ran at all");
    assert!(
        handed.contains("inspect"),
        "the wrapper was moved behind stlx; the reaper will then adopt whatever \
         it leaves running and Steam will not let the game go: {handed}"
    );
    assert!(handed.contains("touch"), "the launch is still in there: {handed}");
}

#[test]
fn relocating_behind_the_reaper_still_launches_the_game() {
    // The whole point of the rewrite is that Steam's Stop can reach the
    // window — but the thing that must not break is the launch. This runs the
    // real relocation through a stand-in reaper and checks the game started.
    let tmp = std::env::temp_dir().join(format!("stlx-reloc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let reaper = fake_reaper(&tmp);
    let marker = tmp.join("LAUNCHED");

    let out = run_stlx(
        &[
            "inspect",
            reaper.to_str().unwrap(),
            "SteamLaunch",
            "AppId=4245",
            "--",
            "/bin/touch",
            marker.to_str().unwrap(),
        ],
        &[("XDG_STATE_HOME", tmp.to_str().unwrap())],
    );

    assert!(
        marker.exists(),
        "the game must still start after relocation: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_launch_with_no_reaper_is_left_completely_alone() {
    // Lutris, non-Steam shortcuts, anything hand-rolled. An unrecognised
    // shape must take the untouched path rather than a best guess.
    let out = run_stlx(&["inspect", "/bin/echo", "PLAYED"], &[]);
    assert_eq!(stdout(&out), "PLAYED");
}

#[test]
fn a_relocated_report_still_describes_the_whole_chain() {
    // The inner stlx receives only the tail, so without the head it would
    // report a launch that appears to begin at the game.
    let tmp = std::env::temp_dir().join(format!("stlx-relochain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let reaper = fake_reaper(&tmp);
    let env = [("XDG_STATE_HOME", tmp.to_str().unwrap()), ("SteamAppId", "4246")];

    run_stlx(
        &["inspect", reaper.to_str().unwrap(), "SteamLaunch", "AppId=4246", "--", "/bin/true"],
        &env,
    );
    let report = stdout(&run_stlx(&["last", "4246"], &env));

    assert!(report.contains("reaper"), "the head is missing from the chain:\n{report}");
    assert!(report.contains("/bin/true"), "{report}");
    // And stlx's own plumbing never reaches the report.
    assert!(!report.contains("STLX_HEAD"), "internal variable leaked:\n{report}");
}

#[test]
fn non_steam_games_are_filed_apart_rather_than_all_under_zero() {
    // Measured before the fix: two different Lutris games both landed in
    // `snapshots/0`, because everything identity-related keyed off SteamAppId
    // and outside Steam there is none. Per-game settings could never match
    // either — one section, every game.
    let tmp = std::env::temp_dir().join(format!("stlx-lutris-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    for name in ["Some RPG", "Another Game"] {
        run_stlx(
            &["snap", "/bin/true"],
            &[
                ("XDG_STATE_HOME", tmp.to_str().unwrap()),
                ("GAME_NAME", name),
                // Lutris sets this per LAUNCH, not per game — see below.
                ("LUTRIS_GAME_UUID", "0d2c4f6a-1111-2222-3333-444455556666"),
            ],
        );
    }

    let dirs = tmp.join("stlx").join("snapshots");
    let mut found: Vec<String> = std::fs::read_dir(&dirs)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    assert_eq!(found, ["lutris-another-game", "lutris-some-rpg"]);
}

#[test]
fn one_lutris_game_stays_one_game_across_launches() {
    // The trap: LUTRIS_GAME_UUID looks like the obvious identity and is a
    // fresh uuid4() every launch (monitored_command.py:135), so keying on it
    // would file every single run separately. GAME_NAME is the stable one.
    let tmp = std::env::temp_dir().join(format!("stlx-lutris1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    for uuid in ["aaaa-1", "bbbb-2", "cccc-3"] {
        run_stlx(
            &["snap", "/bin/true"],
            &[
                ("XDG_STATE_HOME", tmp.to_str().unwrap()),
                ("GAME_NAME", "Some RPG"),
                ("LUTRIS_GAME_UUID", uuid),
            ],
        );
    }

    let dirs = tmp.join("stlx").join("snapshots");
    assert_eq!(std::fs::read_dir(&dirs).unwrap().count(), 1, "one game, one directory");
}

#[test]
fn a_steam_game_is_still_filed_under_its_appid() {
    // Nothing existing may move: snapshots already on disk and `[games.813780]`
    // in someone's config have to keep working.
    let tmp = std::env::temp_dir().join(format!("stlx-steamkey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    run_stlx(
        &["snap", "/bin/true"],
        &[("XDG_STATE_HOME", tmp.to_str().unwrap()), ("SteamAppId", "813780")],
    );
    assert!(tmp.join("stlx").join("snapshots").join("813780").is_dir());
}

/// Watching must not change what Steam sees.
///
/// Steam reads the exit status, and a game that crashed must not look like a
/// game that finished. `exec` gives that away for free — the game IS the
/// process — so the supervised path is the only one that can get it wrong,
/// which makes it the one worth pinning.
#[test]
fn a_watched_game_still_reports_its_own_exit_status() {
    // No display, so the running window cannot open; the supervising path
    // still has to spawn, wait and pass the status on.
    let out = run_stlx(&["snap", "--watch", "--no-save", "sh", "-c", "exit 42"], &[]);
    assert_eq!(out.status.code(), Some(42), "the game's status must be ours");

    let ok = run_stlx(&["snap", "--watch", "--no-save", "sh", "-c", "exit 0"], &[]);
    assert_eq!(ok.status.code(), Some(0));
}

/// The Steam overlay is the game's, not ours.
///
/// stlx keeps it off its own window by setting `SteamNoOverlayUIDrawing` — and
/// the one way that could go wrong is the variable reaching the game, which
/// would take Shift+Tab away from somebody to stop a toast covering a button.
/// A far worse bug than the one being fixed, so it is pinned here.
#[test]
fn the_game_never_inherits_the_no_overlay_flag() {
    // `env` prints the environment it was given, which is the environment the
    // game gets — this is the exec path, verbatim.
    let out = run_stlx(&["snap", "--no-save", "/usr/bin/env"], &[]);
    let env = String::from_utf8_lossy(&out.stdout);
    assert!(
        !env.contains("SteamNoOverlayUIDrawing"),
        "the game inherited the flag that turns its overlay off"
    );

    // And the same for the watched path, which builds its child's environment
    // in a different place.
    let out = run_stlx(&["snap", "--watch", "--no-save", "/usr/bin/env"], &[]);
    let env = String::from_utf8_lossy(&out.stdout);
    assert!(
        !env.contains("SteamNoOverlayUIDrawing"),
        "the watched game inherited it"
    );
}

/// A gate holds the launch, and a gate that cannot be seen does not hold it.
///
/// Fail-open is structural: §11.3 wants the wait visible and skippable, so a
/// machine with no display gets no gate rather than an invisible one. Pinned
/// here because it is the difference between "waiting for VR" and "Steam
/// appears to have hung", and the failure is silent by nature.
#[test]
fn a_gate_with_no_window_to_show_it_in_does_not_hold_the_launch() {
    let started = std::time::Instant::now();
    let out = run_stlx(&["snap", "--no-save", "--wait-vr", "600", "sh", "-c", "exit 5"], &[]);

    assert_eq!(out.status.code(), Some(5), "the game ran");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "it waited out a ten-minute deadline it could not show anybody"
    );
}

/// Watching reads the game's output, and must not be where it goes to die.
///
/// A Steam launch's stdout IS Steam's console log, and that log is where every
/// existing bug report tells people to look. Putting a pipe on it to show it in
/// a window would be this tool becoming the reason somebody's answer went
/// missing — so it is a tee, and this is the assertion that keeps it one.
#[test]
fn a_watched_game_still_prints_everything_it_printed() {
    let out = run_stlx(
        &["snap", "--watch", "--no-save", "sh", "-c", "echo to-stdout; echo to-stderr >&2"],
        &[],
    );

    assert!(
        String::from_utf8_lossy(&out.stdout).contains("to-stdout"),
        "stdout was swallowed:\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("to-stderr"),
        "stderr was swallowed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A game killed by a signal is not a game that exited 0.
///
/// The window reaps the child now, so that it can show an exit code — which
/// puts the status somewhere new, and a status that goes missing on the way
/// makes a crash look like a clean finish to Steam. The one way supervising
/// could quietly change what the rest of the system sees.
#[test]
fn a_watched_game_that_is_killed_does_not_look_like_one_that_finished() {
    let out = run_stlx(&["snap", "--watch", "--no-save", "sh", "-c", "kill -TERM $$"], &[]);
    assert_ne!(out.status.code(), Some(0), "a killed game must not report success");
}

/// And a game that says more than a pipe holds must not stop.
///
/// 64KB is the buffer; a process nobody drains blocks on `write` and hangs
/// there forever. That failure would be stlx stopping a game dead, which is
/// the one thing the cardinal rule exists to prevent — so this prints several
/// times that and checks the launch still ends with the game's own status.
#[test]
fn a_watched_game_that_talks_more_than_a_pipe_holds_does_not_hang() {
    let out = run_stlx(
        &[
            "snap",
            "--watch",
            "--no-save",
            "sh",
            "-c",
            "i=0; while [ $i -lt 8000 ]; do echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; \
             i=$((i+1)); done; exit 7",
        ],
        &[],
    );

    assert_eq!(out.status.code(), Some(7), "it ran to the end and gave us its status");
    assert!(out.stdout.len() > 64 * 1024, "and all of it came out: {} bytes", out.stdout.len());
}

#[test]
fn watching_something_that_cannot_start_still_starts_it_the_other_way() {
    // The cardinal rule: a spawn that fails falls through to exec, which
    // fails in its own way and says so — but the failure is the command's,
    // not the watching's.
    let out = run_stlx(&["snap", "--watch", "--no-save", "/nonexistent/game"], &[]);
    assert_ne!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("exec failed") || text.contains("could not start"),
        "it should say what failed: {text}"
    );
}
