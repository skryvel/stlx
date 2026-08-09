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

    for arg in &input.command {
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
        // A third-party wrapper such as SteamTinkerLaunch sits in the chain
        // like any other executable; it is still not the game.
        n if n.eq_ignore_ascii_case("steamtinkerlaunch") => "wrapper",
        _ => "game",
    })
}

/// Read the tool's own version file, beside its binary.
///
/// Never inferred from the path string: a directory called
/// `proton-cachyos-11.0-20260703-slr-x86_64` looks like it encodes a version,
/// but the file is the only source that actually is one (spec §7).
fn version_beside(input: &LaunchInput, exe_path: &str) -> Option<String> {
    let dir = std::path::Path::new(exe_path).parent()?;
    let rooted = input.resolve(dir);

    for candidate in ["version", "toolmanifest.vdf"] {
        if let Ok(text) = std::fs::read_to_string(rooted.join(candidate)) {
            let line = text.lines().next().unwrap_or("").trim();
            if !line.is_empty() {
                return Some(line.to_string());
            }
        }
    }
    None
}
