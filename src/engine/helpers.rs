//! Programs that do the jobs stlx deliberately does not.
//!
//! **Wrapping, not absorbing** — the rule that kept winetricks and the DLL
//! injectors out of this codebase (spec §12). Those projects are maintained
//! and their value is accumulated knowledge; reimplementing them means
//! reimplementing that. What stlx can do is know they exist, know what a
//! launch would need to hand them, and get out of the way.
//!
//! Offered only when installed. A list of things you could theoretically run
//! is a wiki page, and a worse one than the wiki.

use std::path::PathBuf;

/// A program worth offering, and what it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub name: &'static str,
    pub what: &'static str,
    /// Set when the program wants the prefix in its environment.
    pub wants_prefix: bool,
    pub path: PathBuf,
}

/// The table, flagged as one: nothing on the machine says which programs are
/// relevant to a wine prefix, so this is a list of what we know about.
const HELPERS: &[(&str, &str, bool)] = &[
    ("winetricks", "install components into the prefix", true),
    ("protontricks", "the same, for a Steam game's prefix", false),
    ("protonup-qt", "install Proton builds", false),
    ("ProtonUp-Qt", "install Proton builds", false),
    ("lutris", "the other launcher", false),
    ("bottles", "prefixes as a managed thing", false),
    ("corectrl", "GPU clocks and fan curves", false),
    ("goverlay", "MangoHud, configured", false),
    ("wine", "winecfg, regedit and the rest", true),
];

/// The ones actually installed, in the order above.
///
/// `PATH` rather than a fixed directory: these arrive from a distribution, a
/// Flatpak wrapper or somebody's `~/.local/bin`, and the only thing all three
/// agree on is that the name resolves.
pub fn installed(path_var: Option<&str>) -> Vec<Helper> {
    let dirs: Vec<PathBuf> = path_var
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();

    HELPERS
        .iter()
        .filter_map(|(name, what, wants_prefix)| {
            let path = dirs.iter().map(|d| d.join(name)).find(|p| is_executable(p))?;
            Some(Helper { name, what, wants_prefix: *wants_prefix, path })
        })
        .collect()
}

fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin(dir: &std::path::Path, name: &str, executable: bool) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
        if executable {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                dir.join(name),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
    }

    fn scratch(label: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-helpers-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn only_what_is_installed_is_offered() {
        // A list of things you could theoretically run is a wiki page, and a
        // worse one than the wiki.
        let dir = scratch("installed");
        bin(&dir, "winetricks", true);
        bin(&dir, "corectrl", true);

        let found = installed(Some(&dir.display().to_string()));
        let names: Vec<&str> = found.iter().map(|h| h.name).collect();
        assert_eq!(names, ["winetricks", "corectrl"]);
    }

    #[test]
    fn a_file_that_is_not_executable_is_not_a_program() {
        let dir = scratch("nonexec");
        bin(&dir, "winetricks", false);
        assert!(installed(Some(&dir.display().to_string())).is_empty());
    }

    #[test]
    fn no_path_means_nothing_rather_than_a_guess() {
        assert!(installed(None).is_empty());
    }
}
