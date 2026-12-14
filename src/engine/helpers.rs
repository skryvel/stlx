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
    /// What to call it on screen — the plain name, or the name with
    /// `(flatpak)` after it when both are installed and they need telling
    /// apart.
    pub name: String,
    /// Arguments it needs to do anything. `wine` with none prints its usage
    /// and exits, which looked exactly like a button that does nothing.
    pub args: Vec<String>,
    /// Whether running it WHILE a game runs is a sensible thing to do.
    ///
    /// Most of these are not: installing components into a prefix, or
    /// changing which Proton is installed, while a game is using it invites
    /// exactly the corruption people come to a tool like this to avoid. A
    /// wheel panel or a clock monitor is the opposite — those are only useful
    /// while something is running.
    pub with_game: bool,
    /// One line saying what it is for. Owned rather than `&'static str`,
    /// because a tool somebody defined brings its own.
    pub what: String,
    /// Set when the program wants the prefix in its environment.
    pub wants_prefix: bool,
    pub path: PathBuf,
}

/// The table, flagged as one: nothing on the machine says which programs are
/// relevant to a wine prefix, so this is a list of what we know about.
///
/// The second column is the Flatpak application id, because a Flatpak install
/// puts *that* on `PATH` — `com.github.Matoking.protontricks`, not
/// `protontricks` — and a table looking only for the plain name misses a tool
/// that is installed and working. Both can be present, and then both are
/// offered: they are different installations with different prefixes and file
/// access, and picking one for somebody would be guessing which they meant.
///
/// An id that is wrong or has been renamed simply never matches, which makes
/// the failure a missing entry rather than a broken one.
const HELPERS: &[Entry] = &[
    Entry::new("winetricks", "", "install components into the prefix").prefix(),
    Entry::new(
        "protontricks",
        "com.github.Matoking.protontricks",
        "the same, for a Steam game's prefix",
    ),
    Entry::new("protonup-qt", "net.davidotek.pupgui2", "install Proton builds"),
    Entry::new("lutris", "net.lutris.Lutris", "the other launcher"),
    Entry::new("bottles", "com.usebottles.bottles", "prefixes as a managed thing"),
    Entry::new(
        "oversteer",
        "io.github.berarma.Oversteer",
        "wheel settings and force feedback",
    )
    .during(),
    Entry::new("corectrl", "", "GPU clocks and fan curves").during(),
    Entry::new("goverlay", "io.github.benjamimgois.goverlay", "MangoHud, configured"),
];

/// One row of the table.
struct Entry {
    name: &'static str,
    flatpak: &'static str,
    what: &'static str,
    wants_prefix: bool,
    with_game: bool,
}

impl Entry {
    const fn new(name: &'static str, flatpak: &'static str, what: &'static str) -> Self {
        Entry { name, flatpak, what, wants_prefix: false, with_game: false }
    }
    const fn prefix(mut self) -> Self {
        self.wants_prefix = true;
        self
    }
    /// Sensible to have open while a game is running.
    const fn during(mut self) -> Self {
        self.with_game = true;
        self
    }
}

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

    let found = |program: &str| -> Option<PathBuf> {
        dirs.iter().map(|d| d.join(program)).find(|p| is_executable(p))
    };

    let mut out = Vec::new();
    for entry in HELPERS {
        let (name, flatpak, what, wants_prefix) =
            (entry.name, entry.flatpak, entry.what, entry.wants_prefix);
        let native = found(name);
        let packaged = (!flatpak.is_empty()).then(|| found(flatpak)).flatten();
        // Both installed: name them apart rather than choosing. They are
        // different installations, with different file access.
        let both = native.is_some() && packaged.is_some();

        if let Some(path) = native {
            out.push(Helper {
                name: name.to_string(),
                args: Vec::new(),
                with_game: entry.with_game,
                what: what.to_string(),
                wants_prefix,
                path,
            });
        }
        if let Some(path) = packaged {
            out.push(Helper {
                name: if both {
                    format!("{name} (flatpak)")
                } else {
                    name.to_string()
                },
                args: Vec::new(),
                with_game: entry.with_game,
                what: what.to_string(),
                wants_prefix,
                path,
            });
        }
    }
    out
}

