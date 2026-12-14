//! Argument handling.
//!
//! Deliberately hand-rolled rather than a parser crate: the game's command is
//! passed through verbatim, and a parser that could reject, reorder or
//! normalise it is a liability in the launch path.
//!
//! This module exists because getting the argv offset wrong is not a cosmetic
//! bug — it makes a flag the executable, `exec` fails, and the game never
//! starts. Nothing else may compute an offset (spec §9).
//!
//! "Verbatim" has exactly one exception, and it is here rather than spread
//! about: a leading `~/` on the executable is expanded (see `expand_tilde`).
//! Steam does not put launch options through a shell, so the tilde survives
//! into our argv and `exec` fails on it — a refusal to launch, which is the
//! outcome §9 exists to prevent. Everything after the executable is untouched.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

pub const DEFAULT_KEEP: usize = 10;

/// Long enough to pick up a headset and put it on; short enough that a
/// forgotten gate is an annoyance rather than a broken game (spec §11.3
/// requires a bound).
pub const DEFAULT_WAIT_VR_SECS: u64 = 120;

/// Seconds between a gate's condition being met and the launch going ahead.
///
/// **Not zero, because "the file is there" is not "the runtime will accept a
/// session".** Reported from a real launch: MSFS started without XR because
/// the gate released the instant WiVRn wrote its active-runtime file. Three
/// seconds is short enough that nobody minds and long enough for a runtime
/// that has just announced itself to finish getting up — and it only applies
/// after an actual wait, so a launch that was ready all along does not pause.
pub const DEFAULT_GATE_SETTLE_SECS: u64 = 3;

/// The two environment variables argument handling has to consult.
///
/// Injected rather than read inside `parse`, for the same reason
/// `LaunchInput` exists: a test has to be able to state what `HOME` and `PATH`
/// were. Reading them here directly would make every test depend on the
/// developer's own machine, and `set_var` is unsafe in edition 2024 and racy
/// besides — the suite runs its tests in parallel, in one process.
pub struct Env {
    /// Where `~/` points.
    pub home: Option<OsString>,
    /// Searched to tell a real program from a misspelled mode.
    pub path: Option<OsString>,
}

impl Env {
    /// From the real process. The only place this module reads ambient state.
    pub fn from_process() -> Self {
        Env { home: std::env::var_os("HOME"), path: std::env::var_os("PATH") }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    /// Redact secrets at capture. Cleared by `--no-redact`.
    pub redact: bool,
    /// Snapshots retained per appid.
    pub keep: usize,
    /// Stay alive while the game runs, instead of being replaced by it.
    ///
    /// Off by default, and that default is the cardinal rule: `exec` hands the
    /// game this process, so the game's exit status IS ours and there is no
    /// stlx left to go wrong. Supervising is strictly more moving parts, so it
    /// is asked for rather than assumed.
    pub watch: bool,
    /// Write a snapshot at all. Cleared by `--no-save`.
    ///
    /// Separate from `--keep 0`, which writes and then prunes: this never
    /// writes, so nothing touches the disk even briefly. That difference is
    /// the whole point for anyone who does not want a record left behind.
    pub save: bool,
    /// Hold the launch until a VR runtime is ready, up to this many seconds.
    /// `None` means no gate — opt-in per game (spec §11.3).
    pub wait_vr: Option<u64>,
    /// Hold until a joystick-class device is attached. The optional string
    /// matches part of a device name, so one wheel can be waited on
    /// specifically rather than any controller.
    pub wait_input: Option<(u64, Option<String>)>,
    /// `--wait-module hid_logitech_new`, with the usual deadline.
    pub wait_module: Option<(u64, String)>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            redact: true,
            keep: DEFAULT_KEEP,
            save: true,
            watch: false,
            wait_vr: None,
            wait_input: None,
            wait_module: None,
        }
    }
}

