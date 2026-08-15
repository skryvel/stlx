//! What the window looked like last time.
//!
//! **Not the snapshot, and not the config.** A snapshot is an observation of
//! one launch, so a filter stored there would change depending on which launch
//! you opened — the wrong behaviour and a schema bump for UI state. Config is
//! *intention*: things you chose that change how a game runs, worth preserving
//! carefully and worth moving aside if unreadable.
//!
//! This is neither. It is where the scrollbar was. Losing it costs a keystroke,
//! so unlike config there is no move-aside and no `deny_unknown_fields`: an
//! unreadable file is simply replaced. Ceremony proportional to the stakes.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

// No `Eq`: a size is a pair of floats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    /// The filter box. Kept because it is usually the same question twice —
    /// you look at `PROTON_` for one game and then for the next.
    pub filter: String,
    pub anonymous: bool,
    pub wrap: bool,
    /// The window's inner size in points, as it was when last closed.
    ///
    /// Remembered rather than computed from the monitor. Sizing a window after
    /// it exists is a request the compositor may decline, and on Wayland egui
    /// cannot even read the result back — `inner_rect` is documented as always
    /// `None` there. Restoring a size at *creation* is a hint compositors do
    /// honour, and `screen_rect` gives us the size to remember on every
    /// platform, so this works where measuring the monitor did not.
    pub size: Option<(f32, f32)>,
    /// egui's global zoom, which scales text, buttons and spacing together.
    ///
    /// A zoom rather than a font size because everything has to grow with the
    /// text: a 15pt label in a 13pt-tall button is worse than either size on
    /// its own. egui already binds Ctrl+= / Ctrl+- / Ctrl+0 to this, so the
    /// buttons in the header drive the same value the keyboard does.
    pub zoom: f32,
    /// Light instead of dark.
    ///
    /// A setting rather than "follow the desktop", because following it is not
    /// available: the cross-desktop answer is the xdg-desktop-portal
    /// `org.freedesktop.appearance` colour-scheme, and winit reads that only
    /// on the web — on Linux its window theme is the compositor's decoration
    /// hint, so egui reports no system theme at all here. A switch that works
    /// beats a preference that silently does nothing.
    pub light: bool,
    /// The section kept above the report, if any.
    ///
    /// One, not a list, and vertical rather than a second column: the report
    /// is wide — a third of the value rows in a real one are over 60
    /// characters — so splitting the width makes rows wrap that do not today,
    /// while height is what a window has spare.
    pub pinned: Option<String>,
    /// Rows kept as buttons above the report.
    ///
    /// Identified by where they were rather than by value: rows are rebuilt
    /// from the snapshot on every launch, so a pinned button has to survive
    /// both closing the window and opening a different game. A button whose
    /// row is not in this launch simply does not appear.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    /// Sections explicitly opened or shut, by title.
    ///
    /// Only what was CHANGED. Recording every section's state would freeze
    /// today's relevance defaults into the file on first run, and a later
    /// improvement to what opens by default would never reach anyone.
    pub collapsed: std::collections::BTreeMap<String, bool>,
}

/// Where a pinned row lived: the section that drew it, and its label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Button {
    pub section: String,
    pub label: String,
}

impl Default for UiState {
    fn default() -> Self {
        // Wrapping on, anonymising off: see the reasoning where each is
        // toggled. The defaults are the ones a first run should get.
        UiState {
            filter: String::new(),
            anonymous: false,
            wrap: true,
            size: None,
            // Larger than egui's default on purpose. This is read between
            // games — often on a television or a handheld, from further away
            // than the desk this was written at — so 1.0 is the wrong starting
            // point even though it is the library's. 13pt body becomes 15.6,
            // and it sits on the same 0.1 grid the keyboard shortcuts step
            // along, so the first press of `-` is one step and not a jump.
            zoom: 1.2,
            light: false,
            pinned: None,
            buttons: Vec::new(),
            collapsed: Default::default(),
        }
    }
}

