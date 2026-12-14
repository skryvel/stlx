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
//! Launch options may put links in FRONT of that, and often do:
//!
//! ```text
//! [wrapper [wrapper args...]]          <- `stlx ~/bin/wrapper --arg1 val1 %command%`
//! steam-launch-wrapper --
//! ...
//! ```
//!
//! Every link is classified by the *path* it invokes, and by whether it comes
//! before or after Steam's scaffolding — the game can only be after it. `--`
//! separators are consumed rather than emitted.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, EngineError};

pub fn decompose(input: &LaunchInput) -> (Vec<ChainLink>, Vec<EngineError>) {
    let mut errors = Vec::new();
    let mut links: Vec<ChainLink> = Vec::new();
    let mut pending: Option<ChainLink> = None;

    let full = input.full_command();
    // Where Steam's own scaffolding begins. Anything in FRONT of it was put
    // there by whoever wrote the launch options — `stlx gamescope %command%`
    // — and cannot be the game, because the game is what that scaffolding
    // goes on to run. Without this a wrapper nobody had name-listed was
    // classified `game`, and since a game link TERMINATES the chain it
    // swallowed the entire real launch as its own arguments: one link, no
    // proton, no game, and every per-executable lookup asking about the
    // wrapper. No fixture caught it — the only wrapper recorded so far
    // (`stl-in-chain`) sits *after* the reaper, in the compat tool's slot.
    //
    // The LAST scaffold link, not the first, because a wrapper does not always
    // sit at the very front. A wrapper from CONFIG is prepended by `apply` to
    // whatever the command has become — and after a relocation that is the
    // tail, so the wrapper lands between the reaper and the runtime rather
    // than ahead of `steam-launch-wrapper`. Asking for the first scaffold link
    // would put it on the wrong side and call it the game. The name list
    // covers `gamemoderun` and friends, but config takes any program at all.
    let scaffold = full.iter().rposition(|a| is_scaffold(a));

    for (i, arg) in full.iter().enumerate() {
        let before_scaffold = scaffold.is_some_and(|s| i < s);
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

        match classify(arg, before_scaffold) {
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

/// Steam's own links — the ones whose presence proves the game is still ahead.
///
/// Used only to find where the launch options stop and Steam begins, so it
/// asks the position-independent question and passes `false`.
fn is_scaffold(arg: &str) -> bool {
    matches!(
        classify(arg, false),
        Some(
            "steam-launch-wrapper"
                | "reaper"
                | "slr-entry-point"
                | "slr-shim"
                | "proton"
                | "wine"
        )
    )
}

/// Classify by filename. Anything that is not a known Steam scaffold link and
/// is not an argument is the game itself — unless it sits in front of the
/// scaffolding, where the game cannot be.
fn classify(arg: &str, before_scaffold: bool) -> Option<&'static str> {
    let name = arg.rsplit('/').next().unwrap_or(arg);

    if !arg.starts_with('/') {
        // A bare word is an argument: there is nothing in `val1` to tell it
        // from a program, and guessing would make a wrapper's own arguments
        // into links. The exception is a wrapper we already know by name,
        // because `stlx gamescope mangohud %command%` spells them unqualified
        // and both are then resolved through PATH.
        return (before_scaffold && is_wrapper(name)).then_some("wrapper");
    }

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
        // Unrecognised, but still in front of Steam's scaffolding: somebody's
        // own wrapper, named in the launch options. This is the case the name
        // list below can never cover, and calling it the game is what ended
        // the chain on its first link.
        _ if before_scaffold => "wrapper",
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
///
/// It carries less than it used to. A wrapper in FRONT of Steam's scaffolding
/// is now recognised by position, so this list is needed only for two cases it
/// cannot reach: a wrapper named bare rather than by path, and one sitting
/// *after* the scaffolding in the compat tool's slot, as `steamtinkerlaunch`
/// does in the `stl-in-chain` fixture.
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
    // A bare name (`gamemoderun`, a wrapper from config) or a relative path
    // has no directory to look beside; only an absolute path does.
    if !exe_path.starts_with('/') {
        return None;
    }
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
            assert_eq!(classify(&format!("/usr/bin/{w}"), false), Some("wrapper"), "{w}");
        }
    }

    #[test]
    fn an_actual_game_is_still_the_game() {
        assert_eq!(classify("/games/AoE2DE/AoE2DE_s.exe", false), Some("game"));
        assert_eq!(classify("/games/native-binary", false), Some("game"));
    }
}

#[cfg(test)]
mod own_wrapper_tests {
    use super::*;

    /// A launch with no machine behind it: `fs_root` points nowhere, so
    /// `version_beside` reads nothing and the roles are all that is asserted.
    fn input_with(args: &[&str]) -> LaunchInput {
        let command: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        LaunchInput {
            command_os: command.iter().map(std::ffi::OsString::from).collect(),
            command,
            head: Vec::new(),
            command_lossy: false,
            redact: true,
            env: Default::default(),
            steam_root: std::path::PathBuf::from("/steam"),
            state_root: std::path::PathBuf::from("/state"),
            fs_root: std::path::PathBuf::from("/stlx-no-such-root"),
            cwd: None,
        }
    }

    /// `stlx ~/bin/wrapper --arg1 val1 %command%`, as Steam hands it over.
    fn with_own_wrapper() -> LaunchInput {
        input_with(&[
            "/home/ada/bin/wrapper",
            "--arg1",
            "val1",
            "/steam/ubuntu12_32/steam-launch-wrapper",
            "--",
            "/steam/ubuntu12_32/reaper",
            "SteamLaunch",
            "AppId=813780",
            "--",
            "/tools/proton-cachyos/proton",
            "waitforexitandrun",
            "/games/AoE2DE/AoE2DE_s.exe",
            "SKIPINTRO",
        ])
    }

