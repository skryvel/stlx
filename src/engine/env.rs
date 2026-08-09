//! Every environment variable, with where it came from.
//!
//! Provenance is the valuable part and the reason §7.1 exception 1 exists. It
//! is also the part that must never guess: with no launch-options string
//! available, a non-Steam variable is `unknown`, not `inherited`.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, EnvVar};

pub fn collect(
    input: &LaunchInput,
    launch_options: Option<&str>,
) -> (Vec<EnvVar>, Vec<EngineError>) {
    let named = launch_options.map(keys_assigned_in);

    let vars = input
        .env
        .iter()
        .map(|(key, value)| EnvVar {
            origin: origin_of(key, named.as_ref()).to_string(),
            key: key.clone(),
            value: value.clone(),
            redacted: false, // redact.rs runs last and sets this
        })
        .collect();

    (vars, Vec::new())
}

fn origin_of(key: &str, named: Option<&Vec<String>>) -> &'static str {
    if named.is_some_and(|n| n.iter().any(|k| k == key)) {
        return "launch-options";
    }
    if is_steams_own(key) {
        return "steam";
    }
    match named {
        // We know the launch options, and this key is not in them.
        Some(_) => "inherited",
        // We do not know the launch options, so we cannot tell an inherited
        // variable from one the user set. Say so.
        None => "unknown",
    }
}

fn is_steams_own(key: &str) -> bool {
    key.starts_with("STEAM_") || key.starts_with("Steam") || key == "SDL_VIDEODRIVER"
}

/// Keys assigned at the front of a launch-options string.
///
/// Steam expands `VAR=value %command%` by applying the assignments to the
/// environment, so only leading `KEY=` tokens count — an assignment appearing
/// after `%command%` is an argument to the game, not an environment variable.
fn keys_assigned_in(launch_options: &str) -> Vec<String> {
    let mut keys = Vec::new();

    for token in launch_options.split_whitespace() {
        if token.starts_with('%') {
            break; // reached %command% / %appcommand%
        }
        let Some((key, _)) = token.split_once('=') else {
            // A bare token before %command% is a wrapper path, not an
            // assignment; assignments may still follow it.
            continue;
        };
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            keys.push(key.to_string());
        }
    }

    keys
}

#[cfg(test)]
mod tests {
    use super::keys_assigned_in;

    #[test]
    fn reads_assignments_before_the_command_placeholder() {
        let opts = r#"PROTON_LOG=1 RUST_LOG="xrizer=all,trace" /path/wrapper.sh  %command%"#;
        assert_eq!(keys_assigned_in(opts), vec!["PROTON_LOG", "RUST_LOG"]);
    }

    #[test]
    fn ignores_tokens_after_the_placeholder() {
        // `SKIPINTRO` and any `FOO=bar` after %command% go to the game.
        assert_eq!(keys_assigned_in("/path/wrapper.sh %command% FOO=bar"), Vec::<String>::new());
    }

    #[test]
    fn tolerates_the_appcommand_variant() {
        assert_eq!(keys_assigned_in("VKD3D_CONFIG=no_upload_hvv %appcommand%"),
                   vec!["VKD3D_CONFIG"]);
    }
}
