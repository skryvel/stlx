//! Whether anything else can get INTO this launch's container.
//!
//! A game under the Steam Linux Runtime runs inside pressure-vessel: its own
//! mount and PID namespaces, and its own wineserver. A program started beside
//! it is in neither, which is why a Windows tool launched "next to" a game
//! finds no processes to work with — the classic failure of every hand-written
//! recipe for injectors and overlays on Linux.
//!
//! Valve ships the way in. `steam-runtime-launcher-service` runs alongside the
//! game inside the container and `steam-runtime-launch-client` hands it a
//! command to run there. The service is off unless asked for, by a variable
//! read here rather than guessed: `STEAM_COMPAT_LAUNCHER_SERVICE`, whose
//! accepted values come from Valve's own `launch-options.py`.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, Fact};

/// Variables that decide whether anything can get in.
pub const OVERRIDES: &[&str] = &["STEAM_COMPAT_LAUNCHER_SERVICE", "PRESSURE_VESSEL_FILESYSTEMS_RW"];

/// What the runtime accepts, verbatim from `launch-options.py`.
pub const SERVICES: &[&str] = &["container-runtime", "proton", "scout-in-container"];

pub fn inspect(input: &LaunchInput, chain: &[ChainLink]) -> Vec<Fact> {
    let client = launch_client(input, chain);
    let asked = input
        .env
        .get("STEAM_COMPAT_LAUNCHER_SERVICE")
        .filter(|v| !v.trim().is_empty());

    // Nothing to say on a launch with no container at all.
    if client.is_none() && asked.is_none() {
        return Vec::new();
    }

    let mut out = Vec::new();
    out.push(match (asked, &client) {
        (Some(kind), _) => Fact::plain(
            "launcher service",
            format!("{kind} — another program can be run inside this container"),
        ),
        // Off, but the way in is installed: an offer, in the same shape as
        // the overlay's, and only where it would work.
        (None, Some(_)) => Fact {
            what: "launcher service".to_string(),
            detail: "off — nothing can be run inside this container".to_string(),
            concern: None,
            offer: Some((
                "STEAM_COMPAT_LAUNCHER_SERVICE".to_string(),
                "proton".to_string(),
            )),
            path: None,
            example: None,
            wrapper: None,
            docs: None,
        },
        (None, None) => return Vec::new(),
    });

    if let Some(path) = client {
        out.push(Fact::at("launch client", path));
    }
    out
}

/// The client that talks to the service, beside the runtime that provides it.
///
/// Found from the entry point THIS launch used, not from a search: a machine
/// can have several runtimes installed and only one of them is in the command.
fn launch_client(input: &LaunchInput, chain: &[ChainLink]) -> Option<String> {
    let entry = chain.iter().find(|l| l.role == "slr-entry-point")?;
    let runtime = std::path::Path::new(&entry.path).parent()?;

    ["pressure-vessel/bin/steam-runtime-launch-client"]
        .iter()
        .map(|rel| runtime.join(rel))
        .find(|p| input.resolve(p).is_file())
        .map(|p| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(entry: &str) -> Vec<ChainLink> {
        vec![ChainLink {
            role: "slr-entry-point".to_string(),
            path: entry.to_string(),
            args: vec!["--verb=waitforexitandrun".to_string()],
            version: None,
        }]
    }

    fn scratch(label: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-container-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A runtime tree with the client where Valve puts it.
    fn runtime(root: &std::path::Path) -> String {
        let dir = root.join("games/SteamLinuxRuntime_4");
        std::fs::create_dir_all(dir.join("pressure-vessel/bin")).unwrap();
        std::fs::write(dir.join("pressure-vessel/bin/steam-runtime-launch-client"), "x").unwrap();
        "/games/SteamLinuxRuntime_4/_v2-entry-point".to_string()
    }

    fn input_at(root: &std::path::Path) -> LaunchInput {
        let mut i = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        i.fs_root = root.to_path_buf();
        i.env.remove("STEAM_COMPAT_LAUNCHER_SERVICE");
        i
    }

    #[test]
    fn off_with_the_way_in_installed_is_an_offer() {
        // The same shape as the overlay's offer, and for the same reason: it
        // appears only where setting it would actually do something.
        let root = scratch("offer");
        let entry = runtime(&root);
        let facts = inspect(&input_at(&root), &chain(&entry));

        let service = &facts[0];
        assert!(service.detail.starts_with("off"));
        assert_eq!(
            service.offer,
            Some(("STEAM_COMPAT_LAUNCHER_SERVICE".to_string(), "proton".to_string()))
        );
        assert!(facts.iter().any(|f| f.what == "launch client"));
    }

    #[test]
    fn asked_for_is_reported_as_it_was_written() {
        // Three values are accepted and which one is in force matters; a
        // report saying "on" would lose the answer.
        let root = scratch("on");
        let entry = runtime(&root);
        let mut input = input_at(&root);
        input.env.insert(
            "STEAM_COMPAT_LAUNCHER_SERVICE".to_string(),
            "container-runtime".to_string(),
        );

        let facts = inspect(&input, &chain(&entry));
        assert!(facts[0].detail.starts_with("container-runtime"));
        assert!(facts[0].offer.is_none(), "already on, so nothing to offer");
    }

    #[test]
    fn a_launch_with_no_container_says_nothing() {
        // Most launches. A section about getting into a container that does
        // not exist is noise.
        let root = scratch("none");
        let input = input_at(&root);
        assert!(inspect(&input, &chain("/nowhere/_v2-entry-point")).is_empty());
    }
}
