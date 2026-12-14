//! Settings stlx applies to launches it is already sitting in.
//!
//! This is the one piece of state the tool owns (spec §3). Everything else —
//! snapshots, prefix reads — is an observation. Three rules make owning it
//! survivable:
//!
//! 1. **Absent config means the tool behaves exactly as it does with none.**
//!    A pure inspector. Nothing needs initialising.
//! 2. **Unparseable config is moved aside, not migrated and not silently
//!    dropped.** Schema evolution stays an `rm` — with a preservation step so
//!    nobody loses work quietly.
//! 3. **Config can add to a launch. It can never prevent one** (spec §9).
//!
//! TOML rather than JSON because the recovery path is a human opening the file
//! after a move-aside, and because it is the only file here anyone hand-edits.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    /// Applied to every game.
    #[serde(default)]
    pub defaults: Settings,
    /// Per-appid, overriding `defaults`.
    #[serde(default)]
    pub games: BTreeMap<String, Settings>,
}

/// A program you told stlx about.
///
/// Deliberately not a shell string. Splitting one means inventing quoting
/// rules, and a path with a space in it is the normal case on a machine with
/// games on it — so the program is one field and its arguments are a list,
/// and there is nothing to get wrong.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// What to call it on screen.
    pub name: String,
    /// The program. A `.exe` goes through this launch's wine; anything else is
    /// started directly, and a bare name is looked up on `PATH`.
    pub run: String,
    /// Arguments, each one argument however many spaces it holds. `{wine}`,
    /// `{prefix}` and the other names in `engine::helpers::PLACES` are
    /// replaced with this launch's own when the button is pressed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Variables to start it with, values taking the same `{names}`. For a
    /// script that finds the launch itself but takes an override, like
    /// `QVFR_WINE = "{wine}"`. Every tool is also given the launch's context
    /// as `STLX_*` variables and `STEAM_COMPAT_DATA_PATH`; see `PLACES`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// One line saying what it is for. Yours, since we cannot know.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub what: String,
    /// Whether it makes sense to have open WHILE the game runs.
    ///
    /// Off by default, and that is the safe direction: most things that touch
    /// a prefix must not touch it while a game is using it, and the button
    /// that queues something alongside a launch only appears for tools that
    /// say they belong there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub during: bool,
}

