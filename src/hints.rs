//! Plain-English hints for environment variables worth setting.
//!
//! **This is an offer, not a catalog.** The distinction is what keeps it
//! small: a short list of variables someone might want, sitting next to
//! promote-from-snapshot, with free text always available. It must never
//! become a browsable tree that implies completeness — that promise is what
//! turns forty entries into a maintenance burden.
//!
//! Scope: variables that affect the *game or its runtime*. Launcher-specific
//! settings are somebody else's business.
//!
//! Descriptions were seeded from SteamTinkerLaunch's `lang/english.txt`, whose
//! `DESC_*` corpus is the one genuinely reusable part of that project (spec
//! §12), then rewritten where they assumed STL's own UI.

/// How a value is shaped, which decides how it is edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Present and truthy, or absent. Checkbox.
    Toggle,
    /// One of a fixed set. Dropdown.
    Enum(&'static [&'static str]),
    Number,
    /// Comma-separated tokens from a KNOWN vocabulary. Multi-select.
    TokenList(&'static [&'static str]),
    /// Comma-separated tokens whose vocabulary belongs to the application, not
    /// to us — `RUST_LOG` targets, `WINEDEBUG` channels. Presets plus free
    /// text, because enumerating them would mean shipping a stale copy of
    /// someone else's internals.
    OpenTokenList(&'static [Preset]),
    /// A path, or anything else. Free text.
    Free,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub label: &'static str,
    pub value: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub name: &'static str,
    /// One line, in plain English, saying what it does and when to reach for
    /// it. Not documentation — a hint that saves a wiki trawl.
    pub hint: &'static str,
    pub kind: Kind,
}

