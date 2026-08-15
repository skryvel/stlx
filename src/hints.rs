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
    /// Shown only if asked for. Where the caveats, the "why would I" and the
    /// gotchas live, so the one-liner stays a one-liner.
    pub details: Option<&'static str>,
    pub kind: Kind,
}

pub const HINTS: &[Hint] = &[
    // ---- Proton ------------------------------------------------------
    Hint {
        name: "PROTON_LOG",
        hint: "Write a debug log to $HOME/steam-<appid>.log. First thing to turn on when a game will not start.",
        details: None,
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_NO_ESYNC",
        hint: "Disable eventfd synchronisation. Try it when a game hangs on startup or crashes under load.",
        details: Some(
            "esync uses eventfd to make Windows synchronisation primitives cheap. A few games race against it and hang or crash. Turning it off costs performance, so try it to diagnose rather than leaving it on.",
        ),
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_NO_FSYNC",
        hint: "Disable futex synchronisation. Same territory as esync; some games dislike one and not the other.",
        details: None,
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_USE_WINED3D",
        hint: "Route Direct3D through OpenGL instead of Vulkan. Slow, but it starts games that Vulkan will not.",
        details: Some(
            "Falls back to the OpenGL translation layer instead of DXVK/VKD3D. Much slower, and worth it only to answer 'is this a Vulkan problem?' — if the game runs here and not otherwise, it is.",
        ),
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_ENABLE_NVAPI",
        hint: "Expose NVIDIA's NVAPI to the game — needed for DLSS on NVIDIA hardware.",
        details: None,
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_FORCE_LARGE_ADDRESS_AWARE",
        hint: "Let 32-bit games use more than 2 GB of memory. Fixes out-of-memory crashes in older titles.",
        details: None,
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_DUMP_DEBUG_COMMANDS",
        hint: "Write runnable scripts to $PROTON_DEBUG_DIR for launching this game's tooling by hand.",
        details: None,
        kind: Kind::Toggle,
    },
    // ---- DXVK --------------------------------------------------------
    Hint {
        name: "DXVK_HUD",
        hint: "Overlay showing what the Direct3D-to-Vulkan layer is doing. Pick the pieces you want.",
        details: Some(
            "Each token adds one readout. `compiler` is the useful one for stutter: it shows shader compilation happening, which is usually what you are feeling. `scale=1.5` enlarges the whole overlay for VR or a TV.",
        ),
        kind: Kind::TokenList(&[
            "fps", "frametimes", "submissions", "drawcalls", "pipelines", "descriptors",
            "memory", "gpuload", "version", "api", "cs", "compiler", "samplers", "scale=1.5",
        ]),
    },
    Hint {
        name: "DXVK_LOG_LEVEL",
        hint: "How much DXVK writes to its log. 'none' silences it entirely.",
        details: None,
        kind: Kind::Enum(&["none", "error", "warn", "info", "debug", "trace"]),
    },
    Hint {
        name: "DXVK_LOG_PATH",
        hint: "Where DXVK writes its log. Defaults to beside the game executable.",
        details: None,
        kind: Kind::Free,
    },
    Hint {
        name: "DXVK_FRAME_RATE",
        hint: "Cap the frame rate from inside DXVK. 0 means uncapped.",
        details: None,
        kind: Kind::Number,
    },
    Hint {
        name: "DXVK_ASYNC",
        hint: "Compile shaders in the background instead of stalling. Reduces stutter; not in every DXVK build.",
        details: Some(
            "Only present in patched DXVK builds — mainline removed it, and modern DXVK has graphics-pipeline-library support that supersedes it. Setting it on a build that lacks it does nothing; it is not an error.",
        ),
        kind: Kind::Toggle,
    },
    // ---- VKD3D -------------------------------------------------------
    Hint {
        name: "VKD3D_CONFIG",
        hint: "Comma-separated workarounds for the Direct3D 12 layer. Reach for these when a D3D12 game misbehaves.",
        details: Some(
            "These are workarounds, not tuning. `no_upload_hvv` avoids host-visible VRAM, which helps on some AMD configurations; `dxr` enables raytracing where the game expects it.",
        ),
        kind: Kind::TokenList(&[
            "dxr", "dxr11", "force_static_cbv", "no_upload_hvv", "single_queue",
            "no_invariant_position", "force_host_cached",
        ]),
    },
    Hint {
        name: "VKD3D_FEATURE_LEVEL",
        hint: "Report a specific Direct3D 12 feature level to the game.",
        details: None,
        kind: Kind::Enum(&["11_0", "11_1", "12_0", "12_1", "12_2"]),
    },
    // ---- Vulkan / drivers --------------------------------------------
    Hint {
        name: "VK_DRIVER_FILES",
        hint: "Force one Vulkan driver by pointing at its ICD json. Use when the wrong GPU is picked.",
        details: None,
        kind: Kind::Free,
    },
    Hint {
        name: "MESA_VK_DEVICE_SELECT",
        hint: "Choose a GPU by vendor:device id on Mesa drivers. For multi-GPU machines.",
        details: None,
        kind: Kind::Free,
    },
    Hint {
        name: "RADV_PERFTEST",
        hint: "Enable experimental features in the RADV (AMD) driver.",
        details: None,
        kind: Kind::TokenList(&["gpl", "rt", "video_decode", "sam", "nggc"]),
    },
    // ---- Input -------------------------------------------------------
    Hint {
        name: "SDL_VIDEODRIVER",
        hint: "Force the windowing backend for SDL games. 'x11' often fixes games that misbehave on Wayland.",
        details: Some(
            "Games using SDL pick a backend at startup. Forcing `x11` routes through XWayland, which fixes input and window problems in titles whose Wayland support is newer than their last patch.",
        ),
        kind: Kind::Enum(&["x11", "wayland", "kmsdrm", "offscreen", "dummy"]),
    },
    Hint {
        name: "SDL_JOYSTICK_HIDAPI",
        hint: "SDL's direct controller driver. Turning it off can fix wheels and pads that misreport.",
        details: None,
        kind: Kind::Toggle,
    },
    Hint {
        name: "PROTON_PREFER_SDL",
        hint: "Prefer SDL over raw input for controllers, which some games handle better.",
        details: None,
        kind: Kind::Toggle,
    },
    Hint {
        name: "STEAM_COMPAT_LAUNCHER_SERVICE",
        hint: "Run a launcher service beside the game so other programs can be started inside its container.",
        details: Some(
            "A game under the Steam Linux Runtime is in its own namespaces with its own \
             wineserver, so a Windows tool started next to it finds nothing to work with. \
             With this set, Valve's launch client can run a command INSIDE that container — \
             which is what an injector or a second .exe needs. `proton` covers any Proton \
             version; the other values are for the container runtimes themselves.",
        ),
        kind: Kind::Enum(&["proton", "container-runtime", "scout-in-container"]),
    },
    // ---- Overlay -----------------------------------------------------
    Hint {
        name: "MANGOHUD",
        hint: "Show the MangoHUD overlay. Enough on its own for a Vulkan game, which is most of them.",
        details: Some(
            "MangoHud installs an implicit Vulkan layer whose manifest names this variable as \
             its `enable_environment`, so for anything going through Vulkan — every DXVK or \
             VKD3D title — setting it is the whole switch. The `mangohud` wrapper is for \
             OpenGL, which needs LD_PRELOAD instead. The Overlay section says whether that \
             layer is installed here.",
        ),
        kind: Kind::Toggle,
    },
    Hint {
        name: "MANGOHUD_CONFIG",
        hint: "Overlay contents, comma separated. Overrides the config file entirely.",
        details: Some(
            "Set here, this REPLACES whatever the config files say rather than adding to them \
             — so a variable set once for a test can quietly explain why editing \
             MangoHud.conf appears to do nothing.",
        ),
        kind: Kind::TokenList(&[
            "fps", "frametime", "frame_timing", "gpu_stats", "gpu_temp", "cpu_stats",
            "cpu_temp", "ram", "vram", "vulkan_driver", "engine_version", "position=top-right",
            "font_size=20", "no_display",
        ]),
    },
    Hint {
        name: "MANGOHUD_CONFIGFILE",
        hint: "Read the overlay's settings from this file instead of the usual places.",
        details: None,
        kind: Kind::Free,
    },

    // ---- Open vocabularies -------------------------------------------
    Hint {
        name: "WINEDEBUG",
        hint: "Wine's debug channels. There are hundreds and they belong to wine, so these are starting points.",
        details: Some(
            "Channels are prefixed `+` to enable and `-` to disable. `+relay` traces every API call and will slow a game to a crawl, but it is the tool of last resort for finding where one dies.",
        ),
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
        details: Some(
            "Targets come from whichever Rust tool is in your chain — xrizer, wivrn, others. `target=level` pairs, comma separated, and `all` is a level meaning everything. We cannot list targets because they are the tool's, not ours.",
        ),
        kind: Kind::OpenTokenList(&[
            Preset { label: "xrizer, everything", value: "xrizer=all,trace,tracked_property=debug" },
            Preset { label: "warnings only", value: "warn" },
        ]),
    },
    Hint {
        name: "WINEDLLOVERRIDES",
        hint: "Force a DLL to be wine's own or the game's. Written as name=native,builtin.",
        details: None,
        kind: Kind::Free,
    },
];

