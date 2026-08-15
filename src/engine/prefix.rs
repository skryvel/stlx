//! The wine prefix, if there is one.
//!
//! Steam sets `STEAM_COMPAT_DATA_PATH` for native launches too and creates an
//! empty compatdata directory (spec §7.2). A compatdata path is therefore NOT
//! evidence of a prefix — only `pfx` existing is. Reporting one where none
//! exists would be exactly the sort of confident wrongness §5.1 forbids.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, EngineError, Prefix};

pub fn resolve(input: &LaunchInput, chain: &[ChainLink]) -> (Option<Prefix>, Vec<EngineError>) {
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
    let made_by = exists
        .then(|| std::fs::read_to_string(rooted.join("version")).ok())
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let prefix = Prefix {
        compat_data_path: compat_data_path.clone(),
        pfx_path: format!("{}/pfx", compat_data_path.trim_end_matches('/')),
        exists,
        made_by,
        wants: wanted_version(input, chain),
    };

    (Some(prefix), Vec::new())
}

/// What the Proton in this chain will compare the prefix against.
///
/// **Read out of the tool, not inferred from its name.** `proton` declares
/// `CURRENT_PREFIX_VERSION` as a constant and compares the prefix's `version`
/// file against it literally: equal and nothing happens, different and it
/// upgrades the prefix — or, when the incoming Proton is the older one,
/// removes the prefix and builds a new one. The tool's build id
/// (`1784681208 cachyos-11.0-20260703-slr`) is a different string that is
/// never compared, so reporting that instead would invent a difference on
/// every launch.
fn wanted_version(input: &LaunchInput, chain: &[ChainLink]) -> Option<String> {
    let proton = chain.iter().find(|l| l.role == "proton")?;
    let script = input.resolve(&proton.path);
    let text = std::fs::read_to_string(&script).ok()?;

    text.lines()
        .filter_map(|line| line.trim().strip_prefix("CURRENT_PREFIX_VERSION"))
        // The assignment, not merely the prefix: a script declaring
        // `CURRENT_PREFIX_VERSION_OTHER` would otherwise answer for it. Caught
        // by the test written for the opposite case, which is the value of
        // testing what a reader must NOT find.
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"'))
        .find(|v| !v.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod version_tests {
    use super::*;

    fn tool(dir: &std::path::Path, declares: &str) -> Vec<ChainLink> {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("proton"),
            format!("#!/usr/bin/env python3\n{declares}\nCURRENT_PREFIX_VERSION_OTHER=\"no\"\n"),
        )
        .unwrap();
        vec![ChainLink {
            role: "proton".to_string(),
            path: format!("{}/proton", dir.display()),
            args: Vec::new(),
            version: Some("1784681208 cachyos-11.0-20260703-slr".to_string()),
        }]
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-pfxver-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_compared_constant_is_read_from_the_tool_itself() {
        // NOT the tool's build id. Proton compares the prefix against
        // CURRENT_PREFIX_VERSION, and the build id beside it is a different
        // string — reporting that would invent a difference every launch.
        let dir = scratch("declared");
        let chain = tool(&dir, "CURRENT_PREFIX_VERSION=\"CachyOS-11.0-100\"");
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.fs_root = std::path::PathBuf::from("/");

        assert_eq!(wanted_version(&input, &chain).as_deref(), Some("CachyOS-11.0-100"));
    }

    #[test]
    fn a_tool_that_declares_nothing_says_nothing() {
        // Wine, a wrapper, or a Proton whose script changed shape: no answer
        // is right, and a guessed one would warn about a rebuild that is not
        // going to happen.
        let dir = scratch("silent");
        let chain = tool(&dir, "# nothing here");
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.fs_root = std::path::PathBuf::from("/");

        assert_eq!(wanted_version(&input, &chain), None);
    }

    #[test]
    fn no_proton_in_the_chain_means_no_answer() {
        let input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        assert_eq!(wanted_version(&input, &[]), None);
    }
}
