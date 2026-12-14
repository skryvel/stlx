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


/// MangoHud's sample config: every option, commented. The file the
/// "create it from the example" offer copies, when the distribution ships it.
pub const CONF_DOCS: &str = "https://github.com/flightlessmango/MangoHud/blob/master/data/MangoHud.conf";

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
    if !in_chain && !by_env && files.is_empty() && implicit_layer(input).is_none() {
        return Vec::new();
    }

    // What `MANGOHUD=1` would actually switch on, if anything.
    let layer = implicit_layer(input);

    let mut out = vec![match (in_chain, by_env) {
        (true, _) => Fact::plain("mangohud", "in this launch's command"),
        (false, true) => Fact::plain("mangohud", "enabled by MANGOHUD in the environment"),
        // Not on — but on most machines it is one variable away, and saying
        // so is worth more than saying it is absent. The offer is attached
        // only when the layer that reads that variable is really installed.
        (false, false) => Fact {
            what: "mangohud".to_string(),
            detail: match &layer {
                Some(_) => "not in this launch — its Vulkan layer is installed, so MANGOHUD=1 \
                            is enough for a Vulkan game"
                    .to_string(),
                None => "not in this launch (configuration exists, though)".to_string(),
            },
            concern: None,
            offer: layer
                .is_some()
                .then(|| ("MANGOHUD".to_string(), "1".to_string())),
            path: None,
            example: None,
            wrapper: None,
            docs: None,
        },
    }];

    if let Some(path) = &layer {
        out.push(Fact::at("vulkan layer", path.clone()));
    }

    // First wins, and saying which is the entire point.
    for (index, (what, path)) in files.iter().enumerate() {
        out.push(Fact {
            concern: (index == 0 && files.len() > 1 && *what != "global").then(|| {
                "MangoHud stops at the first configuration it finds, so this one wins and \
                 the global file below is not read at all. A per-game file written once \
                 and forgotten is the usual reason a global setting appears to do nothing."
                    .to_string()
            }),
            ..Fact::at(what, path.clone()).documented(CONF_DOCS)
        });
    }

    // The path that is NOT there, which is the one you want when the answer is
    // "settings for this game only".
    //
    // Every other path in this report is somewhere something already is. This
    // one is a place, named because MangoHud will look there and find nothing:
    // without it, a reader who wants to tune one game has to know the naming
    // rule — `Game.exe` becomes `Game.conf`, extension replaced rather than
    // appended — and getting it wrong looks exactly like MangoHud ignoring the
    // file. The row cannot be opened, but the folder it names can.
    if let Some(path) = absent_per_game(input, exe) {
        out.push(Fact {
            example: example_config(input),
            ..Fact::at("per-game (none yet)", path).documented(CONF_DOCS)
        });
    }

    out
}

/// The annotated example MangoHud ships, if this machine has the docs.
///
/// **Found, not written here.** It is four hundred lines listing every option
/// with what it does, for the version that is actually installed — anything
/// hand-written in this repository would be a worse copy of it that goes stale
/// on the next MangoHud release. `None` on a machine whose packaging leaves
/// the docs out, which costs nothing: the file still gets created, with a
/// comment saying where the options are documented.
fn example_config(input: &LaunchInput) -> Option<String> {
    let home = input.env.get("HOME").cloned().unwrap_or_default();
    [
        "/usr/share/doc/mangohud/MangoHud.conf.example".to_string(),
        "/usr/local/share/doc/mangohud/MangoHud.conf.example".to_string(),
        format!("{}/.local/share/doc/mangohud/MangoHud.conf.example", home.trim_end_matches('/')),
    ]
    .into_iter()
    .find(|p| input.resolve(p).is_file())
}

/// Where a per-game configuration would go, when there is not one.
///
/// `None` once one exists — at that point the row above is the answer and this
/// would be the same path twice.
fn absent_per_game(input: &LaunchInput, exe: &str) -> Option<String> {
    let path = per_game_path(input, exe)?;
    (!input.resolve(&path).is_file()).then_some(path)
}

