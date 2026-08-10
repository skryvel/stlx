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

    // The reconstruction spike ran on 2026-08-09 (see
    // dev-docs/spikes/2026-08-09-reconstruction.md). Running arbitrary commands
    // in the reconstructed environment WORKS — proven by a file written from
    // inside the prefix. What is still untested is re-entering the Steam Linux
    // Runtime container, because the sandbox the spike ran in blocked
    // pressure-vessel's nested sandbox.
    //
    // So: report the remaining gap precisely, only for chains that actually go
    // through a container. A direct-Proton chain has nothing left to verify.
    if straight_proton.is_some()
        && chain.iter().any(|l| l.role == "slr-entry-point" || l.role == "slr-shim")
    {
        errors.push(EngineError::new(
            "commands",
            "straight_proton runs the game through the Steam Linux Runtime; re-entering \
             that container outside Steam is untested, so treat this command as \
             approximate",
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

    // Approximate only where something is genuinely unverified: a containerised
    // chain. Direct-Proton reconstruction was demonstrated to work.
    let approximate =
        chain.iter().any(|l| l.role == "slr-entry-point" || l.role == "slr-shim");

    let commands = Commands {
        original: input.command.clone(),
        straight_proton,
        shell_into_prefix,
        approximate,
    };

    (commands, errors)
}

/// Single-quote for a POSIX shell when the value is not obviously safe.
fn quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:+,@".contains(c));
    if safe { s.to_string() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}
