//! Commands you can actually run: what Steam ran, and useful equivalents.

use crate::engine::input::LaunchInput;
use crate::snapshot::{Commands, EngineError};

pub fn derive(input: &LaunchInput) -> (Commands, Vec<EngineError>) {
    let mut errors = Vec::new();
    let (chain, _) = crate::engine::chain::decompose(input);

    // Everything from the runtime entry point onward. `steam-launch-wrapper`
    // and `reaper` are Steam's own process bookkeeping and are meaningless
    // outside it.
    //
    // Found by locating the scaffolding rather than by skipping from the
    // front, because a wrapper named in the launch options sits IN FRONT of
    // `steam-launch-wrapper`: a plain `skip_while` stopped on that wrapper and
    // then kept Steam's bookkeeping, so the one command offered as "run this
    // without Steam" still had the reaper in it. A launch with no scaffolding
    // at all — Lutris, a native binary — keeps the whole chain, as before.
    let first_real = chain
        .iter()
        .position(|l| matches!(l.role.as_str(), "steam-launch-wrapper" | "reaper"))
        .map(|slw| {
            chain[slw..]
                .iter()
                .position(|l| !matches!(l.role.as_str(), "steam-launch-wrapper" | "reaper"))
                .map_or(chain.len(), |offset| slw + offset)
        })
        .unwrap_or(0);
    let reconstructable: Vec<&crate::snapshot::ChainLink> = chain[first_real..].iter().collect();

    let straight_proton = if reconstructable.is_empty() {
        None
    } else {
        let mut parts = Vec::new();
        for link in &reconstructable {
            parts.push(quote(&link.path));
            parts.extend(link.args.iter().map(|a| quote(a)));
        }
        Some(parts.join(" "))
    };

    // Reconstruction is VERIFIED (spec §14.2, resolved 2026-08-09; see
    // dev-docs/spikes/2026-08-09-reconstruction.md). Re-entering the Steam
    // Linux Runtime container and running an arbitrary command inside the
    // prefix works, with the recorded environment replayed verbatim — proven
    // by a file written from inside wine.
    //
    // The one shape still not reconstructable is a chain with a third-party
    // wrapper: rerunning it just reruns the wrapper, which then makes its own
    // choices (spec §7.2). That is not an approximation, it is a different
    // thing, so say so — but only of a wrapper that is actually IN the
    // reconstructed command. One named in the launch options has just been
    // dropped along with the reaper, so warning about it would be orange text
    // about nothing, which is what teaches people to ignore orange text.
    if straight_proton.is_some()
        && let Some(wrapper) = reconstructable.iter().find(|l| l.role == "wrapper")
    {
        let name = wrapper.path.rsplit('/').next().unwrap_or(&wrapper.path);
        errors.push(EngineError::new(
            "commands",
            format!(
                "straight_proton reruns {name}, which selects its own Windows layer; \
                 it does not reproduce this launch's configuration"
            ),
        ));
    }

    let shell_into_prefix = input.env.get("STEAM_COMPAT_DATA_PATH").map(|compat| {
        let pfx = format!("{}/pfx", compat.trim_end_matches('/'));
        match chain.iter().find(|l| l.role == "proton") {
            Some(proton) => {
                let dir = std::path::Path::new(&proton.path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("WINEPREFIX={} {}/files/bin/wine winecfg", quote(&pfx), quote(&dir))
            }
            // No Proton in this launch, so there is no bundled wine to point
            // at. The system one may not match the prefix; flag it rather
            // than pretending.
            None => format!(
                "WINEPREFIX={} wine winecfg  # no Proton in this launch; system wine may differ",
                quote(&pfx)
            ),
        }
    });

    // Container re-entry is verified, so a plain Steam chain reconstructs
    // faithfully. Only a wrapped chain is approximate — and only when the
    // wrapper survives into the reconstruction, which a leading one does not.
    let approximate = reconstructable.iter().any(|l| l.role == "wrapper");

    let commands = Commands {
        original: input.full_command(),
        straight_proton,
        shell_into_prefix,
        approximate,
    };

    (commands, errors)
}

/// `command` with the variables it needs in front, ready to paste into a
/// terminal. Returns the command and how many secrets were left out.
///
/// **Which variables: what this launch has that a terminal does not.** That
/// is everything config, the launch options and Steam set, plus inherited
/// variables in a namespace stlx knows changes how a game runs — the
/// `hints::DOCS` prefixes: `SDL_`, `PROTON_`, `DXVK_`, `MESA_` and the rest.
/// Steam's client sets `SDL_GAMECONTROLLER_IGNORE_DEVICES` and friends in its
/// own environment, so to the snapshot they are inherited, and a rule that
/// took origins alone would drop exactly the ones that matter. What is left
/// out is the desktop session — `PATH`, `DISPLAY`, your shell's own — which
/// the terminal you paste into already has, and fresher than a recording.
///
/// **Secrets are left out, not pasted as `REDACTED`.** A placeholder is a
/// value, and a wrong one; a missing variable at least fails honestly.
///
/// One variable a line, ending in `\`, which sh, bash and fish all read as
/// one command — 30 variables on one line is a command nobody can check.
pub fn with_env(env: &[crate::snapshot::EnvVar], command: &str) -> (String, usize) {
    let mut secrets = 0;
    let mut lines = vec!["env".to_string()];
    for v in env {
        let wanted = v.origin != "inherited" || crate::hints::docs_for(&v.key).is_some();
        if !wanted {
            continue;
        }
        if v.redacted {
            secrets += 1;
            continue;
        }
        lines.push(format!("  {}={}", v.key, quote(&v.value)));
    }
    lines.push(format!("  {command}"));
    let mut text = lines.join(" \\\n");
    // A comment line above the command, not a label beside it, so it travels
    // with the copy: the person pasting is the one who needs to know.
    if secrets > 0 {
        let s = if secrets == 1 { "" } else { "s" };
        text = format!("# {secrets} secret variable{s} left out; add by hand if the game needs them\n{text}");
    }
    (text, secrets)
}

/// Single-quote for a POSIX shell when the value is not obviously safe.
///
/// Shared with `crate::trace`, so a command in the log and the same command in
/// the report are spelled identically.
pub(crate) fn quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:+,@".contains(c));
    if safe { s.to_string() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::EnvVar;

    fn var(key: &str, value: &str, origin: &str, redacted: bool) -> EnvVar {
        EnvVar { key: key.into(), value: value.into(), origin: origin.into(), redacted }
    }

    #[test]
    fn the_launch_keeps_what_a_terminal_lacks_and_drops_the_session() {
        let env = [
            var("PATH", "/usr/bin", "inherited", false),
            var("DISPLAY", ":0", "inherited", false),
            var("SDL_GAMECONTROLLER_IGNORE_DEVICES", "0x28de/0x1002,0x044f/0xb687", "inherited", false),
            var("SteamAppId", "2694490", "steam", false),
            var("PROTON_LOG", "1", "config-game", false),
            var("MANGOHUD_CONFIG", "fps_limit=60,position=top-left", "config-game", false),
            var("STEAMVIDEOTOKEN", "REDACTED", "inherited", true),
            var("MY_API_KEY", "REDACTED", "launch-options", true),
        ];
        let (text, secrets) = with_env(&env[..6], "/srt/_v2-entry-point -- proton run Game.exe");
        assert_eq!(
            text,
            "env \\\n  SDL_GAMECONTROLLER_IGNORE_DEVICES=0x28de/0x1002,0x044f/0xb687 \\\n  SteamAppId=2694490 \\\n  \
             PROTON_LOG=1 \\\n  MANGOHUD_CONFIG=fps_limit=60,position=top-left \\\n  \
             /srt/_v2-entry-point -- proton run Game.exe"
        );
        assert_eq!(secrets, 0);
        let (text, secrets) = with_env(&env[6..], "game");
        assert_eq!(secrets, 1, "the launch-options secret is left out and counted");
        assert!(text.starts_with("# 1 secret variable left out"), "{text}");
    }
}
