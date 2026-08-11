//! Who is launching: appid, name, shortcut flag, timestamp.

use crate::engine::input::LaunchInput;
use crate::snapshot::EngineError;
use std::time::{SystemTime, UNIX_EPOCH};

/// Non-Steam shortcuts are allocated ids in the top half of the u32 range.
const SHORTCUT_THRESHOLD: u64 = 1 << 31;

pub struct Identity {
    pub appid: u64,
    /// What this game is filed under: the snapshot directory and the config
    /// section. `appid` for a Steam launch, so nothing existing moves.
    ///
    /// Steam is not the only launcher, and outside it `SteamAppId` is absent —
    /// so every non-Steam game was landing in `snapshots/0` together and no
    /// per-game setting could ever match. Measured with two Lutris games: two
    /// snapshots, one directory.
    pub key: String,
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
        // Outside Steam there is no appmanifest, but a launcher may have said
        // so outright — Lutris exports GAME_NAME. Reading it beats reporting
        // "(unknown game)" for everything that is not a Steam title.
        0 => input.env.get("GAME_NAME").filter(|n| !n.trim().is_empty()).cloned(),
        id => read_game_name(input, id, &mut errors),
    };

    let recorded_at_unix =
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);

    (Identity { appid, key: key(input, appid), game_name, is_shortcut, recorded_at_unix }, errors)
}

/// The key for a launch, computed without building a whole identity.
///
/// `main` needs it BEFORE the snapshot exists: config has to be resolved and
/// applied before the snapshot is built, and config is filed under this.
pub fn game_key(input: &LaunchInput) -> String {
    key(input, appid_of(input))
}

/// The appid from the environment, or from the reaper's argv, or zero.
fn appid_of(input: &LaunchInput) -> u64 {
    input
        .env
        .get("SteamAppId")
        .or_else(|| input.env.get("SteamGameId"))
        .and_then(|v| v.parse::<u64>().ok())
        .or_else(|| appid_from_reaper(input))
        .unwrap_or(0)
}

/// What to file this launch under.
///
/// Steam first and unchanged, so existing snapshots and config keep working.
/// Then Lutris, then a last resort taken from the command itself.
///
/// **Not `LUTRIS_GAME_UUID`.** It looks exactly like the right answer and is
/// the wrong one: Lutris sets it to a fresh `uuid4()` per launch
/// (`monitored_command.py:135`), so it would file every run of one game
/// separately. `GAME_NAME` is the stable one.
fn key(input: &LaunchInput, appid: u64) -> String {
    if appid != 0 {
        return appid.to_string();
    }
    if input.env.contains_key("LUTRIS_GAME_UUID")
        && let Some(name) = input.env.get("GAME_NAME").filter(|n| !n.trim().is_empty())
    {
        return format!("lutris-{}", slug(name));
    }
    match executable(input) {
        Some(exe) => format!("cmd-{}", slug(&exe)),
        None => "0".to_string(),
    }
}

/// The thing being launched, as far as the command reveals it.
///
/// The LAST Windows executable, or failing that the last absolute path. Not
/// the first entry: under a launcher that is the runner — wine, a wrapper —
/// and identical for every game it starts, which is the collision this exists
/// to avoid rather than reproduce.
fn executable(input: &LaunchInput) -> Option<String> {
    let command = input.full_command();
    let pick = command
        .iter()
        .rfind(|a| a.to_ascii_lowercase().ends_with(".exe"))
        .or_else(|| command.iter().rfind(|a| a.starts_with('/')))?;
    Some(pick.rsplit('/').next().unwrap_or(pick).to_string())
}

/// Safe as a directory name and readable in a config file.
fn slug(s: &str) -> String {
    let out: String = s
        .trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' { c } else { '-' })
        .collect();
    // Collapse runs, so "A  Game!" and "A--Game-" do not become two keys.
    let mut collapsed = String::with_capacity(out.len());
    for c in out.chars() {
        if c == '-' && collapsed.ends_with('-') {
            continue;
        }
        collapsed.push(c);
    }
    collapsed.trim_matches('-').to_ascii_lowercase()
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
