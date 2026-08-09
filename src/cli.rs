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

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    /// Redact secrets at capture. Cleared by `--no-redact`.
    pub redact: bool,
    /// Snapshots retained per appid.
    pub keep: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options { redact: true, keep: DEFAULT_KEEP }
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
    let mode = match argv.get(1) {
        Some(m) => m.to_string_lossy().into_owned(),
        None => return Err("no mode given".to_string()),
    };

    let mut options = Options::default();
    let mut warnings = Vec::new();
    let mut i = 2;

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

#[cfg(test)]
mod tests {
    use super::*;

    /// Test helper: build an OsString argv from string literals.
    fn osv(args: &[&str]) -> Vec<std::ffi::OsString> {
        args.iter().map(std::ffi::OsString::from).collect()
    }

    #[test]
    fn splits_mode_flags_and_command() {
        let p = parse(&osv(&["stlx", "snap", "/bin/echo", "hi"])).unwrap();
        assert_eq!(p.mode, "snap");
        assert!(p.options.redact);
        assert_eq!(p.command, osv(&["/bin/echo", "hi"]));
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
}
