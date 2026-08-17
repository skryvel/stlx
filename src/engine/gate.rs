//! Precondition gates (spec §11.3): hold a launch until something is ready.
//!
//! One condition so far: a usable OpenXR runtime.
//!
//! **Why a file and not a process.** On 2026-08-09 Skyrim VR opened and died
//! here while `wivrn-server` was running — the headset had not connected, so
//! WiVRn had not yet written the active-runtime configuration. A gate asking
//! "is the VR runtime process up?" would have answered yes and released the
//! launch into exactly the failure it exists to prevent. The runtime
//! *configuration* is the signal.
//!
//! This also keeps the gate dependency-free: no OpenXR loader, no `dlopen`,
//! so it works in the static build too.

use crate::engine::input::LaunchInput;
use std::path::PathBuf;

/// Something a launch can be held on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// An OpenXR runtime is configured.
    Vr,
    /// A joystick-class device is attached — wheel, pedals, throttle, gamepad.
    /// `Some(substring)` waits for one whose name matches, case-insensitively.
    ///
    /// Motivation: several games enumerate controllers once at startup and
    /// never notice one plugged in afterwards.
    Input(Option<String>),
}

impl Condition {
    pub fn met(&self, input: &LaunchInput) -> bool {
        match self {
            Condition::Vr => openxr_status(input).is_ready(),
            Condition::Input(want) => {
                let devices = crate::engine::input_devices::detect(input);
                match want {
                    None => !devices.is_empty(),
                    Some(needle) => {
                        let needle = needle.to_lowercase();
                        devices.iter().any(|d| d.name.to_lowercase().contains(&needle))
                    }
                }
            }
        }
    }

    /// What to tell someone who is waiting.
    pub fn describe(&self) -> String {
        match self {
            Condition::Vr => "No VR runtime yet".to_string(),
            Condition::Input(None) => "No controller attached".to_string(),
            Condition::Input(Some(name)) => format!("Waiting for a controller matching \"{name}\""),
        }
    }

    pub fn detail(&self) -> &'static str {
        match self {
            Condition::Vr => {
                "The game will start into an unusable session if it launches now. \
                 Connect your headset and this will continue by itself."
            }
            Condition::Input(_) => {
                "Some games enumerate controllers only at startup and never notice \
                 one connected later. Plug it in and this will continue by itself."
            }
        }
    }
}

/// The first unmet condition, if any.
pub fn first_unmet(conditions: &[Condition], input: &LaunchInput) -> Option<Condition> {
    conditions.iter().find(|c| !c.met(input)).cloned()
}

/// Something that would satisfy a condition, if somebody started it.
///
/// A gate that can only say "no" is a gate that makes you alt-tab, and the
/// commonest reason a VR launch waits is that nobody remembered to start the
/// runtime. This is the other half of the sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remedy {
    /// What to call it: `WiVRn`, `Monado`.
    pub name: &'static str,
    /// The systemd user unit that starts it.
    pub unit: &'static str,
}

/// Known VR runtimes, by the unit that starts them.
///
/// A name table, flagged as one — nothing on a machine says "this service is
/// an OpenXR runtime", so this is a list of what we know about, and a runtime
/// missing from it simply gets no button.
///
/// **The unit, never the binary.** WiVRn's own service runs `wivrn-server`
/// with `AmbientCapabilities=CAP_SYS_NICE` and a page of sandboxing; starting
/// the binary directly gets a WiVRn that cannot set its own scheduling and has
/// none of the isolation its packagers wrote down. Deferring to the unit is
/// also what keeps this honest across distributions, since the unit is theirs.
const RUNTIMES: &[Remedy] = &[
    Remedy { name: "WiVRn", unit: "wivrn.service" },
    Remedy { name: "Monado", unit: "monado.service" },
];

impl Condition {
    /// What could be started to satisfy this, of the things installed here.
    ///
    /// Nothing for `Input`: a wheel that is not plugged in is not a service.
    pub fn remedies(&self, input: &LaunchInput) -> Vec<Remedy> {
        match self {
            Condition::Input(_) => Vec::new(),
            Condition::Vr => RUNTIMES
                .iter()
                .filter(|r| unit_exists(input, r.unit))
                .cloned()
                .collect(),
        }
    }
}