/// `<state_root>/stlx/ui.toml`, beside the snapshots rather than in config —
/// this is derived, disposable and nobody's work.
pub fn path(state_root: &Path) -> PathBuf {
    state_root.join("stlx").join("ui.toml")
}

/// Never fails, and never complains. A missing or broken file means defaults.
pub fn load(path: &Path) -> UiState {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

/// Best effort. A window that could not remember its filter is not worth a
/// word to anyone, least of all in a launch path.
pub fn save(path: &Path, state: &UiState) {
    if *state == UiState::default() {
        // Nothing to remember. Writing the defaults would create a file whose
        // only effect is to exist.
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = toml::to_string_pretty(state) {
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-ui-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("stlx").join("ui.toml")
    }

    #[test]
    fn a_filter_survives_a_round_trip() {
        let p = scratch("round");
        let state = UiState {
            filter: "PROTON_".into(),
            anonymous: true,
            wrap: false,
            size: Some((1234.0, 567.0)),
            zoom: 1.4,
            light: true,
            pinned: Some("Chain".to_string()),
            buttons: vec![Button { section: "logs".into(), label: "proton".into() }],
            collapsed: [("Chain".to_string(), false)].into_iter().collect(),
        };
        save(&p, &state);
        assert_eq!(load(&p), state);
    }

    #[test]
    fn a_first_run_gets_a_size_meant_for_the_far_side_of_a_room() {
        // Not egui's 1.0. The whole reason this tool exists is to be read in
        // the moment between clicking Play and playing, which is rarely at a
        // desk — and someone who prefers the smaller default can press `-`,
        // whereas someone who needs the larger one has to discover it.
        assert!(UiState::default().zoom > 1.0);
    }

    #[test]
    fn an_older_file_does_not_arrive_with_a_zoom_of_zero() {
        // `serde(default)` fills a missing field with the FIELD's default,
        // which for f32 is 0.0 — an invisible window. `#[serde(default)]` on
        // the struct fills it from `Default::default()` instead, so this
        // pins the difference rather than the syntax.
        let p = scratch("nozoom");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "filter = \"DXVK\"\n").unwrap();

        assert_eq!(load(&p).zoom, UiState::default().zoom);
    }

    #[test]
    fn only_deliberate_choices_are_remembered() {
        // Recording every section's current state would bake today's
        // relevance defaults into the file on first run, and a later
        // improvement to what opens by default would never reach anyone who
        // had opened the window once.
        let p = scratch("collapse");
        let state = UiState {
            collapsed: [("Chain".to_string(), false), ("Kernel".to_string(), true)]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        save(&p, &state);

        let back = load(&p);
        assert_eq!(back.collapsed.get("Chain"), Some(&false));
        assert_eq!(back.collapsed.get("Kernel"), Some(&true));
        assert_eq!(back.collapsed.get("Storage"), None, "untouched stays untouched");
    }

    #[test]
    fn nothing_worth_remembering_leaves_no_file() {
        let p = scratch("empty");
        save(&p, &UiState { filter: "x".into(), ..Default::default() });
        assert!(p.exists());

        save(&p, &UiState::default());
        assert!(!p.exists(), "a file whose only effect is to exist");
    }

    #[test]
    fn an_unreadable_file_is_replaced_rather_than_preserved() {
        // The opposite of config's move-aside rule, deliberately: this is
        // where the scrollbar was, not something anyone wrote.
        let p = scratch("broken");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "this is not toml {{{").unwrap();

        assert_eq!(load(&p), UiState::default());
    }

    #[test]
    fn an_absent_file_is_the_ordinary_case() {
        assert_eq!(load(Path::new("/nonexistent/stlx/ui.toml")), UiState::default());
    }

    #[test]
    fn a_field_added_later_does_not_discard_the_others() {
        // `serde(default)` on the struct, so an older file missing a newer
        // key still loads — the alternative is silently resetting a filter
        // every time the struct grows.
        let p = scratch("partial");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "filter = \"DXVK\"\n").unwrap();

        let loaded = load(&p);
        assert_eq!(loaded.filter, "DXVK");
        assert!(loaded.wrap, "the missing key keeps its default, not false");
    }
}