#[derive(Debug)]
pub struct Parsed {
    pub mode: String,
    pub options: Options,
    /// The command to run, verbatim, with our own flags removed.
    pub command: Vec<OsString>,
    /// Non-fatal complaints (e.g. an unrecognised flag). Recorded in the
    /// snapshot; never a reason to refuse to launch.
    pub warnings: Vec<String>,
}

/// Split `argv` into mode, our flags, and the passthrough command.
///
/// Flag scanning stops at the first entry that does not begin with `--`, so a
/// game's own arguments are never consumed even when they look like ours.
///
/// An unrecognised flag is recorded and skipped rather than fatal: a typo in
/// saved launch options must not permanently prevent a game from starting.
/// `Err` is reserved for the case where no game was going to start anyway.
pub fn parse(argv: &[OsString]) -> Result<Parsed, String> {
    parse_with(argv, &Env::from_process())
}

/// `parse`, against a stated environment rather than this process's own.
pub fn parse_with(argv: &[OsString], env: &Env) -> Result<Parsed, String> {
    let first = match argv.get(1) {
        Some(m) => m.to_string_lossy().into_owned(),
        None => return Err("no mode given".to_string()),
    };

    // `stlx %command%` means inspect: it is the shortest thing to paste into
    // launch options and the one people reach for first.
    //
    // Bare mode requires the argument to LOOK like a command — a path, one of
    // our flags, or a name `PATH` answers for. Accepting anything unrecognised
    // would turn `stlx isnpect %command%` into an attempt to exec `isnpect`,
    // and a typo saved in launch options would permanently stop that game
    // from starting (spec §9). A bad mode name stays a usage error.
    // Asking for help is not a launch, and must not be mistaken for one: as a
    // bare argument starting with `--` it used to be read as a command, and
    // the answer was "inspect needs a command to run" followed by the usage.
    // Same for asking which build this is: `~/.local/bin/stlx` is whatever
    // was built last, and the version is how to tell which one Steam runs.
    if matches!(first.as_str(), "version" | "--version" | "-V") {
        return Ok(Parsed {
            mode: "version".to_string(),
            options: Options::default(),
            command: Vec::new(),
            warnings: Vec::new(),
        });
    }
    if matches!(first.as_str(), "help" | "--help" | "-h") {
        return Ok(Parsed {
            mode: "help".to_string(),
            options: Options::default(),
            command: Vec::new(),
            warnings: Vec::new(),
        });
    }

    let (mode, mut i) = if MODES.contains(&first.as_str()) {
        (first, 2)
    } else if looks_like_command(&first, env) {
        ("inspect".to_string(), 1)
    } else {
        return Err(format!("unknown mode '{first}'"));
    };

    let mut options = Options::default();
    let mut warnings = Vec::new();

    while i < argv.len() {
        let arg = argv[i].as_os_str();
        if !starts_with_dashdash(arg) {
            break;
        }
        match arg.to_string_lossy().as_ref() {
            "--no-redact" => {
                options.redact = false;
                i += 1;
            }
            "--no-save" => {
                options.save = false;
                i += 1;
            }
            "--watch" => {
                options.watch = true;
                i += 1;
            }
            "--keep" => match argv.get(i + 1).and_then(|v| v.to_string_lossy().parse().ok()) {
                Some(n) => {
                    options.keep = n;
                    i += 2;
                }
                None => {
                    warnings.push("--keep needs a number; using the default".to_string());
                    i += 1;
                }
            },
            "--wait-vr" => {
                // Optional seconds: `--wait-vr` or `--wait-vr 180`.
                match argv.get(i + 1).and_then(|v| v.to_string_lossy().parse::<u64>().ok()) {
                    Some(secs) => {
                        options.wait_vr = Some(secs);
                        i += 2;
                    }
                    None => {
                        options.wait_vr = Some(DEFAULT_WAIT_VR_SECS);
                        i += 1;
                    }
                }
            }
            "--wait-input" => {
                // `--wait-input`, `--wait-input 60`, or `--wait-input Logitech`.
                match argv.get(i + 1).map(|v| v.to_string_lossy().into_owned()) {
                    Some(next) if next.parse::<u64>().is_ok() => {
                        options.wait_input = Some((next.parse().unwrap(), None));
                        i += 2;
                    }
                    Some(next) if looks_like_a_name(&next) => {
                        options.wait_input = Some((DEFAULT_WAIT_VR_SECS, Some(next)));
                        i += 2;
                    }
                    _ => {
                        options.wait_input = Some((DEFAULT_WAIT_VR_SECS, None));
                        i += 1;
                    }
                }
            }
            "--wait-module" => {
                // A name is required: there is no sensible default module,
                // and guessing one would hold a launch on something nobody
                // asked for.
                match argv.get(i + 1).map(|v| v.to_string_lossy().into_owned()) {
                    Some(name) if looks_like_a_name(&name) => {
                        options.wait_module = Some((DEFAULT_WAIT_VR_SECS, name));
                        i += 2;
                    }
                    _ => {
                        warnings.push("--wait-module needs a module name; ignoring".to_string());
                        i += 1;
                    }
                }
            }
            other => {
                warnings.push(format!("unrecognised flag {other}, ignored"));
                i += 1;
            }
        }
    }

    // The executable only, and only a leading `~/`. See the module comment for
    // why this one normalisation is allowed to exist at all.
    let mut command = argv[i..].to_vec();
    if let Some(exe) = command.first_mut()
        && let Some(expanded) = expand_tilde(exe, env)
    {
        *exe = expanded;
    }

    Ok(Parsed { mode, options, command, warnings })
}

