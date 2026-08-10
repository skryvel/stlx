//! Tier 1 (spec §11): what is actually *inside* a wine prefix.
//!
//! **Deliberately not part of the snapshot.** §11's hard rule is that `snap`
//! never leaves tier 0, and there is a second reason beyond the rule: a
//! snapshot records a launch, which happened once, while a prefix's contents
//! change independently of launches. Baking these into a snapshot would freeze
//! answers that go stale the moment someone installs a runtime.
//!
//! So this is a live query. The snapshot supplies the prefix path; everything
//! here is read at the moment you ask.

use crate::engine::registry;
use crate::snapshot::EngineError;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct PrefixDetails {
    pub pfx_path: String,
    /// e.g. "Windows 11" — derived from the build number, never guessed when
    /// the number is unrecognised.
    pub windows: Option<String>,
    pub windows_build: Option<String>,
    /// Framework directories present on disk, e.g. "v4.0.30319".
    pub dotnet: Vec<String>,
    /// Non-default DLL overrides, as (dll, setting).
    pub dll_overrides: Vec<(String, String)>,
    pub installed: Vec<String>,
    pub errors: Vec<EngineError>,
}

pub fn inspect(pfx: &Path) -> PrefixDetails {
    let mut d = PrefixDetails { pfx_path: pfx.display().to_string(), ..Default::default() };

    if !pfx.is_dir() {
        d.errors.push(EngineError::new("prefix-details", "no prefix at this path"));
        return d;
    }

    let system = pfx.join("system.reg");
    let user = pfx.join("user.reg");

    // Windows version.
    match registry::section(&system, r"Software\\Microsoft\\Windows NT\\CurrentVersion") {
        Some(s) => {
            d.windows_build = s.get("CurrentBuild").or_else(|| s.get("CurrentBuildNumber")).cloned();
            d.windows = d.windows_build.as_deref().and_then(windows_name).map(str::to_string);
        }
        None => d.errors.push(EngineError::new("prefix-details", "system.reg unreadable")),
    }

    // .NET, from the filesystem: more reliable than the registry, which
    // records frameworks that were registered but may not be present.
    for dir in ["Framework64", "Framework"] {
        let base = pfx.join("drive_c/windows/Microsoft.NET").join(dir);
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('v') && !d.dotnet.contains(&name) {
                d.dotnet.push(name);
            }
        }
    }
    d.dotnet.sort();

    // DLL overrides. These are the single most common cause of "it worked
    // yesterday", so they are worth surfacing even though the list is long.
    if let Some(s) = registry::section(&user, r"Software\\Wine\\DllOverrides") {
        d.dll_overrides = s.into_iter().collect();
    }

    // Installed programs, from the uninstall tree.
    let uninstall = r"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\";
    for (_key, values) in registry::sections_under(&system, uninstall) {
        if let Some(name) = values.get("DisplayName") {
            d.installed.push(name.clone());
        }
    }
    d.installed.sort();
    d.installed.dedup();

    d
}

/// Wine reports a build number; map only the ones we are sure of.
///
/// An unrecognised build yields `None` rather than a guess — the build number
/// itself is still reported, which is the fact we actually have.
fn windows_name(build: &str) -> Option<&'static str> {
    Some(match build {
        "22000" => "Windows 11",
        "19043" | "19044" | "19045" => "Windows 10",
        "18362" | "18363" => "Windows 10",
        "17763" => "Windows 10",
        "9600" => "Windows 8.1",
        "7601" => "Windows 7",
        _ => return None,
    })
}

/// Locate a prefix from a stored snapshot, so `stlx prefix <appid>` does not
/// have to be told where anything is.
pub fn path_from_snapshot(snap: &crate::snapshot::Snapshot) -> Option<PathBuf> {
    snap.prefix.as_ref().filter(|p| p.exists).map(|p| PathBuf::from(&p.pfx_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_prefix_is_reported_not_panicked() {
        let d = inspect(Path::new("/nonexistent/pfx"));
        assert!(!d.errors.is_empty());
        assert!(d.dotnet.is_empty());
    }

    #[test]
    fn known_builds_map_to_names_and_unknown_ones_do_not() {
        assert_eq!(windows_name("22000"), Some("Windows 11"));
        assert_eq!(windows_name("7601"), Some("Windows 7"));
        // Better to report the raw build than invent a name.
        assert_eq!(windows_name("99999"), None);
    }
}