/// The Vulkan layer that `MANGOHUD=1` switches on, if it is installed.
///
/// **Found by what it declares, not by its name.** An implicit layer manifest
/// names the variable that enables it, so the layer whose `enable_environment`
/// is `MANGOHUD=1` *is* the definition of what setting that variable does —
/// no filename matching, and it stays right if the file is ever renamed.
///
/// Worth reading rather than assuming, because our own hint text said this
/// variable "only tells an already-loaded MangoHud to show itself" and that a
/// wrapper was required. The manifest says otherwise: for a Vulkan game the
/// loader loads the layer and the variable is the whole switch. The wrapper is
/// for OpenGL, which needs `LD_PRELOAD` instead.
fn implicit_layer(input: &LaunchInput) -> Option<String> {
    let home = input.env.get("HOME").cloned().unwrap_or_default();
    let dirs = [
        format!("{home}/.local/share/vulkan/implicit_layer.d"),
        "/usr/share/vulkan/implicit_layer.d".to_string(),
        "/usr/local/share/vulkan/implicit_layer.d".to_string(),
        "/etc/vulkan/implicit_layer.d".to_string(),
    ];

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(input.resolve(&dir)) else { continue };
        let mut paths: Vec<_> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        paths.sort();

        for path in paths {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
            let enables = v
                .get("layer")
                .and_then(|l| l.get("enable_environment"))
                .and_then(|e| e.get("MANGOHUD"))
                .is_some();
            if enables {
                // The unrerooted path: this is a report about the machine, and
                // a fixture's prefix would be noise in it.
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                return Some(format!("{dir}/{name}"));
            }
        }
    }
    None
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

    if let Some(per_game) = per_game_path(input, exe)
        && input.resolve(&per_game).is_file()
    {
        out.push(("per-game", per_game));
    }

    let global = format!("{dir}/MangoHud.conf");
    if input.resolve(&global).is_file() {
        out.push(("global", global));
    }

    out
}