/// What can be set, at either scope.
///
/// Every field is optional so that "unset at this scope" and "set to a falsy
/// value" stay distinguishable — which is the whole point of provenance.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The game's name, for whoever opens this file: a section headed
    /// `[games.1066890]` says nothing about which game it is.
    ///
    /// **Read by nothing.** stlx writes it when it saves settings for a game
    /// whose name it knows, and leaves one you edited alone. First, so it
    /// lands on the line under the header. Not a comment, because this file
    /// is rewritten whole on every save and a comment would not survive it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Environment variables to add or override.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The OTHER value for a variable — the one it is not using right now.
    ///
    /// Never merged into a launch, so what is here has no effect until it is
    /// swapped back into `env`. Two uses, and they are the same operation:
    ///
    /// - **Off.** The value sits here and nothing is active, so a global
    ///   default underneath becomes visible again. "Disabled" and "deleted"
    ///   are different things, and this is the difference.
    /// - **A against B.** Both sides hold a value and swapping alternates
    ///   them, which is what testing two `RUST_LOG` settings actually is.
    ///
    /// Deliberately NOT profiles: one variable, two states, no names, no
    /// ordering, nothing switched as a set. A named set of settings brings
    /// inheritance and "which one am I in" with it, and answering those
    /// questions is most of what this tool exists to avoid.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub alt: BTreeMap<String, String>,
    /// Commands to wrap the launch with, outermost first —
    /// e.g. `["gamemoderun", "mangohud"]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wrappers: Vec<String>,
    /// Arguments to put AFTER the game's command — what `%command% -dx11`
    /// does in Steam's own launch options. `env` is the half of that line in
    /// front of `%command%`; this is the half behind it.
    ///
    /// A list, one entry per argument, for the reason `Tool` gives: a string
    /// would need quoting rules, and a path with a space in it is normal here.
    ///
    /// **These add up, like `tools`**: every game's first, then this game's.
    /// An argument has no name to override by, so the only alternative is a
    /// game's list silently dropping the defaults, which is the surprise
    /// `tools` already declined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Controllers the game should not see, as `0xVVVV/0xPPPP` (see
    /// `engine::hide_devices`). These add up too, for the reason `args` gives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hide_devices: Vec<String>,
    /// Run the game inside gamescope, outside every other wrapper.
    ///
    /// A switch apart from its flags, so turning it off keeps them: the flags
    /// are the part that took finding (`-W 2560 -H 1440 -f`), and the switch
    /// is the part you try with and without. `Some(false)` is a game turning
    /// off what every game has on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamescope: Option<bool>,
    /// gamescope's own flags, one entry each, without the `--` that ends them.
    /// A game's replace every game's, like `wrappers`: two resolutions do not
    /// add up to anything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gamescope_args: Vec<String>,
    /// The CPUs to keep the game on, in the kernel's own list format
    /// (`0-5,12-17`), so the file reads like `lscpu` does. A game's replaces
    /// every game's. See `engine::cpu_topology`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<String>,
    /// Programs to open WHEN the game opens, and close when it closes.
    ///
    /// Kept here rather than asked for each launch, because it is the same
    /// answer every time: a wheel panel belongs with a racing game and with
    /// nothing else. Whole paths, since that is what gets started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub with_game: Vec<String>,
    /// Programs of your own, offered beside the ones stlx knows about.
    ///
    /// The built-in list is a table of things we know exist; this is for
    /// everything else — an injector, a mod manager, a script. A `.exe` is run
    /// through THIS launch's own wine against THIS launch's prefix, which is
    /// the same reconstruction the Commands section prints.
    ///
    /// **These add up rather than replacing.** Every other setting here is one
    /// value and the game's answer wins; a tool list is not a value, it is
    /// what is available — and a game-specific entry silently hiding the four
    /// you set globally would be a surprise with no upside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    /// Which compatibility tool provides the Windows layer, by the name Steam
    /// stores — `"proton-cachyos-11.0-20260703-slr-x86_64"`, `"Proton-stl"`.
    ///
    /// This is the choice Steam's own "force a specific compatibility tool"
    /// dropdown can no longer express once stlx is the thing selected in it
    /// (spec §15). `None` means whatever Steam picked, which is the answer
    /// whenever nobody has said otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat_tool: Option<String>,
    /// Hold the launch until an OpenXR runtime exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_for_vr: Option<bool>,
    /// systemd user units to start before waiting, if they are not already up.
    ///
    /// The answer to the commonest VR failure there is: forgetting to start
    /// the runtime. Waiting for something nobody is going to start is a gate
    /// that only ever times out, so this starts it and the gate resolves
    /// itself — usually before the window has had time to appear.
    ///
    /// Only tried when a gate would otherwise wait. A launch that is already
    /// ready starts nothing, so this costs nothing on the days you remembered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_for_gate: Vec<String>,
    /// Stop, when the game ends, whatever stlx started for the gate.
    ///
    /// **Only what stlx started.** What was already running when the launch
    /// began stays running: stopping a runtime somebody had up for their own
    /// reasons, because a game happened to end, would be the rudest thing this
    /// tool could do. Which is why it is a comparison rather than a list —
    /// active before, active after, and only the difference is stopped.
    ///
    /// Off by default. On, it gives the thing this is for: every launch from
    /// the same slate, with nothing left over from the last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_after_gate: Option<bool>,
    /// Hold until a controller is attached. Empty string means any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_for_input: Option<String>,
    /// Hold until a kernel module is loaded — `"hid_logitech_new"`.
    ///
    /// The case waiting for the DEVICE cannot cover: a wheel with its proper
    /// driver missing still shows up, bound to `hid-generic`, so a gate
    /// watching for the device is satisfied while force feedback is not there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_for_module: Option<String>,
    /// Seconds a gate may hold a launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_timeout_secs: Option<u64>,
    /// Seconds to wait AFTER the condition is met, before launching.
    ///
    /// Because "the file is there" and "the runtime will accept a session"
    /// are not the same instant. Reported from a real launch: MSFS started
    /// without XR because the gate released the moment WiVRn wrote its
    /// active-runtime file, and the runtime was not ready to be used yet.
    ///
    /// Only after a WAIT. A launch whose condition was already met does not
    /// pause — the runtime has been up for however long, and there is nothing
    /// to settle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_settle_secs: Option<u64>,
}