/// The programs somebody put in their own config.
///
/// **A `.exe` goes through THIS launch's wine, against THIS launch's prefix.**
/// That is the same reconstruction the Commands section prints, and it is the
/// reason a user tool is worth having here at all rather than in a desktop
/// launcher: an injector or a mod manager started against the wrong prefix, or
/// by a different build of wine than made it, is precisely the quiet damage
/// this tool exists to prevent. With no Proton in the launch there is no wine
/// that owns the prefix, so the entry is skipped rather than pointed at a
/// system wine that may not match.
///
/// Anything else is started directly. A bare name is looked up on the launch's
/// `PATH`, an absolute path is used as given, and one that resolves to nothing
/// is left out — the same rule the built-in table lives by, because an offer
/// to run something absent is a button that fails.
pub fn user(tools: &[crate::config::Tool], proton: Option<&str>, path_var: Option<&str>) -> Vec<Helper> {
    let dirs: Vec<PathBuf> = path_var
        .unwrap_or_default()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .collect();

    tools
        .iter()
        .filter(|t| !t.name.is_empty() && !t.run.is_empty())
        .filter_map(|tool| {
            let windows = tool.run.to_ascii_lowercase().ends_with(".exe");
            let (path, mut args) = if windows {
                let wine = std::path::Path::new(proton?).parent()?.join("files/bin/wine");
                if !is_executable(&wine) {
                    return None;
                }
                (wine, vec![tool.run.clone()])
            } else {
                let program = PathBuf::from(&tool.run);
                let found = if program.is_absolute() {
                    is_executable(&program).then_some(program)
                } else {
                    dirs.iter().map(|d| d.join(&tool.run)).find(|p| is_executable(p))
                };
                (found?, Vec::new())
            };
            args.extend(tool.args.iter().cloned());

            Some(Helper {
                name: tool.name.clone(),
                args,
                with_game: tool.during,
                what: if tool.what.is_empty() {
                    // Not left blank: the column beside every other tool says
                    // what it is for, and a gap reads as a tool that failed to
                    // load rather than one nobody described.
                    "yours".to_string()
                } else {
                    tool.what.clone()
                },
                // A Windows program needs the prefix; a Linux one is told
                // about it too, because a mod manager that reads WINEPREFIX is
                // exactly the sort of thing somebody puts here.
                wants_prefix: true,
                path,
            })
        })
        .collect()
}

/// The wine this launch actually uses, running its settings panel.
///
/// **Not the system `winecfg`.** A Proton prefix is built and maintained by
/// that Proton's own wine, and pointing a different build at it rewrites the
/// registry to that build's idea of correct — the kind of quiet damage this
/// tool exists to prevent. The launch already names the wine that owns this
/// prefix, so that is the one offered.
pub fn winecfg(proton_path: &str) -> Option<Helper> {
    let wine = wine_of(proton_path)?;
    Some(Helper {
        name: "winecfg".to_string(),
        args: vec!["winecfg".to_string()],
        with_game: false,
        what: "wine settings, using this launch's own wine".to_string(),
        wants_prefix: true,
        path: wine,
    })
}

/// The wine binary inside a Proton build, if this one has it where Proton
/// keeps it.
pub fn wine_of(proton_path: &str) -> Option<PathBuf> {
    let wine = std::path::Path::new(proton_path).parent()?.join("files/bin/wine");
    is_executable(&wine).then_some(wine)
}