/// Where MangoHud looks for this game's own configuration.
///
/// `Game.exe` is looked up as `Game.conf` — the extension is **replaced**, not
/// appended, which is the sort of detail that makes a hand-written guess
/// silently miss, and the reason naming this path is worth doing at all.
fn per_game_path(input: &LaunchInput, exe: &str) -> Option<String> {
    let home = input.env.get("HOME").filter(|h| !h.is_empty())?;
    let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe);
    if stem.is_empty() {
        return None;
    }
    Some(format!("{}/.config/MangoHud/{stem}.conf", home.trim_end_matches('/')))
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

    /// A whole little machine under one directory.
    ///
    /// Rerooted rather than reading the real `/`, which these tests used to
    /// do for HOME's sake. That was fine until the layer scan arrived and
    /// started reading `/usr/share/vulkan` — on a machine with MangoHud
    /// installed, "a machine without MangoHud" became untestable. What the
    /// test finds is now only what the test wrote, absences included.
    fn input_with(root: &std::path::Path) -> LaunchInput {
        let mut i = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        i.env.insert("HOME".into(), "/home/tester".into());
        i.fs_root = root.to_path_buf();
        i
    }

    /// Returns the root and the HOME inside it.
    fn scratch(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("stlx-mango-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let home = d.join("home/tester");
        std::fs::create_dir_all(home.join(".config/MangoHud")).unwrap();
        (d, home)
    }

    /// MangoHud's implicit layer, as its package installs it.
    fn install_layer(root: &std::path::Path) {
        let dir = root.join("usr/share/vulkan/implicit_layer.d");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("MangoHud.x86_64.json"),
            r#"{"file_format_version":"1.0.0","layer":{
                 "name":"VK_LAYER_MANGOHUD_overlay_x86_64",
                 "library_path":"/usr/lib/mangohud/libMangoHud.so",
                 "enable_environment":{"MANGOHUD":"1"},
                 "disable_environment":{"DISABLE_MANGOHUD":"1"}}}"#,
        )
        .unwrap();
    }

    #[test]
    fn a_machine_without_mangohud_gets_no_section() {
        // Including the place a per-game file WOULD go, which exists on every
        // machine — naming it must not be what makes the section appear.
        let (root, _home) = scratch("none");
        let i = input_with(&root);
        assert!(inspect(&i, &[game("/games/G.exe")]).is_empty());
    }

    #[test]
    fn a_per_game_file_is_reported_as_beating_the_global_one() {
        // The failure this exists for: a forgotten Game.conf silently wins and
        // the global file people are editing is never read.
        let (root, home) = scratch("pergame");
        std::fs::write(home.join(".config/MangoHud/G.conf"), "fps\n").unwrap();
        std::fs::write(home.join(".config/MangoHud/MangoHud.conf"), "fps_limit=60\n").unwrap();

        let i = input_with(&root);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        let what: Vec<&str> = facts.iter().map(|f| f.what.as_str()).collect();

        assert_eq!(what, ["mangohud", "per-game", "global"]);
        assert!(facts[1].concern.is_some(), "the one that wins should say so");
        assert!(facts[2].concern.is_none());
    }

    #[test]
    fn a_global_file_alone_carries_no_warning() {
        // Nothing is being shadowed, so there is nothing to warn about.
        let (root, home) = scratch("global");
        std::fs::write(home.join(".config/MangoHud/MangoHud.conf"), "fps\n").unwrap();

        let i = input_with(&root);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        let what: Vec<&str> = facts.iter().map(|f| f.what.as_str()).collect();

        assert_eq!(what, ["mangohud", "global", "per-game (none yet)"]);
        assert!(facts.iter().all(|f| f.concern.is_none()), "nothing is shadowed");
    }

    #[test]
    fn the_per_game_path_is_named_even_though_it_is_not_there() {
        // The one path in this report that is a PLACE rather than a thing.
        // Somebody who wants to tune a single game has to know that `G.exe`
        // becomes `G.conf` — extension replaced, not appended — and getting it
        // wrong looks exactly like MangoHud ignoring the file.
        let (root, home) = scratch("absent");
        std::fs::write(home.join(".config/MangoHud/MangoHud.conf"), "fps\n").unwrap();

        let i = input_with(&root);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        let offered = facts.iter().find(|f| f.what == "per-game (none yet)").expect("the place");

        assert!(offered.detail.ends_with("/.config/MangoHud/G.conf"), "{}", offered.detail);
        // Openable as a path, so the folder it names is one press away.
        assert_eq!(offered.path.as_deref(), Some(offered.detail.as_str()));
    }

    #[test]
    fn a_per_game_file_that_exists_is_not_also_offered_as_absent() {
        let (root, home) = scratch("both");
        std::fs::write(home.join(".config/MangoHud/G.conf"), "fps\n").unwrap();

        let i = input_with(&root);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        let what: Vec<&str> = facts.iter().map(|f| f.what.as_str()).collect();

        assert_eq!(what, ["mangohud", "per-game"], "the same path twice would be noise:\n{what:?}");
    }

    #[test]
    fn the_extension_is_replaced_and_not_appended() {
        // MangoHud looks for `Game.conf`, not `Game.exe.conf`. Getting this
        // backwards would report "no per-game config" for everyone who has one.
        let (root, home) = scratch("stem");
        std::fs::write(home.join(".config/MangoHud/G.conf"), "fps\n").unwrap();

        let i = input_with(&root);
        let files = config_files(&i, "G.exe");
        assert_eq!(files.len(), 1);
        assert!(files[0].1.ends_with("/G.conf"));
    }

    #[test]
    fn mangohud_in_the_chain_is_recognised_by_name() {
        let (root, _home) = scratch("chain");
        let i = input_with(&root);
        let facts = inspect(&i, &[wrapper("/usr/bin/mangohud"), game("/games/G.exe")]);
        assert_eq!(facts[0].detail, "in this launch's command");
    }

    #[test]
    fn an_installed_layer_turns_the_absence_into_an_offer() {
        // The question this answers: "this run has no overlay — now what?"
        // The layer being installed is what makes MANGOHUD=1 sufficient, so
        // the offer rides on having found it rather than on wishful thinking.
        let (root, _home) = scratch("offer");
        install_layer(&root);

        let i = input_with(&root);
        let facts = inspect(&i, &[game("/games/G.exe")]);
        let hud = &facts[0];

        assert_eq!(hud.offer, Some(("MANGOHUD".to_string(), "1".to_string())));
        assert!(hud.detail.contains("MANGOHUD=1"));
        assert!(
            facts.iter().any(|f| f.what == "vulkan layer"),
            "say WHY the offer would work"
        );
    }

    #[test]
    fn no_layer_means_no_offer() {
        // Setting the variable on a machine without the layer does nothing at
        // all, and a button that does nothing is worse than no button.
        let (root, home) = scratch("nolayer");
        std::fs::write(home.join(".config/MangoHud/MangoHud.conf"), "fps\n").unwrap();

        let i = input_with(&root);
        let facts = inspect(&i, &[game("/games/G.exe")]);
        assert_eq!(facts[0].offer, None);
    }

    #[test]
    fn a_layer_is_found_by_what_it_declares_not_by_its_name() {
        // Renaming the manifest must not lose it: the layer that names
        // MANGOHUD as its enable_environment IS the one that variable turns on.
        let (root, _home) = scratch("renamed");
        install_layer(&root);
        let dir = root.join("usr/share/vulkan/implicit_layer.d");
        std::fs::rename(dir.join("MangoHud.x86_64.json"), dir.join("zz-overlay.json")).unwrap();

        let i = input_with(&root);
        assert!(inspect(&i, &[game("/games/G.exe")])[0].offer.is_some());
    }
}
