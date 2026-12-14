//! OpenXR and OpenVR: what is active, installed, and layered on top.
//!
//! The distinction that matters is **active versus installed**. A machine can
//! have three runtimes on it and none selected, and a VR game launched then
//! opens into a session it cannot use — which is the failure the precondition
//! gate exists for (spec §11.3), seen from the reporting side.
//!
//! Everything is a file read. No OpenXR loader, no `dlopen`, so this works in
//! the static build and cannot be confused by a runtime that is *running* but
//! has not yet written its configuration — the exact trap recorded in
//! `engine::gate`.

use crate::engine::input::LaunchInput;
use crate::snapshot::Fact;

/// Variables that change which runtime a VR game finds, or whether it can
/// reach it at all.
///
/// `PRESSURE_VESSEL_FILESYSTEMS_RW` is the one people lose an evening to: a
/// game inside the Steam Linux Runtime container cannot see a runtime's socket
/// unless the path is exposed, and the symptom is a game that starts and finds
/// no headset.
pub const OVERRIDES: &[&str] = &[
    "XR_RUNTIME_JSON",
    "XR_API_LAYER_PATH",
    "VR_OVERRIDE",
    "PRESSURE_VESSEL_FILESYSTEMS_RW",
];

pub fn inspect(input: &LaunchInput) -> Vec<Fact> {
    let mut out = Vec::new();

    let installed = installed_runtimes(input);
    out.push(active(input, &installed));
    for (name, file) in &installed {
        out.push(Fact::plain("installed", format!("{name}  ({file})")));
    }
    out.extend(layers(input));
    out.extend(openvr(input));
    out.extend(xrizer(input));

    // Nothing found at all: no runtime, nothing installed, no OpenVR. This is
    // an ordinary machine, and a VR section on it is noise.
    if out.iter().all(|f| f.what == "openxr" && f.concern.is_none()) && installed.is_empty() {
        return Vec::new();
    }
    out
}

/// Which runtime a VR game will actually get.
fn active(input: &LaunchInput, installed: &[(String, String)]) -> Fact {
    use crate::engine::gate::VrStatus;

    match crate::engine::gate::openxr_status(input) {
        VrStatus::Ready { name, library, found_at } => Fact::plain(
            "openxr",
            format!(
                "{}  (from {})",
                crate::engine::gate::runtime_identity(name.as_deref(), library.as_deref()),
                found_at.display()
            ),
        ),
        // Configured, and nothing running it. The state a crashed WiVRn
        // leaves behind, and the reason a launch can find a "ready" runtime
        // and start into nothing.
        VrStatus::Stale { name, library, found_at, process } => Fact {
            concern: Some(format!(
                "The active-runtime file is there but no `{process}` is running, so this \
                 names a runtime that has gone. A game starting now gets a loader that \
                 finds the configuration, opens the library and has nothing to talk to — \
                 which looks like the game ignoring VR rather than like a runtime that \
                 is not up."
            )),
            // The file, so it can be opened — a stale one is a file somebody
            // is about to want to look at or delete.
            path: Some(found_at.display().to_string()),
            ..Fact::plain(
                "openxr",
                format!(
                    "{}  — configured, not running",
                    crate::engine::gate::runtime_identity(name.as_deref(), library.as_deref())
                ),
            )
        },
        VrStatus::NotReady { .. } => {
            // An explicit override pointing nowhere is a misconfiguration, not
            // an absence: the loader will not fall back, so it is worth
            // separating from "nothing selected".
            let overridden = input.env.get("XR_RUNTIME_JSON").filter(|v| !v.is_empty());
            Fact {
                what: "openxr".to_string(),
                detail: match overridden {
                    Some(p) => format!("none — XR_RUNTIME_JSON points at {p}, which is not there"),
                    None => "no active runtime".to_string(),
                },
                concern: match (overridden, installed.is_empty()) {
                    (Some(_), _) => Some(
                        "XR_RUNTIME_JSON is an explicit choice, so the loader will not fall \
                         back to anything else. No VR game can start until it points at a \
                         file that exists."
                            .to_string(),
                    ),
                    // Runtimes are installed but none is selected. Usually the
                    // runtime simply is not running yet — WiVRn and Monado
                    // write this file when they start.
                    (None, false) => Some(
                        "Runtimes are installed but none is active. WiVRn and Monado write \
                         the active-runtime file when they start, so this normally means \
                         the runtime is not running — and a VR game launched now opens into \
                         a session it cannot use."
                            .to_string(),
                    ),
                    (None, true) => None,
                },
                offer: None,
                path: None,
                example: None,
                wrapper: None,
                docs: None,
            }
        }
    }
}