fn starts_with_dashdash(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"--")
}

/// Expand a leading `~/` against `HOME`.
///
/// Steam does not put launch options through a shell, so `~/bin/wrapper`
/// reaches us with the tilde intact and `exec` answers ENOENT — the game does
/// not start. Reported as "unknown mode '~/…'" for the bare form, which is the
/// same failure wearing a usage error's clothes.
///
/// `~user/` is deliberately not handled: resolving it means reading passwd,
/// and nobody points a game's launch options at another user's home. An unset
/// or empty `HOME` leaves the argument alone rather than inventing a path —
/// a wrong guess here is a launch that fails somewhere less obvious.
fn expand_tilde(arg: &OsStr, env: &Env) -> Option<OsString> {
    let rest = arg.as_bytes().strip_prefix(b"~/")?;
    let home = env.home.as_ref()?;
    let home = home.as_bytes();
    if home.is_empty() {
        return None;
    }
    let mut out = home.to_vec();
    // `HOME=/` already ends in the separator, and `//` would work but reads
    // like a bug in every report the command appears in.
    if !out.ends_with(b"/") {
        out.push(b'/');
    }
    out.extend_from_slice(rest);
    Some(OsString::from_vec(out))
}

/// Does this argument name a device or a kernel module, rather than being the
/// command that was meant to follow the flag?
///
/// A slash is the tell: module and device names never contain one, and a
/// wrapper path does. Without this, `--wait-module ./wrapper` took the wrapper
/// as a module name — the gate then held the launch on a module that will
/// never load, and skipping the gate left `val1` as the executable. Measured
/// on a real build: exit 127, game never started.
///
/// A bare word on `PATH` stays ambiguous and is still read as a name, because
/// nothing in `--wait-input mangohud` distinguishes the program from a device
/// somebody called that. Spell the wrapper as a path and the ambiguity goes.
fn looks_like_a_name(arg: &str) -> bool {
    !arg.is_empty() && !arg.starts_with("--") && !arg.starts_with('~') && !arg.contains('/')
}

pub const MODES: &[&str] =
    &["snap", "inspect", "last", "diff", "prefix", "tools", "games", "bundle", "help", "version", "controller"];