pub const HINTS: &[Hint] = &[
    // ---- Proton ------------------------------------------------------
    Hint {
        name: "PROTON_LOG",
        hint: "Write a debug log to $HOME/steam-<appid>.log. First thing to turn on when a game will not start.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_NO_ESYNC",
        hint: "Disable eventfd synchronisation. Try it when a game hangs on startup or crashes under load.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_NO_FSYNC",
        hint: "Disable futex synchronisation. Same territory as esync; some games dislike one and not the other.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_USE_WINED3D",
        hint: "Route Direct3D through OpenGL instead of Vulkan. Slow, but it starts games that Vulkan will not.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_ENABLE_NVAPI",
        hint: "Expose NVIDIA's NVAPI to the game — needed for DLSS on NVIDIA hardware.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_FORCE_LARGE_ADDRESS_AWARE",
        hint: "Let 32-bit games use more than 2 GB of memory. Fixes out-of-memory crashes in older titles.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_DUMP_DEBUG_COMMANDS",
        hint: "Write runnable scripts to $PROTON_DEBUG_DIR for launching this game's tooling by hand.",
        kind: Kind::Toggle,
    },
    // ---- DXVK --------------------------------------------------------
    Hint {
        name: "DXVK_HUD",
        hint: "Overlay showing what the Direct3D-to-Vulkan layer is doing. Pick the pieces you want.",
        kind: Kind::TokenList(&[
            "fps", "frametimes", "submissions", "drawcalls", "pipelines", "descriptors",
            "memory", "gpuload", "version", "api", "cs", "compiler", "samplers", "scale=1.5",
        ]),
    },
    Hint {
        name: "DXVK_LOG_LEVEL",
        hint: "How much DXVK writes to its log. 'none' silences it entirely.",
        kind: Kind::Enum(&["none", "error", "warn", "info", "debug", "trace"]),
    },
    Hint {
        name: "DXVK_LOG_PATH",
        hint: "Where DXVK writes its log. Defaults to beside the game executable.",
        kind: Kind::Free,
    },
    Hint {
        name: "DXVK_FRAME_RATE",
        hint: "Cap the frame rate from inside DXVK. 0 means uncapped.",
        kind: Kind::Number,
    },
    Hint {
        name: "DXVK_ASYNC",
        hint: "Compile shaders in the background instead of stalling. Reduces stutter; not in every DXVK build.",
        kind: Kind::Toggle,
    },
    // ---- VKD3D -------------------------------------------------------
    Hint {
        name: "VKD3D_CONFIG",
        hint: "Comma-separated workarounds for the Direct3D 12 layer. Reach for these when a D3D12 game misbehaves.",
        kind: Kind::TokenList(&[
            "dxr", "dxr11", "force_static_cbv", "no_upload_hvv", "single_queue",
            "no_invariant_position", "force_host_cached",
        ]),
    },
    Hint {
        name: "VKD3D_FEATURE_LEVEL",
        hint: "Report a specific Direct3D 12 feature level to the game.",
        kind: Kind::Enum(&["11_0", "11_1", "12_0", "12_1", "12_2"]),
    },
    // ---- Vulkan / drivers --------------------------------------------
    Hint {
        name: "VK_DRIVER_FILES",
        hint: "Force one Vulkan driver by pointing at its ICD json. Use when the wrong GPU is picked.",
        kind: Kind::Free,
    },
    Hint {
        name: "MESA_VK_DEVICE_SELECT",
        hint: "Choose a GPU by vendor:device id on Mesa drivers. For multi-GPU machines.",
        kind: Kind::Free,
    },
    Hint {
        name: "RADV_PERFTEST",
        hint: "Enable experimental features in the RADV (AMD) driver.",
        kind: Kind::TokenList(&["gpl", "rt", "video_decode", "sam", "nggc"]),
    },
    // ---- Input -------------------------------------------------------
    Hint {
        name: "SDL_VIDEODRIVER",
        hint: "Force the windowing backend for SDL games. 'x11' often fixes games that misbehave on Wayland.",
        kind: Kind::Enum(&["x11", "wayland", "kmsdrm", "offscreen", "dummy"]),
    },
    Hint {
        name: "SDL_JOYSTICK_HIDAPI",
        hint: "SDL's direct controller driver. Turning it off can fix wheels and pads that misreport.",
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_PREFER_SDL",
        hint: "Prefer SDL over raw input for controllers, which some games handle better.",
        kind: Kind::Toggle,
    },
    // ---- Open vocabularies -------------------------------------------
    Hint {
        name: "WINEDEBUG",
        hint: "Wine's debug channels. There are hundreds and they belong to wine, so these are starting points.",
        kind: Kind::OpenTokenList(&[
            Preset { label: "quiet", value: "-all" },
            Preset { label: "errors and warnings", value: "+err,+warn" },
            Preset { label: "loader problems", value: "+loaddll,+module" },
            Preset { label: "relay (very loud)", value: "+relay" },
        ]),
    },
    Hint {
        name: "RUST_LOG",
        hint: "Log filter for Rust-based tools in the chain. Targets are named by the tool, not by us.",
        kind: Kind::OpenTokenList(&[
            Preset { label: "xrizer, everything", value: "xrizer=all,trace,tracked_property=debug" },
            Preset { label: "warnings only", value: "warn" },
        ]),
    },
    Hint {
        name: "WINEDLLOVERRIDES",
        hint: "Force a DLL to be wine's own or the game's. Written as name=native,builtin.",
        kind: Kind::Free,
    },
];

pub fn lookup(name: &str) -> Option<&'static Hint> {
    HINTS.iter().find(|h| h.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_hint_is_one_useful_line() {
        for h in HINTS {
            assert!(!h.hint.is_empty(), "{} has no hint", h.name);
            // A hint that needs three lines is documentation, and documentation
            // is what this exists to avoid making people read.
            assert!(h.hint.len() < 130, "{} reads like documentation: {}", h.name, h.hint);
        }
    }

    #[test]
    fn names_are_unique() {
        let mut seen: Vec<&str> = HINTS.iter().map(|h| h.name).collect();
        let before = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), before, "duplicate hint names");
    }

    #[test]
    fn enums_and_token_lists_offer_something() {
        for h in HINTS {
            match &h.kind {
                Kind::Enum(v) | Kind::TokenList(v) => {
                    assert!(!v.is_empty(), "{} offers no values", h.name)
                }
                Kind::OpenTokenList(p) => assert!(!p.is_empty(), "{} offers no presets", h.name),
                _ => {}
            }
        }
    }

    #[test]
    fn known_variables_resolve() {
        assert!(lookup("DXVK_HUD").is_some());
        assert!(lookup("PROTON_LOG").is_some());
        // And an unknown one simply has no hint, rather than a made-up one.
        assert!(lookup("SOME_GAME_SPECIFIC_THING").is_none());
    }
}