pub(crate) fn is_executable(path: &std::path::Path) -> bool {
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

    fn tool(name: &str, run: &str) -> crate::config::Tool {
        crate::config::Tool { name: name.into(), run: run.into(), ..Default::default() }
    }

    /// A Proton layout: the script, with its wine where Proton keeps it.
    fn proton(root: &std::path::Path) -> String {
        bin(&root.join("files/bin"), "wine", true);
        bin(root, "proton", true);
        root.join("proton").display().to_string()
    }

    #[test]
    fn a_windows_tool_runs_through_this_launchs_own_wine() {
        // The whole reason a user tool belongs in this window rather than in a
        // desktop launcher: an injector started by a different build of wine
        // than made the prefix is the quiet damage this exists to prevent.
        let root = scratch("userexe");
        let script = proton(&root);

        let mut t = tool("UEVR", "/home/me/uevr/UEVRInjector.exe");
        t.args = vec!["--attach".to_string()];
        let found = user(std::slice::from_ref(&t), Some(&script), None);

        assert_eq!(found.len(), 1);
        assert!(found[0].path.ends_with("files/bin/wine"), "{:?}", found[0].path);
        assert_eq!(found[0].args, ["/home/me/uevr/UEVRInjector.exe", "--attach"]);
        assert!(found[0].wants_prefix, "it has to be pointed at this launch's prefix");
    }

    #[test]
    fn a_windows_tool_with_no_proton_in_the_launch_is_skipped() {
        // There is no wine that owns the prefix, and the system one may not
        // match it. Silence beats pointing at the wrong build.
        let t = tool("UEVR", "/home/me/uevr/UEVRInjector.exe");
        assert!(user(std::slice::from_ref(&t), None, None).is_empty());
    }

    #[test]
    fn a_linux_tool_is_found_on_the_launchs_path_and_keeps_its_arguments() {
        let root = scratch("userlinux");
        bin(&root, "modman", true);

        let mut t = tool("mod manager", "modman");
        t.args = vec!["--profile".to_string(), "Deadfire".to_string()];
        t.during = true;
        let found = user(std::slice::from_ref(&t), None, Some(&root.display().to_string()));

        assert_eq!(found[0].path, root.join("modman"));
        assert_eq!(found[0].args, ["--profile", "Deadfire"]);
        assert!(found[0].with_game, "`during` is what says it belongs beside a running game");
    }

    #[test]
    fn a_tool_that_resolves_to_nothing_is_not_offered() {
        // The same rule the built-in table lives by: an offer to run something
        // absent is a button that fails.
        let root = scratch("usermissing");
        std::fs::create_dir_all(&root).unwrap();
        let absent = tool("ghost", "not-installed-anywhere");
        let unreadable = tool("ghost2", "/nonexistent/thing");

        let path = root.display().to_string();
        assert!(user(&[absent, unreadable], None, Some(&path)).is_empty());
    }

    #[test]
    fn a_tool_with_nothing_to_say_still_says_something() {
        // The column beside every other tool says what it is for, and a gap
        // there reads as a tool that failed to load.
        let root = scratch("userwhat");
        bin(&root, "thing", true);

        let found = user(
            std::slice::from_ref(&tool("thing", "thing")),
            None,
            Some(&root.display().to_string()),
        );
        assert_eq!(found[0].what, "yours");
    }

    #[test]
    fn only_what_is_installed_is_offered() {
        // A list of things you could theoretically run is a wiki page, and a
        // worse one than the wiki.
        let dir = scratch("installed");
        bin(&dir, "winetricks", true);
        bin(&dir, "corectrl", true);

        let found = installed(Some(&dir.display().to_string()));
        let names: Vec<&str> = found.iter().map(|h| h.name.as_str()).collect();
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

#[cfg(test)]
mod flatpak_tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-flatpak-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn bin(dir: &std::path::Path, name: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_flatpak_install_is_found_under_its_application_id() {
        // A Flatpak puts `com.github.Matoking.protontricks` on PATH, never
        // `protontricks` — so a table looking only for the plain name misses
        // a tool that is installed and working. Measured on a real machine.
        let dir = scratch("id");
        bin(&dir, "com.github.Matoking.protontricks");

        let found = installed(Some(&dir.display().to_string()));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "protontricks");
    }

    #[test]
    fn both_installed_are_told_apart_rather_than_chosen_between() {
        // Different installations with different file access. Picking one
        // would be guessing which was meant.
        let dir = scratch("both");
        bin(&dir, "lutris");
        bin(&dir, "net.lutris.Lutris");

        let names: Vec<String> = installed(Some(&dir.display().to_string()))
            .into_iter()
            .map(|h| h.name)
            .collect();
        assert_eq!(names, ["lutris", "lutris (flatpak)"]);
    }
}
