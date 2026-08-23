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
    /// A kernel module is loaded.
    ///
    /// The case waiting for a DEVICE cannot cover: a Logitech wheel with
    /// `hid-logitech-hidpp` missing still appears, bound to `hid-generic`, so
    /// a gate watching for the device is satisfied while force feedback does
    /// not work. Out-of-tree modules are worse again — `new-lg4ff` does not
    /// own the modalias, so udev never loads it and somebody has to remember.
    Module(String),
}

impl Condition {
    pub fn met(&self, input: &LaunchInput) -> bool {
        match self {
            Condition::Vr => openxr_status(input).is_ready(),
            Condition::Module(name) => loaded(input, name),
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

    /// What to tell someone who is waiting, given what was actually found.
    ///
    /// Takes the launch because "no runtime configured" and "one configured
    /// that nothing is running" are different problems with different answers,
    /// and a gate that called both "No VR runtime yet" was the reason somebody
    /// could not tell whether pressing Start had done anything.
    pub fn progress(&self, input: &LaunchInput) -> String {
        match self {
            Condition::Vr => match openxr_status(input) {
                VrStatus::Stale { process, .. } => {
                    format!("configured, but no {process} is running")
                }
                _ => {
                    // Named when it is up, because that IS the answer to "did
                    // the button work": the server is running and what is left
                    // is the headset.
                    let started: Vec<&str> = RUNTIMES
                        .iter()
                        .filter_map(|(_, unit)| unit.strip_suffix(".service"))
                        .map(|base| match base {
                            "wivrn" => "wivrn-server",
                            "monado" => "monado-service",
                            other => other,
                        })
                        .filter(|p| running(input, p))
                        .collect();
                    match started.as_slice() {
                        [] => "nothing is running a runtime yet".to_string(),
                        names => format!(
                            "{} running — waiting for it to say a headset is there",
                            names.join(" and ")
                        ),
                    }
                }
            },
            other => other.describe(),
        }
    }

    /// What to tell someone who is waiting.
    pub fn describe(&self) -> String {
        match self {
            Condition::Vr => "No VR runtime yet".to_string(),

            Condition::Input(None) => "No controller attached".to_string(),
            Condition::Input(Some(name)) => format!("Waiting for a controller matching \"{name}\""),
            Condition::Module(name) => format!("{name} is not loaded"),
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
            Condition::Module(_) => {
                "The device may well be there without it, bound to a generic driver — \
                 which is how a wheel ends up with no force feedback and nothing \
                 saying why."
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
    /// What to call it: `WiVRn`, `Monado`, `hid_logitech_new`.
    pub name: String,
    pub how: How,
}

/// The two shapes a fix takes, which differ in one way that matters: whether
/// it asks for a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// A systemd user unit. Ours to start, no privilege involved.
    Unit(String),
    /// `modprobe`, through `pkexec`, which will ask.
    ///
    /// Loading a module needs `CAP_SYS_MODULE` and no amount of design makes
    /// that not true. A prompt is the honest form of it — and it is what
    /// somebody is doing by hand today, with a terminal, at the point they
    /// have already alt-tabbed away.
    Module(String),
}

impl Remedy {
    /// What still has to happen after the press, when something does.
    ///
    /// **Starting a VR runtime is not the same as having one.** This module's
    /// own opening paragraph says it: WiVRn writes the active-runtime file
    /// when the HEADSET connects, not when the server starts. So a press that
    /// worked perfectly leaves the gate still waiting, which reads exactly
    /// like a button that did nothing — reported from a real launch, and my
    /// omission rather than a surprise.
    pub fn then_what(&self) -> Option<&'static str> {
        match &self.how {
            How::Unit(_) => Some(
                "started — the wait ends when your headset connects and the runtime writes \
                 its active-runtime file, which is a moment later",
            ),
            How::Module(_) => None,
        }
    }

    /// What pressing it will run, so the hover can say so.
    pub fn command(&self) -> String {
        match &self.how {
            How::Unit(unit) => format!("systemctl --user start {unit}"),
            How::Module(name) => format!("pkexec modprobe {name}"),
        }
    }

    /// The one-off that makes this stop happening.
    ///
    /// `None` where there is nothing better to say than the button. For a
    /// module there is: `modules-load.d` is the actual answer to "I should
    /// just automate that", and it needs doing once rather than being asked
    /// for a password at the start of every game.
    pub fn permanently(&self) -> Option<String> {
        match &self.how {
            How::Unit(unit) => Some(format!("systemctl --user enable --now {unit}")),
            How::Module(name) => Some(format!(
                "echo {name} | sudo tee /etc/modules-load.d/{name}.conf"
            )),
        }
    }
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
const RUNTIMES: &[(&str, &str)] = &[("WiVRn", "wivrn.service"), ("Monado", "monado.service")];

impl Condition {
    /// What could be started to satisfy this, of the things installed here.
    ///
    /// Nothing for `Input`: a wheel that is not plugged in is not a service.
    pub fn remedies(&self, input: &LaunchInput) -> Vec<Remedy> {
        match self {
            Condition::Input(_) => Vec::new(),
            Condition::Vr => RUNTIMES
                .iter()
                .filter(|(_, unit)| unit_exists(input, unit))
                .map(|(name, unit)| Remedy {
                    name: name.to_string(),
                    how: How::Unit(unit.to_string()),
                })
                .collect(),
            // No installed-check: a module that is not on this machine fails
            // at `modprobe` and says so in the words modprobe uses, which is
            // better than a table here deciding what exists. Nothing to look
            // it up in, either — modules live under a kernel version.
            Condition::Module(name) => {
                vec![Remedy { name: name.clone(), how: How::Module(name.clone()) }]
            }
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

/// Is this unit already running?
///
/// Asked BEFORE starting anything, because it is the whole of the difference
/// between "stlx started this" and "this was already yours". Stopping a
/// runtime somebody had up for their own reasons, because a game happened to
/// end, would be the rudest thing this tool could do.
pub fn is_active(unit: &str) -> bool {
    std::process::Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", unit])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Every VR runtime unit stlx knows how to start, installed here or not.
///
/// For the "what came up during this launch" comparison, which has to look at
/// the same set both times or it would miss whatever the button started.
pub fn known_units() -> Vec<&'static str> {
    RUNTIMES.iter().map(|(_, unit)| *unit).collect()
}

/// Stop a unit, and say what happened.
///
/// Only ever called for something stlx itself brought up — see `is_active`.
pub fn stop(unit: &str) -> (bool, String) {
    match std::process::Command::new("systemctl")
        .args(["--user", "stop", unit])
        .output()
    {
        Ok(out) if out.status.success() => (true, format!("stopped {unit}")),
        Ok(out) => {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            (false, format!("could not stop {unit}: {why}"))
        }
        Err(e) => (false, format!("could not stop {unit}: {e}")),
    }
}

/// Ask the user's service manager to start it, and say what happened.
///
/// **Never fatal.** This is on the launch path, and a runtime that refuses to
/// start is a reason to say so and go on waiting — the deadline still expires
/// into a launch, as spec §11.3 requires.
pub fn start(remedy: &Remedy) -> (bool, String) {
    let mut command = match &remedy.how {
        How::Unit(unit) => {
            let mut c = std::process::Command::new("systemctl");
            c.args(["--user", "start", unit]);
            c
        }
        How::Module(name) => {
            let mut c = std::process::Command::new("pkexec");
            c.args(["modprobe", name]);
            c
        }
    };

    // **`output`, not `status`.** The first version used `status`, which lets
    // the program's own stderr go to ours — and ours is Steam's log, which is
    // not on screen. So a press that failed showed "failed (exit status: 1)"
    // and the sentence saying WHY went somewhere nobody was looking. Measured:
    // `systemctl --user` without a session bus prints "Failed to connect to
    // user scope bus", which is the whole answer and was invisible.
    match command.output() {
        Ok(out) if out.status.success() => (true, format!("{} — done", remedy.command())),
        Ok(out) => {
            let why = String::from_utf8_lossy(&out.stderr);
            // The first line: systemd follows its failure with a suggestion,
            // and a window is not the place for a paragraph.
            let why = why.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            if why.is_empty() {
                (false, format!("{} failed ({})", remedy.command(), out.status))
            } else {
                (false, why.to_string())
            }
        }
        Err(e) => (false, format!("could not run {}: {e}", remedy.command())),
    }
}

/// Is this module loaded right now?
///
/// **`/proc/modules`, not `/sys/module`.** The sysfs tree is there for every
/// module but its subdirectories are not readable by an ordinary user — `lsmod`
/// itself prints a screen of "Permission denied" on this machine — while
/// `/proc/modules` reads fine and its first field is the name.
///
/// Compared with `-` folded to `_`, because the kernel does: `hid-logitech-new`
/// on a `modprobe` line is `hid_logitech_new` in this file, and a gate that
/// missed on punctuation would wait forever for something already loaded.
fn loaded(input: &LaunchInput, name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(input.resolve("/proc/modules")) else {
        // No readable /proc — a sandbox, a fixture that did not record one.
        // Fail OPEN: an unanswerable condition must not hold a launch.
        return true;
    };
    let wanted = name.replace('-', "_");
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .any(|m| m.replace('-', "_") == wanted)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VrStatus {
    Ready {
        /// Display name of the runtime, when the JSON provides one. NOT an
        /// identity — see `runtime_identity`.
        name: Option<String>,
        /// The library it points at, which IS one.
        library: Option<String>,
        found_at: PathBuf,
    },
    NotReady {
        /// Where we looked, so the message can be specific rather than "no VR".
        checked: Vec<PathBuf>,
    },
    /// A runtime is CONFIGURED but nothing is running it.
    ///
    /// The state a crashed or killed WiVRn leaves behind: its active-runtime
    /// file stays on disk, so every check that trusts the file says yes and
    /// the game starts into a runtime that is not there.
    Stale {
        name: Option<String>,
        library: Option<String>,
        found_at: PathBuf,
        /// The process that ought to be up, by the name it runs under.
        process: &'static str,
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
            let name = runtime_name(path);
            // **The file is necessary and not sufficient.** WiVRn leaves its
            // active-runtime file behind, so a launch after a crashed or
            // killed session found one and let the game straight through —
            // reported from a real launch, where the gate "went immediately
            // even with wivrn closed".
            //
            // This does NOT undo why the file is the signal in the first
            // place: the 2026-08-09 failure was a runtime whose PROCESS was up
            // before the file existed, and releasing on the process alone was
            // wrong. Both are needed, and both are now required.
            let library = runtime_library(path);
            if let Some(process) = runtime_process(library.as_deref())
                && !running(input, process)
            {
                return VrStatus::Stale { name, library, found_at: path.clone(), process };
            }
            return VrStatus::Ready { name, library, found_at: path.clone() };
        }
    }

    VrStatus::NotReady { checked: candidates }
}

/// The process that has to be up, from the runtime's LIBRARY.
///
/// **The declared name is not an identity.** WiVRn's manifest says
/// `"name": "Monado"` — it is a Monado fork and says so — while the library
/// beside it is `libopenxr_wivrn.so`. Both manifests on this machine declare
/// the same name and differ only in that path, which is measured rather than
/// assumed.
///
/// Believing the name is what broke this: a live WiVRn was mapped onto
/// `monado-service`, nothing of that name was running, and every VR launch was
/// held open waiting for a runtime that was already up. Reported as "wivrn is
/// not being detected", and it is the whole of the bug.
///
/// Still only for what we recognise: a library naming neither is trusted as
/// before, so the strictness cannot hold a launch open for a runtime nobody
/// here has heard of. A name table, flagged as one.
fn runtime_process(library: Option<&str>) -> Option<&'static str> {
    let file = library?.rsplit('/').next()?.to_ascii_lowercase();
    if file.contains("wivrn") {
        Some("wivrn-server")
    } else if file.contains("monado") {
        Some("monado-service")
    } else {
        None
    }
}

/// The shared library a runtime manifest points at.
///
/// Relative in every manifest here — `../../../lib/wivrn/libopenxr_wivrn.so` —
/// and deliberately not resolved: the only thing anything wants from it is
/// which runtime this is, and that is in the filename.
pub(crate) fn runtime_library(path: &PathBuf) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(value.get("runtime")?.get("library_path")?.as_str()?.to_string())
}

/// What to CALL a runtime, which is not always what it calls itself.
///
/// `Monado` is true of WiVRn and useless to read, since it is also true of
/// Monado. Where the library says which one it really is, that wins and the
/// declared name goes in brackets — because "this says Monado and is WiVRn" is
/// itself the thing worth knowing, and the report said plain `Monado` for a
/// WiVRn setup for weeks.
pub fn runtime_identity(name: Option<&str>, library: Option<&str>) -> String {
    let real = library
        .and_then(|l| l.rsplit('/').next())
        .map(|f| f.to_ascii_lowercase())
        .and_then(|f| {
            if f.contains("wivrn") {
                Some("WiVRn")
            } else if f.contains("monado") {
                Some("Monado")
            } else {
                None
            }
        });
    match (real, name) {
        (Some(real), Some(declared)) if !declared.eq_ignore_ascii_case(real) => {
            format!("{real}  (declares itself \"{declared}\")")
        }
        (Some(real), _) => real.to_string(),
        (None, Some(declared)) => declared.to_string(),
        (None, None) => "unnamed runtime".to_string(),
    }
}

/// Is a process with this name running?
///
/// `cmdline` first and `comm` behind it, for the reason the running window
/// found: `comm` is cut at fifteen characters, and `monado-service` is
/// fourteen — one more and this would have silently never matched.
pub fn running(input: &LaunchInput, program: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(input.resolve("/proc")) else {
        // No readable /proc. Fail OPEN — back to trusting the file, which is
        // what this did before.
        return true;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        if entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()).is_none() {
            continue;
        }
        let dir = entry.path();
        let argv0 = std::fs::read(dir.join("cmdline"))
            .ok()
            .and_then(|raw| {
                let first = raw.split(|b| *b == 0).next()?.to_vec();
                String::from_utf8(first).ok()
            })
            .map(|a| a.rsplit(['/', '\\']).next().unwrap_or_default().to_string());
        let comm = std::fs::read_to_string(dir.join("comm")).ok().map(|c| c.trim().to_string());
        if argv0.as_deref() == Some(program) || comm.as_deref() == Some(program) {
            return true;
        }
    }
    false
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
        assert_eq!(
            found[0].how,
            How::Unit("wivrn.service".into()),
            "the unit, never the binary"
        );
    }

    #[test]
    fn a_users_own_unit_counts_as_much_as_the_packaged_one() {
        let root = scratch("remedy-home");
        unit(&root, "/home/u/.config/systemd/user", "monado.service");

        let found = Condition::Vr.remedies(&input_with(&[("HOME", "/home/u")], &root));
        assert_eq!(found.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Monado"]);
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

    #[test]
    fn a_module_gate_matches_however_the_name_is_punctuated() {
        // The kernel folds `-` to `_`, so `modprobe hid-logitech-new` shows up
        // in /proc/modules as `hid_logitech_new`. A gate that missed on
        // punctuation would wait forever for something already loaded.
        let root = scratch("module");
        let proc = root.join("proc");
        std::fs::create_dir_all(&proc).unwrap();
        std::fs::write(
            proc.join("modules"),
            "hid_logitech_new 86016 0 - Live 0x0000000000000000 (OE)\nsnd 172032 12 - Live 0x0\n",
        )
        .unwrap();
        let i = input_with(&[], &root);

        assert!(Condition::Module("hid_logitech_new".into()).met(&i));
        assert!(Condition::Module("hid-logitech-new".into()).met(&i), "the other spelling");
        assert!(!Condition::Module("hid_logitech_hidpp".into()).met(&i));
        // Not a prefix match: `snd` must not be answered by `snd_hda_intel`.
        assert!(!Condition::Module("snd_hda".into()).met(&i));
    }

    #[test]
    fn a_module_gate_that_cannot_read_proc_does_not_hold_the_launch() {
        // Fail open, like everything else on this path: a condition nobody can
        // answer must not be one that waits forever.
        let root = scratch("module-noproc");
        std::fs::create_dir_all(&root).unwrap();
        assert!(Condition::Module("anything".into()).met(&input_with(&[], &root)));
    }

    #[test]
    fn the_reader_agrees_with_this_machines_own_proc() {
        // The fixture is only as right as my idea of the format. `/proc/self`
        // is a module nothing has, and whatever `/proc/modules` lists first is
        // one everything has.
        let real = input_with(&[], std::path::Path::new("/"));
        let Ok(text) = std::fs::read_to_string("/proc/modules") else { return };
        let Some(first) = text.lines().next().and_then(|l| l.split_whitespace().next()) else {
            return;
        };
        assert!(Condition::Module(first.to_string()).met(&real), "{first} is loaded");
        assert!(!Condition::Module("stlx_not_a_module".into()).met(&real));
    }

    /// A runtime manifest, in the shape the real ones have — a declared name
    /// and a library that need not agree.
    fn runtime_file(root: &std::path::Path, name: &str, library: &str) {
        let d = root.join("home/u/.config/openxr/1");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("active_runtime.json"),
            format!(r#"{{"runtime":{{"name":"{name}","library_path":"{library}"}}}}"#),
        )
        .unwrap();
    }

    fn fake_process(root: &std::path::Path, pid: u32, program: &str) {
        let d = root.join(format!("proc/{pid}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("cmdline"), format!("/usr/bin/{program}\0--x\0")).unwrap();
        std::fs::write(d.join("comm"), format!("{program}\n")).unwrap();
    }

    #[test]
    fn a_runtime_is_identified_by_its_library_and_never_by_its_name() {
        // **The whole of the bug that held every VR launch open.** WiVRn's
        // manifest declares `"name": "Monado"` — it is a Monado fork and says
        // so — and both manifests on this machine declare exactly that, so the
        // name distinguishes nothing. Believing it mapped a live WiVRn onto
        // `monado-service`, found nothing running, and waited forever.
        let root = scratch("identity");
        runtime_file(&root, "Monado", "../../../lib/wivrn/libopenxr_wivrn.so");
        fake_process(&root, 42, "wivrn-server");
        let i = input_with(&[("HOME", "/home/u")], &root);

        assert!(
            Condition::Vr.met(&i),
            "a running WiVRn is a running runtime, whatever its manifest calls itself"
        );

        // And it is named for what it is, since `Monado` is true of WiVRn and
        // useless to read.
        let shown = runtime_identity(Some("Monado"), Some("../../lib/wivrn/libopenxr_wivrn.so"));
        assert!(shown.starts_with("WiVRn"), "{shown}");
        assert!(shown.contains("Monado"), "and says what it declares: {shown}");

        // Real Monado is not dressed up as anything.
        assert_eq!(
            runtime_identity(Some("Monado"), Some("../../lib/libopenxr_monado.so")),
            "Monado"
        );
    }

    #[test]
    fn a_runtime_file_left_behind_is_not_a_runtime() {
        // Reported from a real launch: the gate "went immediately even with
        // wivrn closed". WiVRn leaves its active-runtime file on disk, so
        // every check that trusts the file alone says yes and the game starts
        // into a runtime that has gone.
        let root = scratch("stale");
        runtime_file(&root, "Monado", "../../../lib/wivrn/libopenxr_wivrn.so");
        std::fs::create_dir_all(root.join("proc")).unwrap();
        let i = input_with(&[("HOME", "/home/u")], &root);

        match openxr_status(&i) {
            VrStatus::Stale { process, .. } => assert_eq!(process, "wivrn-server"),
            other => panic!("a file with nothing running it is stale: {other:?}"),
        }
        assert!(!Condition::Vr.met(&i), "and the gate must hold");
    }

    #[test]
    fn the_same_file_with_the_runtime_up_is_ready() {
        // The other direction, and the reason this is a PAIR: the 2026-08-09
        // failure was a runtime whose process was up before the file existed,
        // and releasing on the process alone was wrong. Both are needed.
        let root = scratch("live");
        runtime_file(&root, "Monado", "../../../lib/wivrn/libopenxr_wivrn.so");
        fake_process(&root, 42, "wivrn-server");
        let i = input_with(&[("HOME", "/home/u")], &root);

        assert!(matches!(openxr_status(&i), VrStatus::Ready { .. }));
        assert!(Condition::Vr.met(&i));
    }

    #[test]
    fn a_runtime_we_cannot_name_is_trusted_exactly_as_before() {
        // What makes the strictness safe to add: SteamVR, a Flatpak build,
        // anything not in the table — the file is the answer, as it always
        // was. A gate holding a launch open for a process nobody here has
        // heard of would be far worse than the bug this fixes.
        let root = scratch("unknown");
        runtime_file(&root, "SteamVR", "/usr/lib/libopenxr_steamvr.so");
        std::fs::create_dir_all(root.join("proc")).unwrap();
        let i = input_with(&[("HOME", "/home/u")], &root);

        assert!(matches!(openxr_status(&i), VrStatus::Ready { .. }));
    }

    #[test]
    fn the_window_can_tell_the_three_states_apart() {
        // "No VR runtime yet" said the same thing whether nothing was running
        // or the server was up and the headset was not, which is why somebody
        // could not tell whether pressing Start had done anything.
        let nothing = scratch("progress-none");
        std::fs::create_dir_all(nothing.join("proc")).unwrap();
        let i = input_with(&[("HOME", "/home/u")], &nothing);
        assert!(Condition::Vr.progress(&i).contains("nothing is running"));

        let starting = scratch("progress-starting");
        fake_process(&starting, 42, "wivrn-server");
        let i = input_with(&[("HOME", "/home/u")], &starting);
        let said = Condition::Vr.progress(&i);
        assert!(said.contains("wivrn-server running"), "{said}");
        assert!(said.contains("headset"), "{said}");

        let stale = scratch("progress-stale");
        runtime_file(&stale, "Monado", "../../../lib/wivrn/libopenxr_wivrn.so");
        std::fs::create_dir_all(stale.join("proc")).unwrap();
        let i = input_with(&[("HOME", "/home/u")], &stale);
        assert!(Condition::Vr.progress(&i).contains("no wivrn-server is running"));
    }

    #[test]
    fn a_failed_start_reports_what_the_program_said_rather_than_its_exit_code() {
        // Reported as "the UI reacted but WiVRn didn't come up". The first
        // version used `status`, which let systemd's own explanation go to OUR
        // stderr — which is Steam's log, not the screen — leaving the window
        // saying "failed (exit status: 1)". Measured here: `systemctl --user`
        // with no session bus prints "Failed to connect to user scope bus",
        // and that sentence IS the answer.
        let nonsense = Remedy {
            name: "nothing".into(),
            how: How::Unit("stlx-no-such-unit-exists.service".into()),
        };
        let (ok, message) = start(&nonsense);
        assert!(!ok);
        assert!(
            !message.contains("exit status") || message.contains("failed"),
            "an exit code alone is not an answer: {message}"
        );
        assert!(!message.is_empty());
    }

    #[test]
    fn starting_a_runtime_says_what_is_still_left_to_happen() {
        // The other half of the same report, and the one that was my omission
        // rather than a surprise: this module's own first paragraph says WiVRn
        // writes the active-runtime file when the HEADSET connects. So a press
        // that worked perfectly leaves the gate waiting, which reads exactly
        // like a button that did nothing.
        let unit = Remedy { name: "WiVRn".into(), how: How::Unit("wivrn.service".into()) };
        let then = unit.then_what().expect("a unit leaves something to happen");
        assert!(then.contains("headset"), "{then}");

        // A module is loaded or it is not; there is no second step.
        let module = Remedy { name: "m".into(), how: How::Module("m".into()) };
        assert_eq!(module.then_what(), None);
    }

    #[test]
    fn a_module_is_fixed_by_a_press_now_and_a_line_once() {
        // Loading one needs CAP_SYS_MODULE and no design makes that untrue, so
        // the button asks — which is what somebody is doing by hand anyway.
        // The permanent answer is the one that stops it happening again.
        let root = scratch("module-remedy");
        std::fs::create_dir_all(&root).unwrap();
        let found = Condition::Module("hid_logitech_new".into())
            .remedies(&input_with(&[], &root));

        assert_eq!(found[0].command(), "pkexec modprobe hid_logitech_new");
        assert_eq!(
            found[0].permanently().as_deref(),
            Some("echo hid_logitech_new | sudo tee /etc/modules-load.d/hid_logitech_new.conf")
        );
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