/// Is this systemd user unit installed?
///
/// The files rather than `systemctl`, so detection needs no subprocess and can
/// be exercised against a fixture. Starting one is a subprocess, but that
/// happens once, on a press.
fn unit_exists(input: &LaunchInput, unit: &str) -> bool {
    let home = input.env.get("HOME").cloned().unwrap_or_default();
    [
        format!("{}/.config/systemd/user/{unit}", home.trim_end_matches('/')),
        format!("/etc/systemd/user/{unit}"),
        format!("/usr/lib/systemd/user/{unit}"),
        format!("/usr/local/lib/systemd/user/{unit}"),
    ]
    .iter()
    .any(|p| input.resolve(p).is_file())
}

/// Ask the user's service manager to start it, and say what happened.
///
/// **Never fatal.** This is on the launch path, and a runtime that refuses to
/// start is a reason to say so and go on waiting — the deadline still expires
/// into a launch, as spec §11.3 requires.
pub fn start(unit: &str) -> (bool, String) {
    match std::process::Command::new("systemctl")
        .args(["--user", "start", unit])
        .status()
    {
        Ok(status) if status.success() => (true, format!("asked systemd to start {unit}")),
        // The unit's own failure, which systemd has already logged properly.
        Ok(status) => (false, format!("{unit} did not start ({status})")),
        Err(e) => (false, format!("could not run systemctl: {e}")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VrStatus {
    Ready {
        /// Display name of the runtime, when the JSON provides one.
        name: Option<String>,
        found_at: PathBuf,
    },
    NotReady {
        /// Where we looked, so the message can be specific rather than "no VR".
        checked: Vec<PathBuf>,
    },
}

impl VrStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, VrStatus::Ready { .. })
    }
}

/// Is there an active OpenXR runtime configured right now?
pub fn openxr_status(input: &LaunchInput) -> VrStatus {
    let candidates = candidate_paths(input);

    for path in &candidates {
        if path.is_file() {
            return VrStatus::Ready { name: runtime_name(path), found_at: path.clone() };
        }
    }

    VrStatus::NotReady { checked: candidates }
}

