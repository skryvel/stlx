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

    // Reconstruction is VERIFIED (spec §14.2, resolved 2026-08-09; see
    // dev-docs/spikes/2026-08-09-reconstruction.md). Re-entering the Steam
    // Linux Runtime container and running an arbitrary command inside the
    // prefix works, with the recorded environment replayed verbatim — proven
    // by a file written from inside wine.
    //
    // The one shape still not reconstructable is a chain with a third-party
    // wrapper: rerunning it just reruns the wrapper, which then makes its own
    // choices (spec §7.2). That is not an approximation, it is a different
    // thing, so say so.
    if straight_proton.is_some()
        && let Some(wrapper) = chain.iter().find(|l| l.role == "wrapper")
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
    // faithfully. Only a wrapped chain is approximate.
    let approximate = chain.iter().any(|l| l.role == "wrapper");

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
