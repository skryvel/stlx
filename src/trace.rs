//! What stlx is about to run, said out loud.
//!
//! stlx sits inside `%command%`, so this lands in Steam's console log — the
//! place every existing bug report already tells people to look (see
//! `run_once`, which tees the game's own output back out for the same
//! reason). It is the only thing that can answer "did my wrapper actually
//! run, and with what", which took a snapshot and a chain walk to answer
//! once already.
//!
//! **One line per process actually started, not a stream.** A launch prints a
//! handful: the relocation behind the reaper, the game itself, anything
//! started beside it. Tracing more than that would be noise in a log people
//! read for other reasons, and noise is what teaches people to stop reading.
//!
//! Every line is scrubbed with the snapshot's own rule. A secret set in launch
//! options lands in argv as well as the environment, and spec §8 promises a
//! report is safe to paste with no post-processing — a trace that printed the
//! secret would quietly undo that promise in a different file.

use std::ffi::OsStr;

/// Say what is about to run, and what step of the launch it is.
///
/// Hands the line back so a caller with a second home for it — the watch
/// window's log pane — shows the identical text rather than assembling its
/// own nearly-right version.
pub fn command(step: &str, command: &[impl AsRef<OsStr>]) -> String {
    let line = format!("stlx: {step}: {}", render(command));
    eprintln!("{line}");
    line
}

/// The same line, without printing it.
///
/// Separate so that anything with somewhere better to put it — a window, a
/// report — gets the identical, identically scrubbed text rather than its own
/// nearly-right version.
pub fn render(command: &[impl AsRef<OsStr>]) -> String {
    command
        .iter()
        .map(|a| crate::engine::commands::quote(&scrub(&a.as_ref().to_string_lossy())))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Replace any secret this process's environment names.
fn scrub(arg: &str) -> String {
    let mut out = arg.to_string();
    for secret in secrets() {
        if out.contains(secret.as_str()) {
            out = out.replace(secret.as_str(), crate::engine::redact::PLACEHOLDER);
        }
    }
    out
}

/// The secret values in this process's environment, found once.
///
/// `vars_os`, never `vars`: the `String` variant PANICS on non-UTF-8, and a
/// panic here would abort a launch to print a log line — precisely the trade
/// spec §9 forbids.
fn secrets() -> &'static [String] {
    static SECRETS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    SECRETS.get_or_init(|| {
        std::env::vars_os()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .filter(|(k, v)| !v.is_empty() && crate::engine::redact::is_secret_key(k))
            .map(|(_, v)| v)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_argument_with_a_space_stays_one_argument() {
        // Real launch: the game lives in `common/Automobilista 2/`, and an
        // unquoted trace of it reads as two arguments.
        let line = render(&["/games/Automobilista 2/AMS2.exe", "-windowed"]);
        assert_eq!(line, "'/games/Automobilista 2/AMS2.exe' -windowed");
    }

    #[test]
    fn a_plain_command_is_not_dressed_up() {
        assert_eq!(render(&["/usr/bin/proton", "waitforexitandrun"]), "/usr/bin/proton waitforexitandrun");
    }

    #[test]
    fn os_strings_and_strings_are_both_accepted() {
        // The launch path carries `OsString`; the tools started beside the
        // game are configured as `String`.
        let os = vec![std::ffi::OsString::from("/bin/echo")];
        let owned = vec!["/bin/echo".to_string()];
        assert_eq!(render(&os), render(&owned));
    }
}
