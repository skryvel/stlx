//! The snapshot: the contract between the engine and any view.
//!
//! Machine-written, human-read. See spec §7 for the sections and §8 for why
//! this is JSON rather than something prettier.

use serde::{Deserialize, Serialize};

/// Bumped whenever the document shape changes. Old snapshots are DISCARDED,
/// never migrated — they are derived and disposable (spec §5.1).
pub const SCHEMA_VERSION: u32 = 16;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema: u32,

    // ---- identity (Task 7) ----
    pub appid: u64,
    /// What this game is filed under — see `engine::identity::key`. Equal to
    /// `appid` for a Steam launch, so nothing existing moves.
    pub key: String,
    pub game_name: Option<String>,
    pub is_shortcut: bool,
    /// Unix epoch seconds. Sorts correctly; needs no formatting dependency.
    pub recorded_at_unix: u64,

    // ---- resolved context ----
    /// What stlx's own config did to this launch. Empty when stlx is only
    /// looking — which is the normal case, and the reason it is worth saying
    /// out loud when it is not.
    pub applied: Vec<Change>,

    pub chain: Vec<ChainLink>,
    pub runtime: Runtime,
    pub prefix: Option<Prefix>,
    /// What the game and its prefix are stored on. A launch property: the
    /// same game moved to another drive is a different launch.
    pub filesystems: Vec<Filesystem>,
    pub env: Vec<EnvVar>,
    pub vulkan: Vulkan,
    /// The graphics cards present, and any Mesa workaround naming this game.
    /// Not an inventory — see `engine::gpu`.
    pub graphics: Graphics,
    /// Controllers, wheels and HOTAS attached at launch. A property of the
    /// launch, not of the prefix, so it belongs here.
    pub input_devices: Vec<crate::engine::input_devices::InputDevice>,
    /// Kernel features a Windows game depends on. A property of the machine,
    /// not of the launch, but it decides whether Proton's synchronisation
    /// works — and a silent fallback shows up as stutter, not as an error.
    pub kernel: Vec<Fact>,
    /// OpenXR and OpenVR: what is active, what is merely installed, and what
    /// is about to be layered on top. Empty on a machine with no VR at all.
    pub vr: Vec<Fact>,
    /// Which sound server a game will find. Wine picks its audio driver by
    /// what it can connect to, and the fallback is the silent one.
    pub audio: Vec<Fact>,
    /// MangoHUD, and which of its three config files will actually be read.
    pub overlay: Vec<Fact>,
    /// Which `dxvk.conf` this launch will read, if any. Empty for a native
    /// game, which has no DXVK.
    #[serde(default)]
    pub dxvk: Vec<Fact>,
    /// What the machine is set to do about speed at the moment of the launch:
    /// governor, energy preference, boost, GPU clocks, I/O schedulers. A
    /// baseline — gamemode and friends change it the instant the game starts,
    /// and none of that is legible afterwards without knowing where it began.
    #[serde(default)]
    pub power: Vec<Fact>,
    /// Whether anything else can be run inside this launch's container.
    /// Empty for a launch that has no container.
    #[serde(default)]
    pub container: Vec<Fact>,
    pub logs: Vec<LogTarget>,
    pub commands: Commands,

    /// True if any command entry was not valid UTF-8 and was lossily converted
    /// for display. The exec path always uses the original bytes.
    pub argv_lossy: bool,

    /// Anything the engine could not determine. Never fatal (spec §9).
    pub errors: Vec<EngineError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainLink {
    /// "slr-entry-point" | "proton" | "game" | "wrapper" | "unknown"
    pub role: String,
    pub path: String,
    pub args: Vec<String>,
    /// From the tool directory's own `version` / `toolmanifest.vdf` beside the
    /// binary. Never inferred from the path string (spec §7).
    pub version: Option<String>,
}

