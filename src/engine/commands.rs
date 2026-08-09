//! Commands you can actually run: what Steam ran, and useful equivalents.

use crate::engine::input::LaunchInput;
use crate::snapshot::{Commands, EngineError};

pub fn derive(input: &LaunchInput) -> (Commands, Vec<EngineError>) {
    let mut errors = Vec::new();
    let (chain, _) = crate::engine::chain::decompose(input);

    // Everything from the runtime entry point onward. `steam-launch-wrapper`
    // and `reaper` are Steam's own process bookkeeping and are meaningless
    // outside it.
    let reconstructable: Vec<&crate::snapshot::ChainLink> = chain
        .iter()
        .skip_while(|l| matches!(l.role.as_str(), "steam-launch-wrapper" | "reaper"))
        .collect();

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

    // The reconstruction spike (spec §14.2, plan Task 2) has NOT been run: it
    // would execute inside a real game prefix, which is a side effect on the
    // user's data. Until it has, this command is unverified — say so in the
    // snapshot rather than implying it is known to work.
    if straight_proton.is_some() {
        errors.push(EngineError::new(
            "commands",
            "straight_proton is unverified: the reconstruction spike has not been run, \
             so re-entering the container environment is untested",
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

    let commands = Commands {
        original: input.command.clone(),
        straight_proton,
        shell_into_prefix,
        // Unverified rather than known-approximate, but the field means "do
        // not trust this verbatim" either way.
        approximate: true,
    };

    (commands, errors)
}

/// Single-quote for a POSIX shell when the value is not obviously safe.
fn quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:+,@".contains(c));
    if safe { s.to_string() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}
