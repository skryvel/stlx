//! Decompose the command Steam handed us into its links.
//!
//! The shape is documented in spec §7.2 and comes from real recordings, not
//! from guesswork:
//!
//! ```text
//! steam-launch-wrapper --
//! reaper SteamLaunch AppId=<id> --
//! <SLR>/_v2-entry-point --verb=waitforexitandrun --
//! [<SLR>/scout-on-soldier-entry-point-v2 --]
//! [<tool>/proton waitforexitandrun]
//! <game> [game args...]
//! ```
//!
//! Every link is classified by the *path* it invokes. `--` separators are
//! consumed rather than emitted.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, EngineError};

pub fn decompose(input: &LaunchInput) -> (Vec<ChainLink>, Vec<EngineError>) {
    let mut errors = Vec::new();
    let mut links: Vec<ChainLink> = Vec::new();
    let mut pending: Option<ChainLink> = None;

    for arg in &input.full_command() {
        // The game binary TERMINATES the chain: everything after it is the
        // game's own arguments, including separators and Windows-style
        // switches. Hades passes nine of these, and they all start with `/`,
        // so without this they would each look like another executable path.
        if pending.as_ref().is_some_and(|l| l.role == "game") {
            pending.as_mut().unwrap().args.push(arg.clone());
            continue;
        }

        if arg == "--" {
            // A separator closes the current link's argument list.
            if let Some(link) = pending.take() {
                links.push(link);
            }
            continue;
        }

        match classify(arg) {
            Some(role) => {
                if let Some(link) = pending.take() {
                    links.push(link);
                }
                pending = Some(ChainLink {
                    version: version_beside(input, arg),
                    role: role.to_string(),
                    path: arg.clone(),
                    args: Vec::new(),
                });
            }
            None => match pending.as_mut() {
                Some(link) => link.args.push(arg.clone()),
                None => {
                    // Something before any recognisable executable.
                    pending = Some(ChainLink {
                        role: "unknown".to_string(),
                        path: arg.clone(),
                        args: Vec::new(),
                        version: None,
                    });
                }
            },
        }
    }

    if let Some(link) = pending.take() {
        links.push(link);
    }

    if links.is_empty() {
        errors.push(EngineError::new("chain", "empty command"));
    } else if links.iter().all(|l| l.role == "unknown") {
        errors.push(EngineError::new("chain", "no recognisable links in the command"));
    }

    (links, errors)
}

/// Classify by filename. Anything that is not a known Steam scaffold link and
/// is not an argument is the game itself.
fn classify(arg: &str) -> Option<&'static str> {
    if !arg.starts_with('/') {
        return None; // an argument, not an executable path
    }

    let name = arg.rsplit('/').next().unwrap_or(arg);

    Some(match name {
        "steam-launch-wrapper" => "steam-launch-wrapper",
        "reaper" => "reaper",
        "_v2-entry-point" => "slr-entry-point",
        n if n.starts_with("scout-on-soldier") => "slr-shim",
        "proton" => "proton",
        // wine is a Windows layer, structurally the same as proton: the game
        // is what it RUNS. Without this the chain stops at wine and every
        // per-executable lookup — MangoHud's config, Mesa's workarounds —
        // asks about wine rather than the game.
        "wine" | "wine64" | "wine-preloader" => "wine",
        n if is_wrapper(n) => "wrapper",
        _ => "game",
    })
}

/// Third-party wrappers that sit in the chain and are not the game.
///
/// **A name list, reluctantly.** Everything else here is classified by
/// structure, and this cannot be: a wrapper is an ordinary executable and the
/// game is "the first thing that is not recognised scaffolding", so without
/// this a `mangohud` in the command becomes the game link — and everything
/// keyed off that link then asks about the wrong program. Measured: MangoHud's
/// own per-game config lookup went looking for `mangohud.conf`.
///
/// Being wrong here is visible and recoverable — a link labelled `game`
/// instead of `wrapper` — which is why a small list beats pretending the
/// question has a structural answer.
fn is_wrapper(name: &str) -> bool {
    const WRAPPERS: &[&str] = &[
        "steamtinkerlaunch",
        "mangohud",
        "mangohud.x86_64",
        "mangohud.x86",
        "gamemoderun",
        "gamescope",
        "strangle",
        "libstrangle",
        "prime-run",
        "switcherooctl",
        "obs-gamecapture",
    ];
    WRAPPERS.iter().any(|w| name.eq_ignore_ascii_case(w))
}

/// Read the tool's own version, from a file beside its binary.
///
/// Never inferred from the path string: a directory called
/// `proton-cachyos-11.0-20260703-slr-x86_64` looks like it encodes a version,
/// but the file is the only source that actually is one (spec §7).
///
/// Two formats, because the two kinds of tool disagree:
///
/// - Proton ships `version`, a single line ("1784681208 cachyos-11.0-…").
/// - The Steam Linux Runtime ships **no `version` file at all** — it has
///   `VERSIONS.txt`, a tab-separated table whose `depot` row is the number.
///
/// `toolmanifest.vdf` is deliberately NOT consulted: it is a launch manifest,
/// not a version, and its first line is the comment `// Generated file, do not
/// edit` — which an earlier version of this function happily reported as the
/// runtime's version.
fn version_beside(input: &LaunchInput, exe_path: &str) -> Option<String> {
    let dir = std::path::Path::new(exe_path).parent()?;
    let rooted = input.resolve(dir);

    if let Ok(text) = std::fs::read_to_string(rooted.join("version"))
        && let Some(line) = text.lines().map(str::trim).find(|l| is_content(l))
    {
        return Some(line.to_string());
    }

    if let Ok(text) = std::fs::read_to_string(rooted.join("VERSIONS.txt")) {
        for line in text.lines().filter(|l| is_content(l)) {
            let mut fields = line.split('\t').filter(|f| !f.is_empty());
            if fields.next() == Some("depot")
                && let Some(version) = fields.next()
            {
                return Some(version.trim().to_string());
            }
        }
    }

    None
}

/// Blank lines and comments carry no version.
fn is_content(line: &str) -> bool {
    !line.is_empty() && !line.starts_with("//") && !line.starts_with('#')
}

#[cfg(test)]
mod wrapper_tests {
    use super::*;

    #[test]
    fn a_wrapper_is_not_mistaken_for_the_game() {
        // Found via MangoHud: with only steamtinkerlaunch special-cased, a
        // `mangohud` in the command became the game link, so its own per-game
        // config lookup went looking for `mangohud.conf`. Everything keyed off
        // the game link asked about the wrong program.
        for w in ["mangohud", "gamemoderun", "gamescope", "MangoHud", "prime-run"] {
            assert_eq!(classify(&format!("/usr/bin/{w}")), Some("wrapper"), "{w}");
        }
    }

    #[test]
    fn an_actual_game_is_still_the_game() {
        assert_eq!(classify("/games/AoE2DE/AoE2DE_s.exe"), Some("game"));
        assert_eq!(classify("/games/native-binary"), Some("game"));
    }
}

#[cfg(test)]
mod wine_tests {
    use super::*;

    #[test]
    fn wine_is_a_windows_layer_and_the_exe_after_it_is_the_game() {
        // Lutris runs `wine Game.exe`. Treating wine as the game hid the
        // executable and pointed every per-game lookup at wine.
        assert_eq!(classify("/usr/bin/wine"), Some("wine"));
        assert_eq!(classify("/usr/bin/wine64"), Some("wine"));
        assert_eq!(classify("/games/dx/DeusEx.exe"), Some("game"));
    }
}