/// The OpenXR loader's search order.
///
/// `XR_RUNTIME_JSON` is an explicit override and wins outright — if it is set
/// and the file is missing, that is a misconfiguration, not a reason to fall
/// back to a runtime the loader would never pick.
fn candidate_paths(input: &LaunchInput) -> Vec<PathBuf> {
    if let Some(explicit) = input.env.get("XR_RUNTIME_JSON").filter(|v| !v.is_empty()) {
        return vec![input.resolve(explicit)];
    }

    let mut out = Vec::new();

    let home = input.env.get("HOME").cloned().unwrap_or_default();
    let user_config = input
        .env
        .get("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("{}/.config", home.trim_end_matches('/')));

    out.push(input.resolve(format!("{}/openxr/1/active_runtime.json", user_config.trim_end_matches('/'))));

    for dir in ["/etc/xdg", "/usr/local/share", "/usr/share"] {
        out.push(input.resolve(format!("{dir}/openxr/1/active_runtime.json")));
    }

    out
}

/// Pull a human name out of the runtime JSON, best-effort.
///
/// The file is small and its shape is `{"runtime": {"name": …, "library_path": …}}`,
/// but nothing here depends on it parsing — an unreadable file that exists
/// still means a runtime is configured.
pub(crate) fn runtime_name(path: &PathBuf) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let runtime = value.get("runtime")?;

    if let Some(name) = runtime.get("name").and_then(|n| n.as_str()) {
        return Some(name.to_string());
    }

    // Fall back to the library's filename: libopenxr_wivrn.so → wivrn.
    let lib = runtime.get("library_path")?.as_str()?;
    let file = lib.rsplit('/').next().unwrap_or(lib);
    Some(file.trim_start_matches("lib").trim_end_matches(".so").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn input_with(env: &[(&str, &str)], root: &std::path::Path) -> LaunchInput {
        LaunchInput {
            command_os: Vec::new(),
            command: Vec::new(),
            head: Vec::new(),
            command_lossy: false,
            env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>(),
            redact: true,
            steam_root: root.to_path_buf(),
            state_root: root.to_path_buf(),
            fs_root: root.to_path_buf(),
            cwd: None,
        }
    }

    fn unit(root: &std::path::Path, dir: &str, name: &str) {
        let d = root.join(dir.trim_start_matches('/'));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name), "[Service]\n").unwrap();
    }

    #[test]
    fn the_gate_offers_to_start_what_it_is_waiting_for() {
        // A gate that can only say "not ready" is a gate that makes you
        // alt-tab to fix it, and forgetting to start the runtime is the
        // commonest VR failure there is.
        let root = scratch("remedy");
        unit(&root, "/usr/lib/systemd/user", "wivrn.service");

        let found = Condition::Vr.remedies(&input_with(&[("HOME", "/home/u")], &root));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "WiVRn");
        assert_eq!(found[0].unit, "wivrn.service", "the unit, never the binary");
    }

    #[test]
    fn a_users_own_unit_counts_as_much_as_the_packaged_one() {
        let root = scratch("remedy-home");
        unit(&root, "/home/u/.config/systemd/user", "monado.service");

        let found = Condition::Vr.remedies(&input_with(&[("HOME", "/home/u")], &root));
        assert_eq!(found.iter().map(|r| r.name).collect::<Vec<_>>(), ["Monado"]);
    }

    #[test]
    fn a_runtime_that_is_not_installed_gets_no_button() {
        // The same rule the tools list lives by: an offer to start something
        // absent is a button that fails.
        let root = scratch("remedy-none");
        std::fs::create_dir_all(&root).unwrap();
        assert!(Condition::Vr.remedies(&input_with(&[("HOME", "/home/u")], &root)).is_empty());
    }

    #[test]
    fn a_controller_is_not_a_service() {
        // Nothing to start: a wheel that is not plugged in is not a unit, and
        // a button that could not help would be worse than none.
        let root = scratch("remedy-input");
        unit(&root, "/usr/lib/systemd/user", "wivrn.service");

        let i = input_with(&[("HOME", "/home/u")], &root);
        assert!(Condition::Input(None).remedies(&i).is_empty());
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-gate-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn no_runtime_configured_is_not_ready_and_says_where_it_looked() {
        let root = scratch("none");
        let status = openxr_status(&input_with(&[("HOME", "/home/u")], &root));
        match status {
            VrStatus::NotReady { checked } => {
                assert_eq!(checked.len(), 4);
                assert!(checked[0].ends_with("openxr/1/active_runtime.json"));
            }
            other => panic!("expected NotReady, got {other:?}"),
        }
    }

    #[test]
    fn a_configured_runtime_is_ready_with_its_name() {
        let root = scratch("ready");
        let dir = root.join("home/u/.config/openxr/1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("active_runtime.json"),
            r#"{"file_format_version":"1.0.0","runtime":{"name":"WiVRn","library_path":"/usr/lib/libopenxr_wivrn.so"}}"#,
        )
        .unwrap();

        let status = openxr_status(&input_with(&[("HOME", "/home/u")], &root));
        assert!(status.is_ready());
        match status {
            VrStatus::Ready { name, .. } => assert_eq!(name.as_deref(), Some("WiVRn")),
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_name_falls_back_to_the_library_filename() {
        let root = scratch("libname");
        let dir = root.join("home/u/.config/openxr/1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("active_runtime.json"),
            r#"{"runtime":{"library_path":"/usr/lib/libopenxr_monado.so"}}"#,
        )
        .unwrap();
        match openxr_status(&input_with(&[("HOME", "/home/u")], &root)) {
            VrStatus::Ready { name, .. } => assert_eq!(name.as_deref(), Some("openxr_monado")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_explicit_override_does_not_fall_back() {
        // XR_RUNTIME_JSON pointing at a missing file is a misconfiguration.
        // Falling back would report a runtime the loader would never use.
        let root = scratch("override");
        let sys = root.join("usr/share/openxr/1");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("active_runtime.json"), "{}").unwrap();

        let status = openxr_status(&input_with(
            &[("HOME", "/home/u"), ("XR_RUNTIME_JSON", "/nope/runtime.json")],
            &root,
        ));
        assert!(!status.is_ready(), "must not fall back past an explicit override");
    }
}
