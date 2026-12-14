//! DXVK: which configuration file it will read, and whether there is one.
//!
//! The same shape as the MangoHud check, and worth a section of its own for
//! the same reason: the file that decides the answer is found by a rule nobody
//! remembers, and it is invisible until it is the problem.
//!
//! **Read from DXVK's own source, not from a wiki.** `Config::getUserConfig`
//! takes `DXVK_CONFIG_FILE`, and failing that opens the bare relative path
//! `dxvk.conf` — so it is resolved against the process's working directory,
//! not against the executable and not against the prefix. That distinction is
//! the whole reason this is hard to get right by hand: a game whose binary
//! lives in a subdirectory of its install starts in the install directory, so
//! a `dxvk.conf` placed next to the `.exe` is never read.
//!
//! And stlx knows the working directory exactly, because it IS the working
//! directory: `%command%` puts this process where the game is meant to start,
//! and `exec` hands it on unchanged. Measured, not derived.


/// DXVK's sample `dxvk.conf`: every option, commented with what it does.
/// A file at the repository root since DXVK 1.x, so a stable link rather than
/// an anchor into a README that moves.
pub const CONF_DOCS: &str = "https://github.com/doitsujin/dxvk/blob/master/dxvk.conf";

use crate::engine::input::LaunchInput;
use crate::snapshot::{Fact, Runtime};

/// Variables that change what DXVK does, or where it reads from.
///
/// A name table, kept by hand — these are read out of `getEnvVar` calls in
/// DXVK's source. It only ever surfaces variables that are SET in this launch,
/// so an extra name costs nothing and a missing one is silence.
pub const OVERRIDES: &[&str] = &[
    "DXVK_CONFIG",
    "DXVK_CONFIG_FILE",
    "DXVK_FILTER_DEVICE_NAME",
    "DXVK_FORCE_WINDOWED",
    "DXVK_FRAME_RATE",
    "DXVK_HUD",
    "DXVK_LOG_LEVEL",
    "DXVK_LOG_PATH",
    "DXVK_NO_VR",
    "DXVK_STATE_CACHE",
    "DXVK_STATE_CACHE_PATH",
];

pub fn inspect(input: &LaunchInput, runtime: &Runtime) -> Vec<Fact> {
    // A native Linux game has no DXVK to configure. The Windows layer is what
    // brings it, so its absence is the whole answer.
    if runtime.windows_layer.is_none() {
        return Vec::new();
    }

    let mut out = Vec::new();

    // An explicit choice, which the relative path below never overrides.
    if let Some(explicit) = input.env.get("DXVK_CONFIG_FILE").filter(|v| !v.is_empty()) {
        let there = input.resolve(explicit).is_file();
        out.push(Fact {
            concern: (!there).then(|| {
                "DXVK_CONFIG_FILE names a file that is not there. DXVK does not fall back \
                 to anything when the variable is set, so every option in the file you \
                 meant to point at is simply not applied."
                    .to_string()
            }),
            ..Fact::at("config file", explicit.clone()).documented(CONF_DOCS)
        });
        return with_overrides(out, input);
    }

    let Some(cwd) = &input.cwd else {
        out.push(
            Fact::plain(
                "config file",
                "dxvk.conf, in whatever directory the game starts in — which could not be read here",
            )
            .documented(CONF_DOCS),
        );
        return with_overrides(out, input);
    };

    let path = cwd.join("dxvk.conf");
    let shown = path.display().to_string();
    if input.resolve(&shown).is_file() {
        out.push(Fact::at("config file", shown).documented(CONF_DOCS));
    } else {
        // The place, not a finding. Named because the naming rule is the part
        // people get wrong: this is the directory the game STARTS in, which is
        // not necessarily the one its executable sits in.
        out.push(Fact::at("config file (none yet)", shown).documented(CONF_DOCS));
    }

    with_overrides(out, input)
}

/// `PROTON_USE_WINED3D` decides whether any of the above is read at all, so it
/// belongs beside the file rather than among a hundred and seventy variables.
fn with_overrides(mut out: Vec<Fact>, input: &LaunchInput) -> Vec<Fact> {
    if input.env.get("PROTON_USE_WINED3D").is_some_and(|v| v != "0") {
        out.push(Fact {
            concern: Some(
                "PROTON_USE_WINED3D replaces DXVK with wine's own Direct3D, so nothing \
                 above is read and no DXVK option has any effect."
                    .to_string(),
            ),
            ..Fact::plain("not in use", "PROTON_USE_WINED3D is set")
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(label: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-dxvk-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn windows() -> Runtime {
        Runtime { windows_layer: Some("proton-cachyos".to_string()), ..Default::default() }
    }

    fn input(cwd: Option<PathBuf>, env: &[(&str, &str)]) -> LaunchInput {
        let mut i = LaunchInput::from_process(Vec::new(), true);
        i.env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        i.cwd = cwd;
        i
    }

    #[test]
    fn a_native_game_has_no_dxvk_to_configure() {
        assert!(inspect(&input(None, &[]), &Runtime::default()).is_empty());
    }

    #[test]
    fn the_file_is_looked_for_where_the_game_starts_not_beside_the_executable() {
        // The distinction that makes this worth reporting: Hades is at
        // `common/Hades/x64/Hades.exe` and starts in `common/Hades`, so a
        // `dxvk.conf` next to the binary is never read.
        let dir = scratch("cwd");
        std::fs::write(dir.join("dxvk.conf"), "dxgi.syncInterval = 0\n").unwrap();

        let facts = inspect(&input(Some(dir.clone()), &[]), &windows());
        assert_eq!(facts[0].what, "config file");
        assert_eq!(facts[0].docs.as_deref(), Some(CONF_DOCS), "the row links the annotated sample");
        assert_eq!(facts[0].path.as_deref(), Some(dir.join("dxvk.conf").display().to_string().as_str()));
    }

    #[test]
    fn with_no_file_the_place_is_named_instead() {
        let dir = scratch("absent");
        let facts = inspect(&input(Some(dir.clone()), &[]), &windows());

        assert_eq!(facts[0].what, "config file (none yet)");
        assert!(facts[0].detail.ends_with("dxvk.conf"), "{}", facts[0].detail);
        assert!(facts[0].concern.is_none(), "not having one is not a problem");
    }

    #[test]
    fn an_explicit_file_that_is_not_there_is_a_problem_and_says_why() {
        // DXVK does not fall back when the variable is set, so this is the one
        // case here with a known consequence.
        let facts = inspect(
            &input(None, &[("DXVK_CONFIG_FILE", "/nonexistent/dxvk.conf")]),
            &windows(),
        );
        assert_eq!(facts[0].what, "config file");
        assert!(facts[0].concern.as_ref().unwrap().contains("does not fall back"));
    }

    #[test]
    fn wined3d_says_that_none_of_it_applies() {
        let dir = scratch("wined3d");
        let facts = inspect(
            &input(Some(dir), &[("PROTON_USE_WINED3D", "1")]),
            &windows(),
        );
        let last = facts.last().unwrap();
        assert_eq!(last.what, "not in use");
        assert!(last.concern.is_some());
    }

    #[test]
    fn wined3d_switched_off_is_not_wined3d() {
        let dir = scratch("nowined3d");
        let facts = inspect(
            &input(Some(dir), &[("PROTON_USE_WINED3D", "0")]),
            &windows(),
        );
        assert!(facts.iter().all(|f| f.what != "not in use"));
    }
}