/// Two orthogonal facts, not one enum (spec §7.2).
///
/// An earlier draft used a `native | slr-sniper | slr-soldier | flatpak`
/// alternation. Real launches falsified it twice over: Hades runs under
/// `SteamLinuxRuntime_4`, which matches no codename in that list, and This War
/// of Mine is a *native* binary running *inside* a soldier container. So the
/// container and the Windows layer are independent, and the container is
/// recorded verbatim rather than mapped onto a list that goes stale.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Runtime {
    /// Runtime directory name verbatim, e.g. "SteamLinuxRuntime_4".
    /// `None` when the game runs outside any container.
    pub container: Option<String>,
    /// Extra entry point inside the container, e.g.
    /// "scout-on-soldier-entry-point-v2".
    pub container_shim: Option<String>,
    /// Compat tool providing the Windows layer, e.g.
    /// "proton-cachyos-11.0-20260703-slr-x86_64".
    /// `None` means the game binary is native.
    pub windows_layer: Option<String>,
    pub flatpak: bool,
    pub detected_from: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prefix {
    pub compat_data_path: String,
    pub pfx_path: String,
    pub exists: bool,
    /// The version string the prefix carries, written by whatever built it.
    ///
    /// Named for what it is. It was `wine_version`, which is wrong twice
    /// over: `CachyOS-11.0-100` is not a wine version, and the number that
    /// matters is not wine's but the one Proton compares against its own.
    pub made_by: Option<String>,
    /// What the Proton about to run calls the prefix layout it wants.
    ///
    /// Read from that tool's own script, where it is a declared constant, not
    /// guessed from the tool's name — a build id and a prefix version are
    /// different strings and only one of them is compared.
    pub wants: Option<String>,
}

/// One thing stlx's config did to this launch.
///
/// Recorded so the difference between "Steam launched it this way" and "stlx
/// made it that way" survives into a pasted bug report. Without this the tool
/// would quietly take credit — or quietly take blame — for the other's work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    /// "env" | "wrapper" | "gate"
    pub what: String,
    pub detail: String,
    /// "config-default" | "config-game" — the answer to "am I setting this
    /// just for this game, or globally?"
    pub scope: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Graphics {
    pub cards: Vec<GraphicsCard>,
    /// drirc files that name this game's executable.
    pub mesa_workarounds: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphicsCard {
    /// The sysfs node, e.g. "card1".
    pub card: String,
    /// The kernel driver bound to it — `amdgpu`, `i915`, `nvidia`. From the
    /// card's own uevent, so it is what the kernel did rather than what the
    /// hardware suggests.
    pub driver: Option<String>,
    /// `vendor:device`, lowercase.
    pub pci_id: Option<String>,
    /// Model name from the system's pci.ids, when it has one.
    pub name: Option<String>,
}

/// One observation with an optional consequence.
///
/// Shared by the kernel and VR sections because they are the same shape —
/// a label, what was found, and text only where the finding has a known
/// consequence. Two identical structs would have drifted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    pub what: String,
    pub detail: String,
    /// Set only where the absence has a known consequence.
    pub concern: Option<String>,
    /// A variable that would change this fact, and what to set it to.
    ///
    /// The engine knows things the window cannot: that `MANGOHUD=1` is what
    /// switches on the overlay, and — crucially — that it only works because
    /// a Vulkan layer on this machine declares that variable as its
    /// `enable_environment`. Offering the edit from here keeps that knowledge
    /// where it was established, and the window stays a renderer of facts.
    ///
    /// Only set where the offer is known to work. An offer that does nothing
    /// is worse than no button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<(String, String)>,

    /// The file or directory this fact is ABOUT, when it is about one.
    ///
    /// `detail` is prose that may have a path inside it, and prose cannot be
    /// opened. Without this, the row naming the MangoHud config file that wins
    /// — the one whose warning says the global file below is never read —
    /// offered nothing but "copy", and the obvious next question is "so what
    /// is in it".
    ///
    /// Truthful, like every other value: the anonymised copy carries the
    /// scrubbed form for display, and the window reads the path from the
    /// truthful snapshot so `open` reaches somewhere that exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,

    /// A file already on this machine that `path` could be started from.
    ///
    /// For the paths that are not there yet. MangoHud ships a 400-line
    /// annotated `MangoHud.conf.example`; copying it beats anything that could
    /// be written here, because it is the real list of options for the version
    /// that is actually installed, and it goes stale exactly never.
    ///
    /// Found rather than assumed, like everything else in this module — the
    /// engine looks for it, and `None` simply means this machine has not got
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,

    /// A program that would change this fact by wrapping the launch.
    ///
    /// The wrapper equivalent of `offer`, and separate from it because the two
    /// edit different things: `offer` sets a variable, this puts a program in
    /// front of the command. gamemode is the case that needed it — its entire
    /// job is the settings the power section reports, so the offer belongs on
    /// the rows saying what those settings currently are.
    ///
    /// Set only where the program is really on this machine. An offer to run
    /// through something that is not installed is a button that fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapper: Option<String>,
    /// Where the thing this fact is about is documented, when the fact knows
    /// better than its variable's prefix: the `dxvk.conf` row wants DXVK's
    /// annotated sample config, which is every option with what it does,
    /// not the project's front page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
}