/// Runtime manifests present on the system, selected or not.
///
/// The declared name is worth showing beside the filename because they
/// disagree: WiVRn ships `openxr_wivrn.json` whose `name` is `Monado`, since
/// it is built on it. Reporting only one of the two would mislead either way.
fn installed_runtimes(input: &LaunchInput) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();

    for dir in ["/usr/share/openxr/1", "/usr/local/share/openxr/1", "/etc/xdg/openxr/1"] {
        let Ok(entries) = std::fs::read_dir(input.resolve(dir)) else { continue };
        let mut paths: Vec<_> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            // The active-runtime file is a selection, not an installation, and
            // it is reported separately.
            .filter(|p| p.file_name().is_some_and(|n| n != "active_runtime.json"))
            .collect();
        paths.sort();

        for path in paths {
            let name = crate::engine::gate::runtime_name(&path)
                .unwrap_or_else(|| "unnamed runtime".to_string());
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            out.push((name, file));
        }
    }
    out
}

/// Implicit API layers, which load whether or not a game asked for them.
///
/// This is why they are worth listing: an implicit layer is code injected into
/// every OpenXR application on the machine, and a stale one is invisible until
/// something breaks in a way that makes no sense.
fn layers(input: &LaunchInput) -> Vec<Fact> {
    let mut out = Vec::new();
    let home = input.env.get("HOME").cloned().unwrap_or_default();

    let dirs = [
        format!("{home}/.local/share/openxr/1/api_layers/implicit.d"),
        "/usr/share/openxr/1/api_layers/implicit.d".to_string(),
        "/usr/local/share/openxr/1/api_layers/implicit.d".to_string(),
        "/etc/xdg/openxr/1/api_layers/implicit.d".to_string(),
    ];

    for dir in dirs {
        if dir.starts_with('/') && !dir.starts_with("//") {
            let Ok(entries) = std::fs::read_dir(input.resolve(&dir)) else { continue };
            let mut names: Vec<String> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".json"))
                .collect();
            names.sort();
            for n in names {
                out.push(Fact::plain("layer", format!("{n}  (implicit, in {dir})")));
            }
        }
    }
    out
}

/// OpenVR's runtime registry, and whether it points at SteamVR or a shim.
///
/// `openvrpaths.vrpath` is how an OpenVR game finds a runtime at all. When it
/// names something that is not SteamVR — xrizer, OpenComposite — the game is
/// being translated to OpenXR, which is a fact worth knowing before debugging
/// it as though SteamVR were involved.
fn openvr(input: &LaunchInput) -> Vec<Fact> {
    let home = input.env.get("HOME").cloned().unwrap_or_default();
    let path = input.resolve(format!("{home}/.config/openvr/openvrpaths.vrpath"));

    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return vec![Fact::plain("openvr", format!("{} (unreadable)", path.display()))];
    };

    let runtimes: Vec<String> = value
        .get("runtime")
        .and_then(|r| r.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).map(str::to_string).collect())
        .unwrap_or_default();

    if runtimes.is_empty() {
        return vec![Fact::plain("openvr", format!("{} names no runtime", path.display()))];
    }

    runtimes
        .into_iter()
        .map(|r| {
            let (name, shim) = openvr_runtime_kind(input, &r);
            Fact {
                what: "openvr".to_string(),
                detail: format!("{name}  ({r})"),
                concern: shim.then(|| {
                    "This is not SteamVR. An OpenVR game here is being translated to \
                     OpenXR by a reimplementation, so its behaviour is that runtime's \
                     rather than SteamVR's — and it needs an OpenXR runtime running, \
                     which SteamVR would not have."
                        .to_string()
                }),
                offer: None,
                path: None,
                example: None,
                wrapper: None,
                docs: None,
            }
        })
        .collect()
}