/// Does this argument look like the start of a command rather than a typo?
///
/// `%command%` itself always expands to an absolute path, but the argument in
/// front of it need not be one: the command may be a wrapper the user names
/// themselves, as `stlx ~/bin/wrapper --arg1 val1 %command%`. So a path, one
/// of our own flags, a `~/` that no shell got to expand — or a bare name that
/// `PATH` actually answers for.
///
/// **The `PATH` lookup is what keeps the bare form honest.** Accepting any
/// bare word would be the trap §9 warns about: `stlx isnpect %command%` would
/// exec `isnpect`, and a typo saved in launch options would stop that game
/// starting for good. Asking the filesystem leaves a typo a usage error and
/// lets a real program through, and it is the same question `exec` asks a
/// moment later.
///
/// A mode still wins the name: `stlx diff` is our diff and never
/// `/usr/bin/diff`. Spell it as a path to mean the program. The residue is
/// that a misspelled mode which happens to name a real program now runs it —
/// `stlx test` execs `/usr/bin/test` rather than saying "unknown mode". That
/// is the price of the bare form, and it is bounded by `MODES` being checked
/// first.
fn looks_like_command(arg: &str, env: &Env) -> bool {
    arg.starts_with('/')
        || arg.starts_with("./")
        || arg.starts_with("--")
        || arg.starts_with("~/")
        || on_path(arg, env)
}