pub fn lookup(name: &str) -> Option<&'static Hint> {
    HINTS.iter().find(|h| h.name == name)
}

/// Where a family of variables is documented, by whoever implements it.
///
/// **A name table, and flagged as one** — the convention in this codebase is
/// to prefer a structural signal and to say so plainly where none exists.
/// There is none here: nothing on the machine records that `DXVK_HUD` belongs
/// to DXVK. Prefixes rather than exact names, so a variable we have never
/// heard of still reaches the right project.
///
/// Roots rather than deep links, deliberately. An anchor into a README moves
/// with the next release and a dead link is worse than none; a repository
/// front page stays put and has the search box on it.
pub const DOCS: &[(&str, &str)] = &[
    ("PROTON_", "https://github.com/ValveSoftware/Proton"),
    ("STEAM_COMPAT_", "https://github.com/ValveSoftware/Proton"),
    ("PRESSURE_VESSEL_", "https://gitlab.steamos.cloud/steamrt/steam-runtime-tools"),
    ("DXVK_", "https://github.com/doitsujin/dxvk"),
    ("VKD3D_", "https://github.com/HansKristian-Work/vkd3d-proton"),
    ("MANGOHUD", "https://github.com/flightlessmango/MangoHud"),
    ("VKBASALT", "https://github.com/DadSchoorse/vkBasalt"),
    ("ENABLE_VKBASALT", "https://github.com/DadSchoorse/vkBasalt"),
    ("XRIZER_", "https://github.com/Supreeeme/xrizer"),
    ("XR_", "https://registry.khronos.org/OpenXR/"),
    ("WINE", "https://gitlab.winehq.org/wine/wine/-/wikis/home"),
    // More specific than `WINE`, and longest prefix wins.
    ("WINEDEBUG", "https://gitlab.winehq.org/wine/wine/-/wikis/Debug-Channels"),
    ("MESA_", "https://docs.mesa3d.org/envvars.html"),
    ("RADV_", "https://docs.mesa3d.org/envvars.html"),
    ("AMD_", "https://docs.mesa3d.org/envvars.html"),
    ("NIR_", "https://docs.mesa3d.org/envvars.html"),
    ("DRI_", "https://docs.mesa3d.org/envvars.html"),
    ("SDL_", "https://wiki.libsdl.org/SDL2/CategoryHints"),
];

