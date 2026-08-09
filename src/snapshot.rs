//! The snapshot: the contract between the engine and any view.
//!
//! Machine-written, human-read. See spec §7 for the sections and §8 for why
//! this is JSON rather than something prettier.

use serde::{Deserialize, Serialize};

/// Bumped whenever the document shape changes. Old snapshots are DISCARDED,
/// never migrated — they are derived and disposable (spec §5.1).
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub schema: u32,

    // ---- identity (Task 7) ----
    pub appid: u64,
    pub game_name: Option<String>,
    pub is_shortcut: bool,
    /// Unix epoch seconds. Sorts correctly; needs no formatting dependency.
    pub recorded_at_unix: u64,

    // ---- resolved context ----
    pub chain: Vec<ChainLink>,
    pub runtime: Runtime,
    pub prefix: Option<Prefix>,
    pub env: Vec<EnvVar>,
    pub vulkan: Vulkan,
    pub logs: Vec<LogTarget>,
    pub commands: Commands,

    /// True if any command entry was not valid UTF-8 and was lossily converted
    /// for display. The exec path always uses the original bytes.
    pub argv_lossy: bool,

    /// Anything the engine could not determine. Never fatal (spec §9).
    pub errors: Vec<EngineError>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChainLink {
    /// "slr-entry-point" | "proton" | "game" | "wrapper" | "unknown"
    pub role: String,
    pub path: String,
    pub args: Vec<String>,
    /// From the tool directory's own `version` / `toolmanifest.vdf` beside the
    /// binary. Never inferred from the path string (spec §7).
    pub version: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Runtime {
    /// "native" | "slr-sniper" | "slr-soldier" | "flatpak" | "unknown"
    pub kind: String,
    pub detected_from: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Prefix {
    pub compat_data_path: String,
    pub pfx_path: String,
    pub exists: bool,
    pub wine_version: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
    /// "steam" | "launch-options" | "inherited" | "unknown".
    /// Never guessed: with no launch-options string available this is
    /// "unknown" rather than an assumption (spec §5.1).
    pub origin: String,
    pub redacted: bool,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Vulkan {
    pub available_icds: Vec<String>,
    pub selected: Option<String>,
    /// Which variable did the selecting.
    pub selected_via: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LogTarget {
    /// "proton" | "dxvk" | "wine" | "vkd3d"
    pub what: String,
    pub path: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Commands {
    pub original: Vec<String>,
    pub straight_proton: Option<String>,
    pub shell_into_prefix: Option<String>,
    /// Set when reconstruction is known-approximate (Task 2 verdict).
    pub approximate: bool,
}

#[derive(Debug, Serialize, Deserialize)]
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
            game_name: None,
            is_shortcut: false,
            recorded_at_unix: 0,
            chain: Vec::new(),
            runtime: Runtime { kind: "unknown".into(), detected_from: String::new() },
            prefix: None,
            env: Vec::new(),
            vulkan: Vulkan::default(),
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
        assert!(json.contains(r#""schema":1"#));
        assert!(json.contains(r#""appid":240760"#));
    }

    #[test]
    fn errors_default_to_empty_not_null() {
        assert!(Snapshot::empty(1).errors.is_empty());
    }
}