/// Where a resolved value came from. This is the answer to the very first
/// question that motivated the project: "am I setting this just for this game,
/// or globally?"
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Default,
    Game,
}

/// A setting resolved across both scopes, remembering which one won.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved<T> {
    pub value: T,
    pub origin: Origin,
}

impl Config {
    pub fn new() -> Self {
        Config { version: CONFIG_VERSION, ..Default::default() }
    }

    /// Per-game settings layered over defaults, with provenance kept.
    ///
    /// Environment variables merge key by key rather than wholesale, so a game
    /// that sets one variable does not discard the defaults' others.
    pub fn resolve(&self, key: &str) -> ResolvedSettings {
        let game = self.games.get(key);

        let mut env: BTreeMap<String, Resolved<String>> = self
            .defaults
            .env
            .iter()
            .map(|(k, v)| (k.clone(), Resolved { value: v.clone(), origin: Origin::Default }))
            .collect();
        if let Some(g) = game {
            for (k, v) in &g.env {
                env.insert(k.clone(), Resolved { value: v.clone(), origin: Origin::Game });
            }
        }

        // Concatenated, not picked: see `Settings::tools`. Defaults first, so
        // the order on screen is the order in the file read top to bottom.
        let mut tools = self.defaults.tools.clone();
        if let Some(g) = game {
            tools.extend(g.tools.iter().cloned());
        }

        // Concatenated with provenance kept per argument: see `Settings::args`.
        let at = |args: &[String], origin: Origin| -> Vec<Resolved<String>> {
            args.iter().map(|a| Resolved { value: a.clone(), origin }).collect()
        };
        let mut args = at(&self.defaults.args, Origin::Default);
        if let Some(g) = game {
            args.extend(at(&g.args, Origin::Game));
        }
        let mut hide_devices = at(&self.defaults.hide_devices, Origin::Default);
        if let Some(g) = game {
            hide_devices.extend(at(&g.hide_devices, Origin::Game));
        }

        // On or off by the nearer scope; the flags by the nearer scope that
        // has any, so a game can turn gamescope on and inherit the flags.
        let gamescope = pick(self.defaults.gamescope, game.and_then(|g| g.gamescope))
            .filter(|on| on.value)
            .map(|on| Resolved {
                value: pick(
                    (!self.defaults.gamescope_args.is_empty())
                        .then(|| self.defaults.gamescope_args.clone()),
                    game.and_then(|g| (!g.gamescope_args.is_empty()).then(|| g.gamescope_args.clone())),
                )
                .map(|r| r.value)
                .unwrap_or_default(),
                origin: on.origin,
            });

        ResolvedSettings {
            env,
            tools,
            args,
            hide_devices,
            gamescope,
            cpus: pick(self.defaults.cpus.clone(), game.and_then(|g| g.cpus.clone())),
            wrappers: pick(
                (!self.defaults.wrappers.is_empty()).then(|| self.defaults.wrappers.clone()),
                game.and_then(|g| (!g.wrappers.is_empty()).then(|| g.wrappers.clone())),
            ),
            with_game: pick(
                (!self.defaults.with_game.is_empty()).then(|| self.defaults.with_game.clone()),
                game.and_then(|g| (!g.with_game.is_empty()).then(|| g.with_game.clone())),
            ),
            compat_tool: pick(
                self.defaults.compat_tool.clone(),
                game.and_then(|g| g.compat_tool.clone()),
            ),
            wait_for_vr: pick(self.defaults.wait_for_vr, game.and_then(|g| g.wait_for_vr)),
            start_for_gate: pick(
                (!self.defaults.start_for_gate.is_empty())
                    .then(|| self.defaults.start_for_gate.clone()),
                game.and_then(|g| {
                    (!g.start_for_gate.is_empty()).then(|| g.start_for_gate.clone())
                }),
            ),
            stop_after_gate: pick(
                self.defaults.stop_after_gate,
                game.and_then(|g| g.stop_after_gate),
            ),
            wait_for_input: pick(
                self.defaults.wait_for_input.clone(),
                game.and_then(|g| g.wait_for_input.clone()),
            ),
            wait_for_module: pick(
                self.defaults.wait_for_module.clone(),
                game.and_then(|g| g.wait_for_module.clone()),
            ),
            gate_timeout_secs: pick(
                self.defaults.gate_timeout_secs,
                game.and_then(|g| g.gate_timeout_secs),
            ),
            gate_settle_secs: pick(
                self.defaults.gate_settle_secs,
                game.and_then(|g| g.gate_settle_secs),
            ),
        }
    }
}