/// The same, for things that are programs rather than variables — the labels
/// the sections use for them.
pub const TOOL_DOCS: &[(&str, &str)] = &[
    ("proton", "https://github.com/ValveSoftware/Proton"),
    ("wine", "https://gitlab.winehq.org/wine/wine/-/wikis/home"),
    ("dxvk", "https://github.com/doitsujin/dxvk"),
    ("vkd3d", "https://github.com/HansKristian-Work/vkd3d-proton"),
    ("mangohud", "https://github.com/flightlessmango/MangoHud"),
    ("gamescope", "https://github.com/ValveSoftware/gamescope"),
    ("gamemode", "https://github.com/FeralInteractive/gamemode"),
    ("openxr", "https://registry.khronos.org/OpenXR/"),
    ("openvr", "https://github.com/ValveSoftware/openvr"),
];

/// The documentation for a variable, if we know whose it is.
///
/// Longest prefix wins, so `WINEDEBUG` reaches the debug-channel page while
/// `WINEDLLOVERRIDES` falls back to the wiki's front page.
pub fn docs_for(name: &str) -> Option<&'static str> {
    DOCS.iter()
        .filter(|(prefix, _)| name.starts_with(prefix))
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|(_, url)| *url)
}

/// The documentation for a program, by the name a section calls it.
///
/// Exact, unlike variables: `game` and `version` are labels too, and a prefix
/// match on those would offer a link to something unrelated.
pub fn tool_docs(label: &str) -> Option<&'static str> {
    TOOL_DOCS.iter().find(|(name, _)| *name == label).map(|(_, url)| *url)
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
            // Detail is where caveats go, so that the one-liner can stay one.
            if let Some(d) = h.details {
                assert!(d.len() > h.hint.len(), "{}'s detail adds nothing", h.name);
            }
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
    fn the_more_specific_page_wins() {
        // WINEDEBUG has a page of its own; WINEDLLOVERRIDES does not, and
        // falls back to the family's. Shortest-prefix-first would have sent
        // both to the wiki front page and quietly lost the useful one.
        assert!(docs_for("WINEDEBUG").unwrap().contains("Debug-Channels"));
        assert!(docs_for("WINEDLLOVERRIDES").unwrap().ends_with("wikis/home"));
        // A prefix, so a variable nobody here has heard of still lands right.
        assert!(docs_for("DXVK_SOMETHING_NEW").unwrap().contains("dxvk"));
        assert_eq!(docs_for("LD_LIBRARY_PATH"), None);
    }

    #[test]
    fn programs_are_matched_exactly() {
        // `game` and `version` are labels too. A prefix match on those would
        // offer a link to something unrelated, confidently.
        assert!(tool_docs("mangohud").is_some());
        assert_eq!(tool_docs("game"), None);
        assert_eq!(tool_docs("winee"), None);
    }

    #[test]
    fn every_documentation_link_is_a_url() {
        for (name, url) in DOCS.iter().chain(TOOL_DOCS) {
            assert!(url.starts_with("https://"), "{name} is not a link");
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