    #[test]
    fn a_wrapper_of_ones_own_does_not_swallow_the_whole_launch() {
        // The bug this exists for: `wrapper` was not on the name list, so it
        // classified as `game`, and a game link terminates the chain. The
        // result was ONE link whose arguments were the entire real launch —
        // no proton, no game, and the report keyed to the wrong executable.
        let (chain, errors) = decompose(&with_own_wrapper());

        let roles: Vec<&str> = chain.iter().map(|l| l.role.as_str()).collect();
        assert_eq!(roles, ["wrapper", "steam-launch-wrapper", "reaper", "proton", "game"]);

        let wrapper = &chain[0];
        assert_eq!(wrapper.path, "/home/ada/bin/wrapper");
        assert_eq!(wrapper.args, ["--arg1", "val1"], "its own arguments stay with it");

        let game = chain.iter().find(|l| l.role == "game").unwrap();
        assert_eq!(game.path, "/games/AoE2DE/AoE2DE_s.exe");
        assert_eq!(game.args, ["SKIPINTRO"]);

        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn straight_proton_drops_the_wrapper_along_with_steams_bookkeeping() {
        // The same shape defeated `skip_while`, which stopped on the wrapper
        // and so kept the reaper in the command offered as "run it without
        // Steam".
        let (commands, _) = crate::engine::commands::derive(&with_own_wrapper());
        let straight = commands.straight_proton.expect("a proton launch reconstructs");
        assert!(!straight.contains("reaper"), "{straight}");
        assert!(!straight.contains("steam-launch-wrapper"), "{straight}");
        assert!(!straight.contains("/home/ada/bin/wrapper"), "{straight}");
        assert!(straight.starts_with("/tools/proton-cachyos/proton"), "{straight}");
        // Dropped rather than rerun, so what is left reconstructs faithfully.
        assert!(!commands.approximate, "the wrapper is not in the reconstruction");
    }

    #[test]
    fn a_wrapper_between_the_reaper_and_the_runtime_is_still_a_wrapper() {
        // Where a wrapper from CONFIG ends up: `apply` prepends it to the
        // command, and after a relocation that command is the tail, so it sits
        // BETWEEN the reaper and the runtime rather than at the very front.
        // Asking for the first scaffold link instead of the last put it on the
        // wrong side and called it the game, with the same swallowing. The
        // name list does not save this one — config takes any program.
        let (chain, _) = decompose(&input_with(&[
            "/steam/ubuntu12_32/steam-launch-wrapper",
            "--",
            "/steam/ubuntu12_32/reaper",
            "SteamLaunch",
            "AppId=813780",
            "--",
            "/home/ada/bin/wrapper",
            "--arg1",
            "val1",
            "/tools/proton-cachyos/proton",
            "waitforexitandrun",
            "/games/AoE2DE/AoE2DE_s.exe",
        ]));
        let roles: Vec<&str> = chain.iter().map(|l| l.role.as_str()).collect();
        assert_eq!(roles, ["steam-launch-wrapper", "reaper", "wrapper", "proton", "game"]);

        let wrapper = chain.iter().find(|l| l.role == "wrapper").unwrap();
        assert_eq!(wrapper.path, "/home/ada/bin/wrapper");
        assert_eq!(wrapper.args, ["--arg1", "val1"]);
    }

    #[test]
    fn position_decides_where_the_name_list_cannot() {
        // In front of Steam's scaffolding nothing unrecognised can be the
        // game; behind it, the old answer still holds.
        assert_eq!(classify("/home/ada/bin/wrapper", true), Some("wrapper"));
        assert_eq!(classify("/home/ada/bin/wrapper", false), Some("game"));
    }

    #[test]
    fn a_known_wrapper_may_be_named_bare() {
        // `stlx gamescope mangohud %command%` — resolved through PATH, so
        // there is no leading slash to classify on.
        for w in ["gamescope", "mangohud", "gamemoderun"] {
            assert_eq!(classify(w, true), Some("wrapper"), "{w}");
        }
        // A bare word that is not a known wrapper stays an argument: nothing
        // distinguishes `val1` from a program name.
        assert_eq!(classify("val1", true), None);
        assert_eq!(classify("waitforexitandrun", false), None);
    }

    #[test]
    fn a_launch_with_no_steam_scaffolding_is_unchanged() {
        // Lutris: wine is itself scaffolding, so the exe after it is the game.
        let (chain, _) = decompose(&input_with(&["/usr/bin/wine", "/games/dx/DeusEx.exe"]));
        let roles: Vec<&str> = chain.iter().map(|l| l.role.as_str()).collect();
        assert_eq!(roles, ["wine", "game"]);

        // A native binary has no scaffolding at all, so there is no position
        // to reason from and the first executable is still the game.
        let (chain, _) = decompose(&input_with(&["/games/native-binary", "--fullscreen"]));
        assert_eq!(chain.len(), 1);
        assert_eq!(chain[0].role, "game");
        assert_eq!(chain[0].args, ["--fullscreen"]);
    }
}

#[cfg(test)]
mod wine_tests {
    use super::*;

    #[test]
    fn wine_is_a_windows_layer_and_the_exe_after_it_is_the_game() {
        // Lutris runs `wine Game.exe`. Treating wine as the game hid the
        // executable and pointed every per-game lookup at wine.
        assert_eq!(classify("/usr/bin/wine", false), Some("wine"));
        assert_eq!(classify("/usr/bin/wine64", false), Some("wine"));
        assert_eq!(classify("/games/dx/DeusEx.exe", false), Some("game"));
    }
}