fn pick<T>(default: Option<T>, game: Option<T>) -> Option<Resolved<T>> {
    match (default, game) {
        (_, Some(v)) => Some(Resolved { value: v, origin: Origin::Game }),
        (Some(v), None) => Some(Resolved { value: v, origin: Origin::Default }),
        (None, None) => None,
    }
}

#[derive(Debug, Default, Clone)]
pub struct ResolvedSettings {
    pub env: BTreeMap<String, Resolved<String>>,
    /// Defaults' tools followed by this game's. No provenance, because there
    /// is no conflict to resolve: they all apply.
    pub tools: Vec<Tool>,
    /// Every game's arguments, then this game's, each remembering its scope.
    pub args: Vec<Resolved<String>>,
    /// Every game's hidden controllers, then this game's.
    pub hide_devices: Vec<Resolved<String>>,
    /// gamescope's flags when it is on, from the scope that turned it on.
    pub gamescope: Option<Resolved<Vec<String>>>,
    /// The CPU list as written; parsed where it is applied, so a bad one is
    /// reported there rather than failing the whole file.
    pub cpus: Option<Resolved<String>>,
    pub wrappers: Option<Resolved<Vec<String>>>,
    pub with_game: Option<Resolved<Vec<String>>>,
    pub compat_tool: Option<Resolved<String>>,
    pub wait_for_vr: Option<Resolved<bool>>,
    pub start_for_gate: Option<Resolved<Vec<String>>>,
    pub stop_after_gate: Option<Resolved<bool>>,
    pub wait_for_input: Option<Resolved<String>>,
    pub wait_for_module: Option<Resolved<String>>,
    pub gate_timeout_secs: Option<Resolved<u64>>,
    pub gate_settle_secs: Option<Resolved<u64>>,
}

/// `$XDG_CONFIG_HOME/stlx/config.toml`.
pub fn path(env: &BTreeMap<String, String>) -> PathBuf {
    let home = env.get("HOME").cloned().unwrap_or_default();
    let base = env
        .get("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("{}/.config", home.trim_end_matches('/')));
    PathBuf::from(base).join("stlx").join("config.toml")
}

/// What happened while loading, for the caller to surface.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    /// No config exists. The tool behaves as a pure inspector.
    Absent,
    Loaded,
    /// Could not be parsed, so it was renamed and defaults are in use.
    MovedAside { moved_to: PathBuf, error: String },
}

/// Load config, never failing.
///
/// An unparseable file is renamed rather than migrated or discarded: schema
/// evolution stays cheap, and nobody loses settings silently. The rename never
/// overwrites an earlier casualty.
pub fn load(path: &Path, now_unix: u64) -> (Config, LoadOutcome) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Config::new(), LoadOutcome::Absent);
    };

    match toml::from_str::<Config>(&text) {
        Ok(cfg) => (cfg, LoadOutcome::Loaded),
        Err(e) => {
            let moved_to = unique_aside(path, now_unix);
            let _ = std::fs::rename(path, &moved_to);
            (Config::new(), LoadOutcome::MovedAside { moved_to, error: e.to_string() })
        }
    }
}

fn unique_aside(path: &Path, now_unix: u64) -> PathBuf {
    let base = format!("{}.unparseable-{now_unix}", path.display());
    if !Path::new(&base).exists() {
        return PathBuf::from(base);
    }
    for n in 1u32.. {
        let candidate = format!("{base}-{n}");
        if !Path::new(&candidate).exists() {
            return PathBuf::from(candidate);
        }
    }
    unreachable!()
}