/// Which OpenVR implementation a directory holds, and whether it is a shim.
///
/// **By what is inside it, not by its path.** SteamVR ships `bin/vrmonitor.sh`
/// — the thing Steam starts — and a reimplementation ships only the client
/// library it replaces. The old test was "does the path contain steamapps",
/// which called a SteamVR installed to a second library a shim, and said
/// nothing about which reimplementation this is.
fn openvr_runtime_kind(input: &LaunchInput, dir: &str) -> (String, bool) {
    let root = input.resolve(dir);

    if root.join("bin/vrmonitor.sh").is_file() || root.join("bin/vrstartup.sh").is_file() {
        return ("SteamVR".to_string(), false);
    }

    // A shim, then. Its own directory name is the only thing that says which
    // one — nothing inside declares a project name — so that is what is
    // reported, rather than a guess dressed up as a fact.
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    (format!("{name} (an OpenVR reimplementation)"), true)
}

/// xrizer's configuration, which is entirely environment variables.
///
/// The question "does xrizer have a config file?" has an answer, and it is no:
/// every knob it reads is a variable, and the per-game adjustments it makes
/// are a table compiled into the library. Read out of the binary rather than
/// from memory of its README — `XRIZER_SEATED_ZERO_YAW`,
/// `XRIZER_KEEP_CONTROLLERS_CONNECTED` and the rest are string constants in
/// it. Matched by prefix so a newer build's new knob still shows up, which a
/// copied list of names could never do.
fn xrizer(input: &LaunchInput) -> Vec<Fact> {
    input
        .env
        .iter()
        .filter(|(k, _)| k.starts_with("XRIZER_"))
        .map(|(k, v)| Fact::plain("xrizer", format!("{k}={v}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_with_no_vr_gets_no_section() {
        // Most machines. A VR heading on them is noise, and the fixture has
        // no runtime, nothing installed and no OpenVR registry.
        let input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        assert!(inspect(&input).is_empty());
    }

    #[test]
    fn steamvr_is_told_apart_from_a_shim_by_what_is_in_the_directory() {
        // Not by "does the path contain steamapps", which called a SteamVR
        // installed to a second library a reimplementation.
        let root = std::env::temp_dir().join(format!("stlx-vr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let steamvr = root.join("elsewhere/SteamVR/bin");
        std::fs::create_dir_all(&steamvr).unwrap();
        std::fs::write(steamvr.join("vrmonitor.sh"), "#!/bin/sh\n").unwrap();
        let shim = root.join("opt/xrizer/bin");
        std::fs::create_dir_all(&shim).unwrap();
        std::fs::write(shim.join("vrclient.so"), "").unwrap();

        let mut i = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        i.fs_root = root.clone();

        let (name, is_shim) = openvr_runtime_kind(&i, "/elsewhere/SteamVR");
        assert_eq!(name, "SteamVR");
        assert!(!is_shim);

        let (name, is_shim) = openvr_runtime_kind(&i, "/opt/xrizer");
        assert!(name.starts_with("xrizer"), "name the one that is actually there: {name}");
        assert!(is_shim);
    }

    #[test]
    fn xrizers_configuration_is_environment_variables_and_nothing_else() {
        // It has no configuration file — every knob is a variable, and the
        // per-game adjustments are compiled in. Prefix-matched, so a knob
        // added by a newer build still appears.
        let mut i = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        i.env.insert("XRIZER_SEATED_ZERO_AT_HEAD".into(), "1".into());
        i.env.insert("XRIZER_A_KNOB_FROM_THE_FUTURE".into(), "2".into());

        let facts = inspect(&i);
        let mine: Vec<&str> = facts
            .iter()
            .filter(|f| f.what == "xrizer")
            .map(|f| f.detail.as_str())
            .collect();
        assert_eq!(mine, ["XRIZER_A_KNOB_FROM_THE_FUTURE=2", "XRIZER_SEATED_ZERO_AT_HEAD=1"]);
    }

    #[test]
    fn an_override_pointing_nowhere_is_not_the_same_as_nothing_selected() {
        // The loader does not fall back from an explicit XR_RUNTIME_JSON, so
        // these two need different text — one is "start your runtime", the
        // other is "this will never work until you fix the variable".
        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.env.insert("XR_RUNTIME_JSON".into(), "/nowhere/runtime.json".into());

        let facts = inspect(&input);
        let openxr = facts.iter().find(|f| f.what == "openxr").unwrap();
        assert!(openxr.detail.contains("/nowhere/runtime.json"));
        assert!(openxr.concern.as_deref().is_some_and(|c| c.contains("not fall back")));
    }
}