/// Is there something runnable by this name on `PATH`?
///
/// Only asked about a bare word — anything with a slash was already decided
/// above, and `execvp` would not consult `PATH` for it either.
fn on_path(name: &str, env: &Env) -> bool {
    if name.is_empty() || name.contains('/') {
        return false;
    }
    let Some(path) = env.path.as_ref() else { return false };
    // An empty entry means the current directory, which is what `execvp`
    // makes of it — matching that keeps this answer and `exec`'s agreeing.
    std::env::split_paths(path)
        .map(|dir| if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir })
        .any(|dir| crate::engine::helpers::is_executable(&dir.join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test helper: build an OsString argv from string literals.
    fn osv(args: &[&str]) -> Vec<std::ffi::OsString> {
        args.iter().map(std::ffi::OsString::from).collect()
    }

    #[test]
    fn asking_for_help_is_not_mistaken_for_a_launch() {
        // `--help` starts with `--`, which `looks_like_command` accepts, so it
        // used to be read as a bare `inspect` with a flag — and the answer to
        // a question was "inspect needs a command to run" on stderr.
        for arg in ["version", "--version", "-V"] {
            assert_eq!(parse(&osv(&["stlx", arg])).unwrap().mode, "version", "{arg}");
        }
        for arg in ["help", "--help", "-h"] {
            let p = parse(&osv(&["stlx", arg])).unwrap();
            assert_eq!(p.mode, "help", "{arg}");
            assert!(p.command.is_empty());
            assert!(p.warnings.is_empty(), "{arg} produced a complaint");
        }
    }

    #[test]
    fn splits_mode_flags_and_command() {
        let p = parse(&osv(&["stlx", "snap", "/bin/echo", "hi"])).unwrap();
        assert_eq!(p.mode, "snap");
        assert!(p.options.redact);
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]));
    }

    #[test]
    fn no_save_is_a_flag_and_not_part_of_the_command() {
        let p = parse(&osv(&["stlx", "snap", "--no-save", "/bin/echo", "hi"])).unwrap();
        assert!(!p.options.save);
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]), "the command must not lose its head");
        assert!(p.warnings.is_empty());
    }

    #[test]
    fn saving_is_the_default() {
        assert!(parse(&osv(&["stlx", "snap", "/bin/echo"])).unwrap().options.save);
    }

    #[test]
    fn flags_are_stripped_from_the_command() {
        let p = parse(&osv(&["stlx", "snap", "--no-redact", "--keep", "3", "/bin/echo", "hi"]))
            .unwrap();
        assert!(!p.options.redact);
        assert_eq!(p.options.keep, 3);
        // The critical assertion: the command still starts with the executable.
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]));
    }

    #[test]
    fn stops_scanning_at_the_first_non_flag() {
        // A game whose own arguments look like ours must pass through untouched.
        let p = parse(&osv(&["stlx", "snap", "/bin/game", "--keep", "9"])).unwrap();
        assert_eq!(p.options.keep, 10); // default, not 9
        assert_eq!(p.command, osv(&["/bin/game", "--keep", "9"]));
    }

    #[test]
    fn an_unknown_flag_does_not_lose_the_command() {
        // Regression guard for spec §9: a typo in saved launch options must not
        // permanently stop the game from starting.
        let p = parse(&osv(&["stlx", "snap", "--tpyo", "/bin/echo", "hi"])).unwrap();
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]));
        assert_eq!(p.warnings.len(), 1);
    }

    #[test]
    fn no_mode_argument_is_an_error_not_a_panic() {
        assert!(parse(&osv(&["stlx"])).is_err());
    }

    #[test]
    fn a_bare_command_means_inspect() {
        // The shortest thing to paste into launch options.
        let p = parse(&osv(&["stlx", "/bin/echo", "hi"])).unwrap();
        assert_eq!(p.mode, "inspect");
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]));
    }

    #[test]
    fn a_bare_command_may_be_preceded_by_flags() {
        let p = parse(&osv(&["stlx", "--no-redact", "/bin/echo", "hi"])).unwrap();
        assert_eq!(p.mode, "inspect");
        assert!(!p.options.redact);
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]));
    }

    #[test]
    fn a_misspelled_mode_is_an_error_not_an_executable() {
        // The dangerous case: treating this as a bare command would try to
        // exec `isnpect`, and a typo saved in launch options would break that
        // game's launch permanently (spec §9).
        let err = parse(&osv(&["stlx", "isnpect", "/bin/echo"])).unwrap_err();
        assert!(err.contains("isnpect"), "{err}");
    }

    #[test]
    fn wait_vr_takes_an_optional_duration() {
        let bare = parse(&osv(&["stlx", "--wait-vr", "/bin/game"])).unwrap();
        assert_eq!(bare.options.wait_vr, Some(DEFAULT_WAIT_VR_SECS));
        assert_eq!(bare.command, osv(&["/bin/game"]));

        let timed = parse(&osv(&["stlx", "--wait-vr", "30", "/bin/game"])).unwrap();
        assert_eq!(timed.options.wait_vr, Some(30));
        assert_eq!(timed.command, osv(&["/bin/game"]));
    }

    #[test]
    fn no_gate_unless_asked_for() {
        let o = parse(&osv(&["stlx", "/bin/game"])).unwrap().options;
        assert_eq!(o.wait_vr, None);
        assert_eq!(o.wait_input, None);
    }

    #[test]
    fn wait_module_needs_a_name_and_says_so_rather_than_guessing() {
        // There is no sensible default module, and guessing one would hold a
        // launch on something nobody asked for.
        let named =
            parse(&osv(&["stlx", "--wait-module", "hid_logitech_new", "/bin/game"])).unwrap();
        assert_eq!(
            named.options.wait_module,
            Some((DEFAULT_WAIT_VR_SECS, "hid_logitech_new".to_string()))
        );
        assert_eq!(named.command, osv(&["/bin/game"]), "the game survives the flag");

        let bare = parse(&osv(&["stlx", "--wait-module", "/bin/game"])).unwrap();
        assert_eq!(bare.options.wait_module, None);
        assert!(bare.warnings.iter().any(|w| w.contains("module name")), "{:?}", bare.warnings);
        assert_eq!(bare.command, osv(&["/bin/game"]), "and so does the launch");
    }

    #[test]
    fn wait_input_takes_a_duration_or_a_device_name() {
        let any = parse(&osv(&["stlx", "--wait-input", "/bin/game"])).unwrap();
        assert_eq!(any.options.wait_input, Some((DEFAULT_WAIT_VR_SECS, None)));
        assert_eq!(any.command, osv(&["/bin/game"]));

        let timed = parse(&osv(&["stlx", "--wait-input", "45", "/bin/game"])).unwrap();
        assert_eq!(timed.options.wait_input, Some((45, None)));

        // Waiting for one specific wheel rather than any controller.
        let named = parse(&osv(&["stlx", "--wait-input", "Logitech", "/bin/game"])).unwrap();
        assert_eq!(named.options.wait_input, Some((DEFAULT_WAIT_VR_SECS, Some("Logitech".into()))));
        assert_eq!(named.command, osv(&["/bin/game"]));
    }

    #[test]
    fn a_relative_path_also_counts_as_a_bare_command() {
        let p = parse(&osv(&["stlx", "./game.sh"])).unwrap();
        assert_eq!(p.mode, "inspect");
    }

    /// A stated environment, so none of the tests below depend on the machine
    /// running them.
    fn env(home: &str, path: &str) -> Env {
        Env { home: Some(OsString::from(home)), path: Some(OsString::from(path)) }
    }

    /// A directory holding one executable, for the `PATH` tests.
    fn path_with(label: &str, name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("stlx-cli-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    #[test]
    fn a_wrapper_keeps_its_own_arguments() {
        // `stlx ~/bin/wrapper --arg1 val1 %command%`: everything from the
        // wrapper on is the command, including flags that look like ours.
        let p = parse_with(
            &osv(&["stlx", "/opt/wrapper", "--arg1", "val1", "/game.exe", "-windowed"]),
            &env("/home/ada", "/usr/bin"),
        )
        .unwrap();
        assert_eq!(p.mode, "inspect");
        assert_eq!(p.command, osv(&["/opt/wrapper", "--arg1", "val1", "/game.exe", "-windowed"]));
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    }

    #[test]
    fn a_tilde_is_expanded_because_steam_will_not_do_it() {
        // Steam does not put launch options through a shell. Before this the
        // bare form was rejected as "unknown mode '~/…'" and the game never
        // started — a refusal to launch dressed as a usage error.
        let p = parse_with(
            &osv(&["stlx", "~/bin/wrapper", "--arg1", "val1", "/game.exe"]),
            &env("/home/ada", "/usr/bin"),
        )
        .unwrap();
        assert_eq!(p.mode, "inspect");
        assert_eq!(p.command, osv(&["/home/ada/bin/wrapper", "--arg1", "val1", "/game.exe"]));
    }

    #[test]
    fn only_the_executable_loses_its_tilde() {
        // The game's own arguments stay verbatim: nothing downstream of us is
        // going to resolve them, and a program wanting a literal `~` may have
        // one.
        let p = parse_with(
            &osv(&["stlx", "~/wrapper", "--config", "~/game.conf"]),
            &env("/home/ada", "/usr/bin"),
        )
        .unwrap();
        assert_eq!(p.command, osv(&["/home/ada/wrapper", "--config", "~/game.conf"]));
    }

    #[test]
    fn a_tilde_with_no_home_is_left_alone_rather_than_guessed_at() {
        let p = parse_with(
            &osv(&["stlx", "~/wrapper"]),
            &Env { home: None, path: Some(OsString::from("/usr/bin")) },
        )
        .unwrap();
        assert_eq!(p.command, osv(&["~/wrapper"]), "a wrong guess fails somewhere less obvious");
    }

    #[test]
    fn expanding_a_tilde_does_not_double_the_separator() {
        for home in ["/home/ada/", "/"] {
            let p = parse_with(&osv(&["stlx", "~/wrapper"]), &env(home, "/usr/bin")).unwrap();
            let got = p.command[0].to_string_lossy().into_owned();
            assert!(!got.contains("//"), "HOME={home} gave {got}");
            assert!(got.ends_with("/wrapper"), "HOME={home} gave {got}");
        }
    }

    #[test]
    fn a_name_on_path_is_a_command() {
        // The wrapper need not be spelled as a path: `exec` resolves a bare
        // name through PATH, so refusing one here was our own limitation.
        let dir = path_with("on-path", "mywrapper");
        let p = parse_with(
            &osv(&["stlx", "mywrapper", "--arg1", "val1", "/game.exe"]),
            &env("/home/ada", dir.to_str().unwrap()),
        )
        .unwrap();
        assert_eq!(p.mode, "inspect");
        assert_eq!(p.command, osv(&["mywrapper", "--arg1", "val1", "/game.exe"]));
    }

    #[test]
    fn a_misspelled_mode_is_still_an_error_when_path_cannot_answer_for_it() {
        // The other half of the PATH lookup, and the reason it is a lookup
        // rather than a blanket accept (spec §9).
        let dir = path_with("not-on-path", "mywrapper");
        let err = parse_with(
            &osv(&["stlx", "isnpect", "/bin/echo"]),
            &env("/home/ada", dir.to_str().unwrap()),
        )
        .unwrap_err();
        assert!(err.contains("isnpect"), "{err}");
    }

    #[test]
    fn a_file_on_path_that_is_not_executable_is_not_a_command() {
        let dir = path_with("not-exec", "mywrapper");
        std::fs::write(dir.join("readme"), "not a program\n").unwrap();
        let err =
            parse_with(&osv(&["stlx", "readme", "/bin/echo"]), &env("/home/ada", dir.to_str().unwrap()))
                .unwrap_err();
        assert!(err.contains("readme"), "{err}");
    }

    #[test]
    fn a_gate_flag_does_not_swallow_the_command() {
        // Measured before the fix: `--wait-module ./wrapper` took the wrapper
        // as a module name, held the launch on a module that will never load,
        // and left `val1` as the executable — exit 127, game never started.
        let e = env("/home/ada", "/usr/bin");
        for wrapper in ["./wrapper", "~/wrapper", "/opt/wrapper"] {
            let p =
                parse_with(&osv(&["stlx", "--wait-module", wrapper, "--arg1", "val1"]), &e).unwrap();
            assert_eq!(p.options.wait_module, None, "{wrapper} was taken for a module name");
            assert!(p.warnings.iter().any(|w| w.contains("module name")), "{:?}", p.warnings);
            assert!(
                p.command[0].to_string_lossy().ends_with("wrapper"),
                "{wrapper} lost its head: {:?}",
                p.command
            );
        }

        let p = parse_with(&osv(&["stlx", "--wait-input", "./wrapper", "--arg1"]), &e).unwrap();
        assert_eq!(p.options.wait_input, Some((DEFAULT_WAIT_VR_SECS, None)));
        assert_eq!(p.command, osv(&["./wrapper", "--arg1"]));
    }

    #[test]
    fn a_gate_flag_still_takes_a_plain_name() {
        // The regression guard for the fix above: `--wait-input Logitech` is
        // the whole reason the name form exists.
        let e = env("/home/ada", "/usr/bin");
        let p = parse_with(&osv(&["stlx", "--wait-input", "Logitech", "/bin/game"]), &e).unwrap();
        assert_eq!(p.options.wait_input, Some((DEFAULT_WAIT_VR_SECS, Some("Logitech".into()))));

        let p =
            parse_with(&osv(&["stlx", "--wait-module", "hid_logitech_new", "/bin/game"]), &e).unwrap();
        assert_eq!(
            p.options.wait_module,
            Some((DEFAULT_WAIT_VR_SECS, "hid_logitech_new".to_string()))
        );
        assert_eq!(p.command, osv(&["/bin/game"]));
    }
}