pub fn save(path: &Path, cfg: &Config) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = toml::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-cfg-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("config.toml")
    }

    #[test]
    fn tools_add_up_where_every_other_setting_replaces() {
        // A tool list is not a value, it is what is available — and a
        // game-specific entry silently hiding the ones set globally would be a
        // surprise with no upside. Round-tripped through TOML, because the
        // shape somebody has to type is half of whether this is usable.
        let text = r#"
version = 1

[[defaults.tools]]
name = "protontricks"
run = "protontricks"

[[games."560130".tools]]
name = "UEVR"
run = "/home/me/uevr/UEVRInjector.exe"
args = ["--attach"]
what = "VR injector"
during = true
"#;
        let cfg: Config = toml::from_str(text).expect("the shape people have to type");

        let mine = cfg.resolve("560130");
        let names: Vec<&str> = mine.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["protontricks", "UEVR"], "defaults first, then the game's");
        assert_eq!(mine.tools[1].args, ["--attach"]);
        assert!(mine.tools[1].during);

        // And another game gets only the defaults.
        assert_eq!(cfg.resolve("440").tools.len(), 1);
    }

    #[test]
    fn what_to_start_before_waiting_resolves_like_every_other_setting() {
        let text = r#"
version = 1

[defaults]
wait_for_vr = true
start_for_gate = ["wivrn.service"]
"#;
        let cfg: Config = toml::from_str(text).expect("the shape people have to type");
        let mine = cfg.resolve("560130");

        assert_eq!(mine.start_for_gate.as_ref().unwrap().value, ["wivrn.service"]);
        assert_eq!(mine.start_for_gate.as_ref().unwrap().origin, Origin::Default);
    }

    #[test]
    fn a_config_using_every_setting_loads_and_is_not_moved_aside() {
        // **`deny_unknown_fields` makes a serde mistake destructive.** A key
        // this file cannot parse does not warn: the whole config is renamed
        // out of the way and the launch runs with none of it. That is right —
        // silently ignoring half of somebody's settings would be worse — but
        // it means one wrong `#[serde(...)]` costs a reader everything they
        // configured, and they would find out at a game launch.
        //
        // So every setting appears here, written the way somebody would type
        // it, through the REAL loader rather than `from_str`. Adding a field
        // without adding it here leaves that field untested; adding it wrongly
        // fails on the line below rather than on somebody's machine.
        let text = r#"
version = 1

[defaults]
wrappers = ["gamemoderun"]
with_game = ["/usr/bin/oversteer"]
wait_for_vr = true
wait_for_input = "Logitech"
wait_for_module = "hid_logitech_new"
start_for_gate = ["wivrn.service"]
stop_after_gate = true
gate_timeout_secs = 180
gate_settle_secs = 5

[defaults.env]
MANGOHUD = "1"

[defaults.alt]
PROTON_LOG = "1"

[[defaults.tools]]
name = "protontricks"
run = "protontricks"

[games."813780"]
compat_tool = "proton-cachyos-11.0-20260703-slr-x86_64"

[games."813780".env]
RUST_LOG = "trace"

[[games."813780".tools]]
name = "UEVR"
run = "/home/me/uevr/UEVRInjector.exe"
args = ["--attach"]
what = "VR injector"
during = true
"#;
        let path = scratch("everything");
        std::fs::write(&path, text).unwrap();

        let (cfg, outcome) = load(&path, 0);
        assert_eq!(outcome, LoadOutcome::Loaded, "a config using every setting must load");
        assert!(path.exists(), "and must still be where the reader left it");

        // And it round-trips: what is written back is what can be read again,
        // which is what every edit made in the window depends on.
        let again: Config = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(again, cfg);

        let mine = again.resolve("813780");
        assert_eq!(mine.tools.len(), 2, "defaults' tools plus the game's");
        assert_eq!(mine.wait_for_module.as_ref().unwrap().value, "hid_logitech_new");
        assert_eq!(mine.start_for_gate.as_ref().unwrap().value, ["wivrn.service"]);
        assert_eq!(mine.gate_settle_secs.as_ref().unwrap().value, 5);
        assert!(mine.stop_after_gate.as_ref().unwrap().value);
        assert_eq!(mine.env["RUST_LOG"].value, "trace");
        assert_eq!(mine.env["MANGOHUD"].value, "1", "and the default survives beside it");
    }

    #[test]
    fn absent_config_is_not_an_error() {
        let (cfg, outcome) = load(Path::new("/nonexistent/stlx/config.toml"), 0);
        assert_eq!(outcome, LoadOutcome::Absent);
        assert_eq!(cfg.version, CONFIG_VERSION);
    }

    #[test]
    fn unparseable_config_is_moved_aside_not_lost() {
        let p = scratch("broken");
        std::fs::write(&p, "this is not toml {{{").unwrap();

        let (cfg, outcome) = load(&p, 1234);
        match outcome {
            LoadOutcome::MovedAside { moved_to, error } => {
                assert!(moved_to.exists(), "the original must be preserved");
                assert!(!p.exists(), "the bad file must not stay in place");
                assert!(!error.is_empty(), "the parse error is worth reporting");
            }
            other => panic!("expected MovedAside, got {other:?}"),
        }
        // And we carry on with defaults.
        assert!(cfg.games.is_empty());
    }

    #[test]
    fn an_unknown_field_is_a_parse_failure_not_a_silent_drop() {
        // serde ignores unknown fields by default, so a config written by a
        // NEWER stlx would parse "successfully" here while quietly discarding
        // settings — silent loss arriving through the door marked success.
        let p = scratch("future");
        std::fs::write(&p, "version = 1\n\n[games.440]\nsome_future_setting = true\n").unwrap();
        let (_, outcome) = load(&p, 1);
        assert!(matches!(outcome, LoadOutcome::MovedAside { .. }));
    }

    #[test]
    fn moving_aside_twice_does_not_overwrite_the_first_casualty() {
        let p = scratch("twice");
        std::fs::write(&p, "bad {{{").unwrap();
        let (_, first) = load(&p, 7);
        std::fs::write(&p, "also bad {{{").unwrap();
        let (_, second) = load(&p, 7);

        let (a, b) = match (first, second) {
            (LoadOutcome::MovedAside { moved_to: a, .. }, LoadOutcome::MovedAside { moved_to: b, .. }) => (a, b),
            other => panic!("{other:?}"),
        };
        assert_ne!(a, b);
        assert!(a.exists() && b.exists());
    }

    #[test]
    fn per_game_settings_override_defaults_and_remember_which_won() {
        let mut cfg = Config::new();
        cfg.defaults.env.insert("MANGOHUD".into(), "1".into());
        cfg.defaults.env.insert("PROTON_LOG".into(), "0".into());
        cfg.defaults.wait_for_vr = Some(false);

        let mut game = Settings::default();
        game.env.insert("PROTON_LOG".into(), "1".into());
        game.wait_for_vr = Some(true);
        cfg.games.insert("611670".into(), game);

        let r = cfg.resolve("611670");

        // Overridden by the game…
        assert_eq!(r.env["PROTON_LOG"].value, "1");
        assert_eq!(r.env["PROTON_LOG"].origin, Origin::Game);
        // …while the default's other variables survive: env merges key by key.
        assert_eq!(r.env["MANGOHUD"].value, "1");
        assert_eq!(r.env["MANGOHUD"].origin, Origin::Default);

        assert_eq!(r.wait_for_vr.unwrap(), Resolved { value: true, origin: Origin::Game });
    }

    #[test]
    fn a_game_with_no_entry_gets_the_defaults() {
        let mut cfg = Config::new();
        cfg.defaults.env.insert("MANGOHUD".into(), "1".into());
        let r = cfg.resolve("999");
        assert_eq!(r.env["MANGOHUD"].origin, Origin::Default);
    }

    #[test]
    fn round_trips_through_toml() {
        let p = scratch("round");
        let mut cfg = Config::new();
        cfg.defaults.wrappers = vec!["gamemoderun".into()];
        cfg.games.insert("611670".into(), Settings {
            wait_for_input: Some("Logitech".into()),
            ..Default::default()
        });

        save(&p, &cfg).unwrap();
        let (back, outcome) = load(&p, 0);
        assert_eq!(outcome, LoadOutcome::Loaded);
        assert_eq!(back, cfg);
    }
}