impl Fact {
    /// The same fact, with where to read about it.
    pub fn documented(mut self, url: &str) -> Self {
        self.docs = Some(url.to_string());
        self
    }

    /// A fact with no opinion attached, which is most of them.
    pub fn plain(what: &str, detail: impl Into<String>) -> Self {
        Fact {
            what: what.to_string(),
            detail: detail.into(),
            concern: None,
            offer: None,
            path: None,
            example: None,
            wrapper: None,
            docs: None,
        }
    }

    /// A fact whose detail IS a path, so the row can be opened.
    pub fn at(what: &str, path: impl Into<String>) -> Self {
        let path = path.into();
        Fact { path: Some(path.clone()), ..Fact::plain(what, path) }
    }
}

/// Where one of the launch's directories lives, and whether that is a problem.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Filesystem {
    /// "prefix" | "game"
    pub what: String,
    pub path: String,
    pub mount_point: String,
    /// Verbatim from the mount table, never mapped onto a friendlier name —
    /// `fuseblk` really is all the kernel will tell us.
    pub fstype: String,
    /// Set only for filesystems with a known failure mode under wine.
    pub concern: Option<String>,
    /// Bytes available to this user, and the filesystem's size.
    ///
    /// Available rather than free: the two differ by the reserve root keeps,
    /// and reporting the larger number would say there is room for a shader
    /// cache that cannot be written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// What the mount table says this is mounted FROM — `/dev/dm-3`, `tmpfs`,
    /// a network share.
    ///
    /// Kept because it is the only route from a mount to the hardware under
    /// it. mountinfo's `major:minor` is no use for this: btrfs reports an
    /// anonymous device number (`0:28`) rather than the disk, so the source
    /// string is what leads to `/sys/class/block` and to the I/O scheduler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Every origin an environment variable can have, in display order.
///
/// Both renderers iterate THIS, so adding an origin cannot land in the engine
/// while staying invisible in the output — which is exactly what happened when
/// `config-default` and `config-game` were introduced.
pub const ENV_ORIGINS: &[&str] =
    &["config-game", "config-default", "launch-options", "steam", "inherited", "unknown"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
    /// One of `ENV_ORIGINS`.
    /// Never guessed: with no launch-options string available this is
    /// "unknown" rather than an assumption (spec §5.1).
    pub origin: String,
    pub redacted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Vulkan {
    pub available_icds: Vec<String>,
    pub selected: Option<String>,
    /// Which variable did the selecting.
    pub selected_via: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogTarget {
    /// "proton" | "dxvk" | "wine" | "vkd3d"
    pub what: String,
    pub path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Commands {
    pub original: Vec<String>,
    pub straight_proton: Option<String>,
    pub shell_into_prefix: Option<String>,
    /// Set when reconstruction is known-approximate (Task 2 verdict).
    pub approximate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineError {
    pub stage: String,
    pub message: String,
}

impl EngineError {
    pub fn new(stage: &str, message: impl Into<String>) -> Self {
        EngineError { stage: stage.to_string(), message: message.into() }
    }
}

impl Snapshot {
    pub fn empty(appid: u64) -> Self {
        Snapshot {
            schema: SCHEMA_VERSION,
            appid,
            key: appid.to_string(),
            game_name: None,
            is_shortcut: false,
            recorded_at_unix: 0,
            applied: Vec::new(),
            chain: Vec::new(),
            runtime: Runtime::default(),
            prefix: None,
            filesystems: Vec::new(),
            env: Vec::new(),
            vulkan: Vulkan::default(),
            graphics: Graphics::default(),
            input_devices: Vec::new(),
            kernel: Vec::new(),
            vr: Vec::new(),
            audio: Vec::new(),
            overlay: Vec::new(),
            dxvk: Vec::new(),
            power: Vec::new(),
            container: Vec::new(),
            logs: Vec::new(),
            commands: Commands::default(),
            argv_lossy: false,
            errors: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_serialises_with_schema_version() {
        let snap = Snapshot::empty(240760);
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.contains(&format!(r#""schema":{SCHEMA_VERSION}"#)));
        assert!(json.contains(r#""appid":240760"#));
    }

    #[test]
    fn errors_default_to_empty_not_null() {
        assert!(Snapshot::empty(1).errors.is_empty());
    }
}
