//! Who is launching: appid, name, shortcut flag, timestamp.

use crate::engine::input::LaunchInput;
use crate::snapshot::EngineError;
use std::time::{SystemTime, UNIX_EPOCH};

/// Non-Steam shortcuts are allocated ids in the top half of the u32 range.
const SHORTCUT_THRESHOLD: u64 = 1 << 31;

pub struct Identity {
    pub appid: u64,
    pub game_name: Option<String>,
    pub is_shortcut: bool,
    pub recorded_at_unix: u64,
}

pub fn resolve(input: &LaunchInput) -> (Identity, Vec<EngineError>) {
    let mut errors = Vec::new();

    let from_env = input
        .env
        .get("SteamAppId")
        .or_else(|| input.env.get("SteamGameId"))
        .and_then(|v| v.parse::<u64>().ok());

    let from_argv = appid_from_reaper(input);

    // Three independent sources. Disagreement is recorded, never silently
    // resolved — the tool does not pretend to know which one is right.
    if let (Some(a), Some(b)) = (from_env, from_argv)
        && a != b
    {
        errors.push(EngineError::new(
            "identity",
            format!("appid disagreement: environment says {a}, reaper argv says {b}"),
        ));
    }

    let appid = from_env.or(from_argv).unwrap_or_else(|| {
        errors.push(EngineError::new("identity", "no appid in environment or argv"));
        0
    });

    // Only assert "shortcut" from a value we actually have. An absent appid
    // means unknown, and claiming a shortcut from an absence would be
    // inventing a fact (spec §5.1).
    let is_shortcut = appid >= SHORTCUT_THRESHOLD;

    let game_name = match appid {
        0 => None,
        id => read_game_name(input, id, &mut errors),
    };

    let recorded_at_unix =
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);

    (Identity { appid, game_name, is_shortcut, recorded_at_unix }, errors)
}

/// Steam invokes `reaper SteamLaunch AppId=<id> --`, so the appid is present as
/// an argv token even when the environment is stripped (spec §7.2).
fn appid_from_reaper(input: &LaunchInput) -> Option<u64> {
    input
        .full_command()
        .iter()
        .find_map(|a| a.strip_prefix("AppId="))
        .and_then(|v| v.parse().ok())
}

/// spec §7.1 exception 2: `appmanifest_<appid>.acf`, one key, non-fatal.
///
/// The library paths come from the environment, so no library discovery is
/// needed. Absent manifest simply means `None` — every other field is keyed by
/// appid, not by name.
fn read_game_name(
    input: &LaunchInput,
    appid: u64,
    errors: &mut Vec<EngineError>,
) -> Option<String> {
    let libs = input.env.get("STEAM_COMPAT_LIBRARY_PATHS")?;

    for lib in libs.split(':').filter(|s| !s.is_empty()) {
        let manifest = input.resolve(lib).join(format!("appmanifest_{appid}.acf"));
        let Ok(text) = std::fs::read_to_string(&manifest) else { continue };

        if let Some(name) = acf_value(&text, "name") {
            return Some(name);
        }
        errors.push(EngineError::new(
            "identity",
            format!("no name key in {}", manifest.display()),
        ));
    }
    None
}

/// Pull one top-level `"key"  "value"` pair out of an ACF document.
///
/// A full VDF parse is not warranted for a single key, and staying shallow
/// keeps this read as narrow as §7.1 promises.
fn acf_value(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(&needle) else { continue };
        let rest = rest.trim_start();
        if let Some(inner) = rest.strip_prefix('"')
            && let Some(end) = inner.find('"')
        {
            return Some(inner[..end].to_string());
        }
    }
    None
}
