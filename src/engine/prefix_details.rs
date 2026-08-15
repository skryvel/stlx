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
    /// What lives inside the prefix that nothing else would put back.
    pub user_data: Vec<UserData>,
    pub errors: Vec<EngineError>,
}

/// One of the Windows user directories, and what is in it.
///
/// **The answer to "what do I lose if this prefix goes".** Proton rebuilds a
/// missing prefix from its own copy on the next launch — verified in its
/// `setup_prefix`, which recreates `drive_c` whenever the creation guard is
/// gone — so the skeleton comes back for free. What does not come back is
/// this: saves under Documents, configuration under AppData, anything a mod
/// installer wrote. A confirmation that says "are you sure" knows nothing; one
/// that says "345 MB in Documents" is a decision.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserData {
    pub what: String,
    pub files: usize,
    pub bytes: u64,
}

/// The Windows user directories worth counting, by the name they have here.
///
/// Not every directory: a prefix has thirty, most of them empty stubs wine
/// creates, and listing those buries the four that hold anything. Temp is
/// counted because it is often the biggest thing in a prefix and is exactly
/// what somebody short of disk space is looking for.
const USER_DIRS: &[&str] = &["Documents", "AppData", "Saved Games", "Desktop", "Downloads", "Temp"];

/// What is in the prefix's user directories.
///
/// Symlinks are skipped rather than followed. Proton links `My Documents` to
/// `Documents` and several others besides, so following them counts the same
/// files twice and reports a prefix as double its size — which for a number
/// meant to inform a deletion is worse than reporting nothing.
///
/// Bounded depth. This runs on request, not in a launch, but a save directory
/// with a hundred thousand shader files should not turn a question into a
/// pause.
fn user_data(pfx: &Path) -> Vec<UserData> {
    let users = pfx.join("drive_c/users");
    let Ok(entries) = std::fs::read_dir(&users) else {
        return Vec::new();
    };

    let mut out: Vec<UserData> = Vec::new();
    for user in entries.filter_map(|e| e.ok()) {
        if user.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        for name in USER_DIRS {
            let dir = user.path().join(name);
            if !dir.is_dir() || dir.read_link().is_ok() {
                continue;
            }
            let (files, bytes) = weigh(&dir, 6);
            if files == 0 {
                continue;
            }
            match out.iter_mut().find(|d| d.what == *name) {
                Some(found) => {
                    found.files += files;
                    found.bytes += bytes;
                }
                None => out.push(UserData { what: (*name).to_string(), files, bytes }),
            }
        }
    }
    out.sort_by_key(|d| std::cmp::Reverse(d.bytes));
    out
}

fn weigh(dir: &Path, depth: usize) -> (usize, u64) {
    if depth == 0 {
        return (0, 0);
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let (mut files, mut bytes) = (0, 0);
    for entry in entries.filter_map(|e| e.ok()) {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let (f, b) = weigh(&entry.path(), depth - 1);
            files += f;
            bytes += b;
        } else if let Ok(meta) = entry.metadata() {
            files += 1;
            bytes += meta.len();
        }
    }
    (files, bytes)
}

pub fn inspect(pfx: &Path) -> PrefixDetails {
    let mut d = PrefixDetails { pfx_path: pfx.display().to_string(), ..Default::default() };

    if !pfx.is_dir() {
        d.errors.push(EngineError::new("prefix-details", "no prefix at this path"));
        return d;
    }

    d.user_data = user_data(pfx);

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

#[cfg(test)]
mod user_data_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-userdata-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_linked_directory_is_not_counted_twice() {
        // A real prefix reports `Documents` and `My Documents` as the same
        // 345 MB, because Proton links one to the other. Following both would
        // tell somebody deciding whether to delete a prefix that it holds
        // twice what it does.
        let pfx = scratch("links");
        let user = pfx.join("drive_c/users/steamuser");
        std::fs::create_dir_all(user.join("Documents/My Games")).unwrap();
        std::fs::write(user.join("Documents/My Games/save.dat"), vec![0u8; 2048]).unwrap();
        std::os::unix::fs::symlink("Documents", user.join("My Documents")).unwrap();
        std::os::unix::fs::symlink("Documents", user.join("Desktop")).unwrap();

        let found = user_data(&pfx);
        let documents: Vec<&UserData> = found.iter().filter(|d| d.what == "Documents").collect();

        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0].files, 1);
        assert_eq!(documents[0].bytes, 2048);
        assert!(
            !found.iter().any(|d| d.what == "Desktop"),
            "a symlinked directory is the same files under another name"
        );
    }

    #[test]
    fn empty_stubs_are_not_listed() {
        // Wine creates thirty of these. Listing the empty ones buries the few
        // that hold something, which is the only reason to look.
        let pfx = scratch("empty");
        let user = pfx.join("drive_c/users/steamuser");
        std::fs::create_dir_all(user.join("Documents")).unwrap();
        std::fs::create_dir_all(user.join("Downloads")).unwrap();
        std::fs::write(user.join("Downloads/thing.exe"), vec![0u8; 10]).unwrap();

        let found = user_data(&pfx);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "Downloads");
    }

    #[test]
    fn the_biggest_comes_first() {
        // Whoever is looking is deciding what it costs to delete this, so the
        // number that decides it goes at the top.
        let pfx = scratch("order");
        let user = pfx.join("drive_c/users/steamuser");
        for (dir, size) in [("Documents", 10usize), ("Temp", 4096), ("AppData", 100)] {
            std::fs::create_dir_all(user.join(dir)).unwrap();
            std::fs::write(user.join(dir).join("f"), vec![0u8; size]).unwrap();
        }
        let found = user_data(&pfx);
        let names: Vec<&str> = found.iter().map(|d| d.what.as_str()).collect();
        assert_eq!(names, ["Temp", "AppData", "Documents"]);
    }
}
