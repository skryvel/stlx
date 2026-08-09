//! The wine prefix, if there is one.
//!
//! Steam sets `STEAM_COMPAT_DATA_PATH` for native launches too and creates an
//! empty compatdata directory (spec §7.2). A compatdata path is therefore NOT
//! evidence of a prefix — only `pfx` existing is. Reporting one where none
//! exists would be exactly the sort of confident wrongness §5.1 forbids.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, Prefix};

pub fn resolve(input: &LaunchInput) -> (Option<Prefix>, Vec<EngineError>) {
    let Some(compat_data_path) = input.env.get("STEAM_COMPAT_DATA_PATH") else {
        return (
            None,
            vec![EngineError::new("prefix", "STEAM_COMPAT_DATA_PATH is not set")],
        );
    };

    let rooted = input.resolve(compat_data_path);
    let pfx = rooted.join("pfx");
    let exists = pfx.is_dir();

    // Only read the version file when a prefix is actually there; a stray
    // version file beside an empty compatdata would otherwise imply one.
    let wine_version = exists
        .then(|| std::fs::read_to_string(rooted.join("version")).ok())
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let prefix = Prefix {
        compat_data_path: compat_data_path.clone(),
        pfx_path: format!("{}/pfx", compat_data_path.trim_end_matches('/')),
        exists,
        wine_version,
    };

    (Some(prefix), Vec::new())
}
