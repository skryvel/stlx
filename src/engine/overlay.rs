//! MangoHUD: whether it is in this launch, and which config it will read.
//!
//! The useful fact is not "is MangoHUD installed" — it is **which of its three
//! configuration files wins**. MangoHud looks for `MANGOHUD_CONFIGFILE`, then
//! `~/.config/MangoHud/<executable>.conf`, then `~/.config/MangoHud/MangoHud.conf`,
//! and stops at the first it finds. A per-game file written months ago and
//! forgotten silently beats the global one, and nothing anywhere says so.
//!
//! Same shape as the Mesa drirc check, and for the same reason: a
//! per-application file you are not thinking about is invisible until it is
//! the answer.

use crate::engine::input::LaunchInput;
use crate::snapshot::{ChainLink, Fact};

/// Variables that change what the overlay shows, or whether it appears.
pub const OVERRIDES: &[&str] =
    &["MANGOHUD", "MANGOHUD_CONFIG", "MANGOHUD_CONFIGFILE", "MANGOHUD_DLSYM"];

pub fn inspect(input: &LaunchInput, chain: &[ChainLink]) -> Vec<Fact> {
    let in_chain = chain.iter().any(|l| l.path.rsplit('/').next().is_some_and(is_mangohud));
    let by_env = input.env.get("MANGOHUD").is_some_and(|v| v != "0");

    let exe = chain
        .iter()
        .find(|l| l.role == "game")
        .and_then(|l| l.path.rsplit('/').next())
        .unwrap_or_default();

    let files = config_files(input, exe);

    // Nothing to say on a machine that does not use it.
    if !in_chain && !by_env && files.is_empty() {
        return Vec::new();
    }

    let mut out = vec![Fact::plain(
        "mangohud",
        match (in_chain, by_env) {
            (true, _) => "in this launch's command",
            (false, true) => "enabled by MANGOHUD in the environment",
            (false, false) => "not in this launch (configuration exists, though)",
        },
    )];

    // First wins, and saying which is the entire point.
    for (index, (what, path)) in files.iter().enumerate() {
        out.push(Fact {
            what: what.to_string(),
            detail: path.clone(),
            concern: (index == 0 && files.len() > 1 && *what != "global").then(|| {
                "MangoHud stops at the first configuration it finds, so this one wins and \
                 the global file below is not read at all. A per-game file written once \
                 and forgotten is the usual reason a global setting appears to do nothing."
                    .to_string()
            }),
        });
    }

    out
}

/// The files MangoHud would consult, in the order it consults them.
fn config_files(input: &LaunchInput, exe: &str) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();

    if let Some(explicit) = input.env.get("MANGOHUD_CONFIGFILE").filter(|v| !v.is_empty())
        && input.resolve(explicit).is_file()
    {
        out.push(("configfile", explicit.clone()));
    }

    let Some(home) = input.env.get("HOME").filter(|h| !h.is_empty()) else { return out };
    let dir = format!("{}/.config/MangoHud", home.trim_end_matches('/'));

    // `Game.exe` is looked up as `Game.conf` — the extension is replaced, not
    // appended, which is the sort of detail that makes a hand-written guess
    // silently miss.
    let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe);
    if !stem.is_empty() {
        let per_game = format!("{dir}/{stem}.conf");
        if input.resolve(&per_game).is_file() {
            out.push(("per-game", per_game));
        }
    }

    let global = format!("{dir}/MangoHud.conf");
    if input.resolve(&global).is_file() {
        out.push(("global", global));
    }

    out
}

fn is_mangohud(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "mangohud" || n == "mangohud.x86_64" || n == "mangohud.x86"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(path: &str) -> ChainLink {
        ChainLink {
            role: "game".to_string(),
            path: path.to_string(),
            args: Vec::new(),
            version: None,
        }
    }

    fn wrapper(path: &str) -> ChainLink {
        ChainLink {
            role: "wrapper".to_string(),
            path: path.to_string(),
            args: Vec::new(),
            version: None,
        }
    }

    fn input_with(home: &std::path::Path) -> LaunchInput {
        let mut i = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        i.env.insert("HOME".into(), home.display().to_string());
        // The fixture reroots absolute paths; this test writes real files.
        i.fs_root = std::path::PathBuf::from("/");
        i
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-mango-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".config/MangoHud")).unwrap();
        d
    }

    #[test]
    fn a_machine_without_mangohud_gets_no_section() {
        let home = scratch("none");
        let i = input_with(&home);
        assert!(inspect(&i, &[game("/games/G.exe")]).is_empty());
    }

    #[test]
    fn a_per_game_file_is_reported_as_beating_the_global_one() {
        // The failure this exists for: a forgotten Game.conf silently wins and
        // the global file people are editing is never read.
        let home = scratch("pergame");
        std::fs::write(home.join(".config/MangoHud/G.conf"), "fps\n").unwrap();
        std::fs::write(home.join(".config/MangoHud/MangoHud.conf"), "fps_limit=60\n").unwrap();

        let i = input_with(&home);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        let what: Vec<&str> = facts.iter().map(|f| f.what.as_str()).collect();

        assert_eq!(what, ["mangohud", "per-game", "global"]);
        assert!(facts[1].concern.is_some(), "the one that wins should say so");
        assert!(facts[2].concern.is_none());
    }

    #[test]
    fn a_global_file_alone_carries_no_warning() {
        // Nothing is being shadowed, so there is nothing to warn about.
        let home = scratch("global");
        std::fs::write(home.join(".config/MangoHud/MangoHud.conf"), "fps\n").unwrap();

        let i = input_with(&home);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[1].what, "global");
        assert!(facts[1].concern.is_none());
    }

    #[test]
    fn the_extension_is_replaced_and_not_appended() {
        // MangoHud looks for `Game.conf`, not `Game.exe.conf`. Getting this
        // backwards would report "no per-game config" for everyone who has one.
        let home = scratch("stem");
        std::fs::write(home.join(".config/MangoHud/G.conf"), "fps\n").unwrap();

        let i = input_with(&home);
        let files = config_files(&i, "G.exe");
        assert_eq!(files.len(), 1);
        assert!(files[0].1.ends_with("/G.conf"));
    }

    #[test]
    fn mangohud_in_the_chain_is_recognised_by_name() {
        let home = scratch("chain");
        let i = input_with(&home);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        assert_eq!(facts[0].detail, "in this launch's command");
    }
}
