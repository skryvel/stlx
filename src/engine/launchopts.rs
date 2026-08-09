//! The per-appid `LaunchOptions` string from `localconfig.vdf`.
//!
//! This is spec §7.1 exception 1 — one of only two Steam configuration files
//! the tool reads, scoped to a single key, and never fatal. It exists because
//! a merged environment cannot tell "you set this" from "you inherited this",
//! and the launch-options string is the only place that answer lives.

use crate::engine::input::LaunchInput;
use crate::snapshot::EngineError;
use keyvalues_parser::{Vdf, parse};
use std::path::PathBuf;

/// Returns the launch-options string for `appid`, or `None` with the reason
/// recorded. Never propagates an error upward.
pub fn read(input: &LaunchInput, appid: u64) -> (Option<String>, Vec<EngineError>) {
    let mut errors = Vec::new();

    let candidates = candidate_files(input);
    if candidates.is_empty() {
        errors.push(EngineError::new(
            "launchopts",
            "no localconfig.vdf under the Steam root; environment provenance unknown",
        ));
        return (None, errors);
    }

    // Narrow by which account actually knows about this appid.
    let matching: Vec<(PathBuf, String)> = candidates
        .iter()
        .filter_map(|p| extract(p, appid).map(|opts| (p.clone(), opts)))
        .collect();

    match matching.len() {
        1 => (Some(matching[0].1.clone()), errors),
        0 => {
            errors.push(EngineError::new(
                "launchopts",
                format!("no LaunchOptions for appid {appid} in any localconfig.vdf"),
            ));
            (None, errors)
        }
        n => {
            // Picking one would produce confidently wrong provenance, which is
            // worse than admitting ignorance (spec §7.1). `loginusers.vdf` is
            // deliberately not consulted: it is a third file, and its answer
            // can still be wrong.
            errors.push(EngineError::new(
                "launchopts",
                format!(
                    "ambiguous: {n} Steam accounts have launch options for appid {appid}; \
                     provenance reported as unknown rather than guessed"
                ),
            ));
            (None, errors)
        }
    }
}

fn candidate_files(input: &LaunchInput) -> Vec<PathBuf> {
    // `steam_root` is already rooted — it must NOT go through `resolve()`.
    let userdata = input.steam_root.join("userdata");
    let Ok(entries) = std::fs::read_dir(&userdata) else { return Vec::new() };

    let mut out: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path().join("config").join("localconfig.vdf"))
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out
}

/// Pull `UserLocalConfigStore → Software → Valve → Steam → apps → <appid> →
/// LaunchOptions` out of one file.
///
/// A real VDF parse is required, not a regex: values contain backslash escapes
/// (`RUST_LOG=\"xrizer=all,trace\"`), and `"([^"]*)"` truncates at the first
/// `\"`, silently reporting a fragment as the whole string.
fn extract(path: &PathBuf, appid: u64) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let vdf = parse(&text).map(Vdf::from).ok()?;

    let mut node = vdf.value.get_obj()?;
    for key in ["Software", "Valve", "Steam", "apps"] {
        node = node.get(key)?.first()?.get_obj()?;
    }

    let app = node.get(appid.to_string().as_str())?.first()?.get_obj()?;
    let value = app.get("LaunchOptions")?.first()?.get_str()?;

    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}
