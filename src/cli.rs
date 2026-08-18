//! Argument handling.
//!
//! Deliberately hand-rolled rather than a parser crate: the game's command is
//! passed through verbatim, and a parser that could reject, reorder or
//! normalise it is a liability in the launch path.
//!
//! This module exists because getting the argv offset wrong is not a cosmetic
//! bug — it makes a flag the executable, `exec` fails, and the game never
//! starts. Nothing else may compute an offset (spec §9).

use std::ffi::{OsStr, OsString};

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
    let first = match argv.get(1) {
        Some(m) => m.to_string_lossy().into_owned(),
        None => return Err("no mode given".to_string()),
    };

    // `stlx %command%` means inspect: it is the shortest thing to paste into
    // launch options and the one people reach for first.
    //
    // Bare mode requires the argument to LOOK like a command — an absolute or
    // relative path, or one of our flags. Accepting anything unrecognised
    // would turn `stlx isnpect %command%` into an attempt to exec `isnpect`,
    // and a typo saved in launch options would permanently stop that game
    // from starting (spec §9). A bad mode name stays a usage error.
    // Asking for help is not a launch, and must not be mistaken for one: as a
    // bare argument starting with `--` it used to be read as a command, and
    // the answer was "inspect needs a command to run" followed by the usage.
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
    } else if looks_like_command(&first) {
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
                    Some(next) if !next.starts_with("--") && !next.starts_with('/') => {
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
                    Some(name) if !name.starts_with("--") && !name.starts_with('/') => {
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

    Ok(Parsed { mode, options, command: argv[i..].to_vec(), warnings })
}

fn starts_with_dashdash(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"--")
}

pub const MODES: &[&str] =
    &["snap", "inspect", "last", "diff", "prefix", "tools", "games", "bundle", "help", "controller"];

/// Does this argument look like the start of a command rather than a typo?
///
/// `%command%` always expands to an absolute path, so requiring a path (or one
/// of our own flags) costs real users nothing and keeps a misspelled mode from
/// being run as an executable.
fn looks_like_command(arg: &str) -> bool {
    arg.starts_with('/') || arg.starts_with("./") || arg.starts_with("--")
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
}
