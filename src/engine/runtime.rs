//! What the game runs inside, and what makes Windows binaries work.
//!
//! These are two independent facts, not one enum (spec §7.2). An earlier draft
//! used `native | slr-sniper | slr-soldier | flatpak`; two real recordings
//! falsified it:
//!
//! - Hades runs under `SteamLinuxRuntime_4` — SLR 4.0, matching no codename in
//!   that list. Any fixed list goes stale; the directory name does not.
//! - This War of Mine is a *native* ELF running *inside* a soldier container,
//!   so "native" and "containerised" are orthogonal.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, Runtime};

pub fn detect(input: &LaunchInput) -> (Runtime, Vec<EngineError>) {
    let (chain, _) = crate::engine::chain::decompose(input);
    let mut sources = Vec::new();

    let container = chain
        .iter()
        .find(|l| l.role == "slr-entry-point")
        .and_then(|l| tool_dir_name(&l.path));
    if container.is_some() {
        sources.push("chain slr-entry-point");
    }

    let container_shim = chain
        .iter()
        .find(|l| l.role == "slr-shim")
        .and_then(|l| l.path.rsplit('/').next().map(str::to_string));

    let windows_layer = chain
        .iter()
        .find(|l| l.role == "proton")
        .and_then(|l| tool_dir_name(&l.path));
    if windows_layer.is_some() {
        sources.push("chain proton");
    }

    let flatpak = input.env.contains_key("FLATPAK_ID");
    if flatpak {
        sources.push("FLATPAK_ID");
    }

    // A third-party wrapper (SteamTinkerLaunch and friends) sits exactly where
    // Proton sits and takes the same verb, then chooses a Windows layer of its
    // own, later, internally. So a wrapped launch genuinely does not reveal
    // which Proton will run the game — reading the launch cannot answer it.
    // Reporting `windows_layer: None` alone would read as "native", which for
    // a .exe target is confidently wrong. Record the unknowability instead.
    let mut errors = Vec::new();
    if windows_layer.is_none()
        && let Some(wrapper) = chain.iter().find(|l| l.role == "wrapper")
    {
        let name = wrapper.path.rsplit('/').next().unwrap_or(&wrapper.path);
        errors.push(EngineError::new(
            "runtime",
            format!(
                "a wrapper ({name}) is in the chain and selects the Windows layer \
                 itself; the launch does not reveal which Proton will be used"
            ),
        ));
        sources.push("third-party wrapper in chain");
    }

    let runtime = Runtime {
        container,
        container_shim,
        windows_layer,
        flatpak,
        detected_from: if sources.is_empty() {
            "nothing recognisable in the chain".to_string()
        } else {
            sources.join(", ")
        },
    };

    (runtime, errors)
}

/// The directory containing the executable, e.g. `SteamLinuxRuntime_4` or
/// `proton-cachyos-11.0-20260703-slr-x86_64`. Recorded verbatim.
fn tool_dir_name(exe_path: &str) -> Option<String> {
    std::path::Path::new(exe_path)
        .parent()?
        .file_name()?
        .to_str()
        .map(str::to_string)
}
