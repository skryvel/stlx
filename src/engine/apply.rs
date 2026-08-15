//! Apply resolved settings to a launch.
//!
//! **Ordering matters and is easy to get wrong.** This runs BEFORE the
//! snapshot is built, so the snapshot describes the launch that will actually
//! happen rather than the one that would have happened without config. A
//! document whose whole claim is "what is actually going to happen" must not
//! be written before the last thing that changes it.
//!
//! Nothing here can prevent a launch (spec §9). Settings add to a launch; a
//! bad wrapper makes the command fail the way any bad command does, and that
//! failure belongs to the wrapper, not to stlx refusing to start.

use crate::config::{Origin, ResolvedSettings};
use crate::engine::input::LaunchInput;
use crate::snapshot::{Change, EngineError};
use std::ffi::OsString;

/// What config changed, so the snapshot can record it rather than presenting
/// the result as if it had come from Steam.
#[derive(Debug, Default)]
pub struct Applied {
    /// Variables set by config, with the scope that set them.
    ///
    /// The caller must put these on the process it execs. Writing them into
    /// `input.env` only makes the *report* say they were applied — the game
    /// inherits this process's real environment, which nothing here touches.
    pub env_from_config: Vec<(String, String, &'static str)>,
    pub wrappers: Vec<String>,
    /// The same story in the form the report tells it, gates included.
    pub changes: Vec<Change>,
    pub errors: Vec<EngineError>,
}

/// What these settings ASK of a launch, whether or not it can be carried out.
///
/// `apply` reports what happened; this reports what was wanted, and the two
/// are not the same document. An editing window needs the second: it has to
/// show the effect of a setting the moment it is made, and the launch it
/// describes has not been recomputed yet.
///
/// Where both can be produced they must agree, which is what the
/// `describe_matches_apply` test is for.
pub fn describe(
    settings: &ResolvedSettings,
    current_layer: Option<&str>,
    tools: &[crate::engine::compat_tools::CompatTool],
) -> Vec<Change> {
    use crate::engine::compat_tools as ct;

    let mut out = Vec::new();

    if let Some(r) = &settings.compat_tool {
        // A rolling choice is a rule, and the rule alone is not an answer:
        // `newest:proton-cachyos` on screen tells you what you asked for and
        // not what you are getting. Resolved here the same way the launch
        // resolves it, so the list and the launch cannot disagree.
        let chosen = match r.value.strip_prefix(ct::NEWEST) {
            Some(family) => match ct::find(tools, &r.value) {
                Some(t) => format!("newest {family} — {}", t.display_name),
                None => format!("newest {family} — none installed"),
            },
            None => r.value.clone(),
        };
        // Choosing what Steam already chose is not a change, and saying it is
        // would put a permanent entry in everyone's list.
        let redundant = current_layer.is_some_and(|c| {
            c == r.value || ct::find(tools, &r.value).is_some_and(|t| t.name == c)
        });
        if !redundant {
            out.push(Change {
                what: "windows layer".to_string(),
                detail: match current_layer {
                    Some(cur) => format!("{chosen} instead of {cur}"),
                    None => chosen,
                },
                scope: scope(r.origin).to_string(),
            });
        }
    }

    for (key, r) in &settings.env {
        out.push(Change {
            what: "env".to_string(),
            detail: format!("{key}={}", r.value),
            scope: scope(r.origin).to_string(),
        });
    }

    if let Some(r) = &settings.wrappers
        && !r.value.iter().all(|w| w.is_empty())
    {
        out.push(Change {
            what: "wrapper".to_string(),
            detail: format!("run inside {}", r.value.join(" ")),
            scope: scope(r.origin).to_string(),
        });
    }

    out.extend(gate_changes(settings));
    out
}

/// Gates are acted on by the caller, not by `apply`, but they are still
/// something config does to the launch — and holding a game for two minutes is
/// the most conspicuous thing this tool can do. Shared so the two lists cannot
/// disagree about them.
fn gate_changes(settings: &ResolvedSettings) -> Vec<Change> {
    let mut out = Vec::new();
    let mut gated = false;

    if let Some(r) = &settings.wait_for_vr
        && r.value
    {
        gated = true;
        out.push(Change {
            what: "gate".to_string(),
            detail: "wait for a VR runtime before starting".to_string(),
            scope: scope(r.origin).to_string(),
        });
    }
    if let Some(r) = &settings.wait_for_input {
        gated = true;
        out.push(Change {
            what: "gate".to_string(),
            detail: match r.value.as_str() {
                "" => "wait for any controller before starting".to_string(),
                name => format!("wait for a controller matching \"{name}\""),
            },
            scope: scope(r.origin).to_string(),
        });
    }
    // A deadline on its own changes nothing, and listing it would claim stlx
    // did something when it did not.
    if let Some(r) = &settings.gate_timeout_secs
        && gated
    {
        out.push(Change {
            what: "gate".to_string(),
            detail: format!("give up waiting after {}s and launch anyway", r.value),
            scope: scope(r.origin).to_string(),
        });
    }
    out
}

/// Point the launch at a different Proton.
///
/// This is what gives back the choice Steam's own compatibility-tool dropdown
/// can no longer express once stlx is what is selected in it (spec §15). Steam
/// hands us the full command, so the edit is a substitution of one argument —
/// no reconstruction, and nothing is invented.
///
/// Every failure here leaves the command exactly as Steam supplied it and
/// records why. Launching on the wrong Proton is a bad outcome; not launching
/// is a worse one (spec §9).
fn swap_windows_layer(
    input: &mut LaunchInput,
    name: &str,
    scope: &'static str,
    tools: &[crate::engine::compat_tools::CompatTool],
    applied: &mut Applied,
) {
    use crate::engine::compat_tools as ct;

    let Some(chosen) = ct::find(tools, name) else {
        applied.errors.push(EngineError::new(
            "apply",
            format!("no compatibility tool named \"{name}\" is installed; Steam's choice stands"),
        ));
        return;
    };
    if !chosen.is_windows_layer() {
        applied.errors.push(EngineError::new(
            "apply",
            format!("\"{name}\" is not a Windows layer, so it cannot run a game"),
        ));
        return;
    }

    // Matched on the exact path, so a command that never mentions a compat
    // tool we know about is left alone rather than guessed at.
    let Some(current) = ct::in_command(tools, &input.command) else {
        applied.errors.push(EngineError::new(
            "apply",
            "no Proton in this command to replace — a native game, or a wrapper chooses it later"
                .to_string(),
        ));
        return;
    };
    if current.path == chosen.path {
        return; // Steam already picked it.
    }

    // Steam set the container up for the tool it thought was running. We
    // cannot change that from inside the container, so say so rather than
    // letting it surface later as an unexplained crash.
    if current.requires_appid != chosen.requires_appid {
        applied.errors.push(EngineError::new(
            "apply",
            format!(
                "{} expects runtime appid {}, but Steam set up the one for {} ({}); \
                 the container cannot be changed from in here",
                chosen.display_name,
                chosen.requires_appid.as_deref().unwrap_or("none"),
                current.display_name,
                current.requires_appid.as_deref().unwrap_or("none"),
            ),
        ));
    }

    let from = current.path.join("proton");
    let to = chosen.path.join("proton");
    for arg in input.command_os.iter_mut() {
        if arg.as_os_str() == from.as_os_str() {
            *arg = to.clone().into_os_string();
        }
    }
    input.command = input.command_os.iter().map(|a| a.to_string_lossy().into_owned()).collect();

    applied.changes.push(Change {
        what: "windows layer".to_string(),
        // A rolling choice says so, and says what it came out as. Otherwise
        // the report shows a build nobody picked by name and the reason is
        // invisible — which is the same complaint that put "Steam's choice —
        // <name>" in the picker.
        detail: match name.strip_prefix(ct::NEWEST) {
            Some(family) => format!(
                "newest {family} — {} — instead of {}",
                chosen.display_name, current.display_name
            ),
            None => format!("{} instead of {}", chosen.display_name, current.display_name),
        },
        scope: scope.to_string(),
    });
}

fn scope(origin: Origin) -> &'static str {
    match origin {
        Origin::Default => "config-default",
        Origin::Game => "config-game",
    }
}

pub fn apply(
    input: &mut LaunchInput,
    settings: &ResolvedSettings,
    tools: &[crate::engine::compat_tools::CompatTool],
) -> Applied {
    let mut applied = Applied::default();

    // Before the wrappers: swapping the Windows layer edits an argument
    // Steam supplied, while a wrapper prepends to whatever the command has
    // become. Doing it the other way round would mean searching a command we
    // had already altered.
    if let Some(chosen) = &settings.compat_tool {
        swap_windows_layer(input, &chosen.value, scope(chosen.origin), tools, &mut applied);
    }

    for (key, resolved) in &settings.env {
        let origin = scope(resolved.origin);
        input.env.insert(key.clone(), resolved.value.clone());
        applied.env_from_config.push((key.clone(), resolved.value.clone(), origin));
        applied.changes.push(Change {
            what: "env".to_string(),
            detail: format!("{key}={}", resolved.value),
            scope: origin.to_string(),
        });
    }

    if let Some(wrappers) = &settings.wrappers {
        // Outermost first: ["gamemoderun", "mangohud"] runs
        // `gamemoderun mangohud <command>`.
        let mut prefixed: Vec<OsString> =
            wrappers.value.iter().map(OsString::from).collect();

        if prefixed.iter().any(|w| w.is_empty()) {
            applied.errors.push(EngineError::new(
                "apply",
                "a wrapper entry is empty and was skipped",
            ));
            prefixed.retain(|w| !w.is_empty());
        }

        if !prefixed.is_empty() {
            applied.wrappers = wrappers.value.clone();
            applied.changes.push(Change {
                what: "wrapper".to_string(),
                detail: format!("run inside {}", wrappers.value.join(" ")),
                scope: scope(wrappers.origin).to_string(),
            });
            prefixed.extend(input.command_os.iter().cloned());
            input.command_os = prefixed;
            input.command =
                input.command_os.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        }
    }

    applied.changes.extend(gate_changes(settings));

    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Settings};
    use std::path::{Path, PathBuf};

    fn input() -> LaunchInput {
        LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap()
    }

    #[test]
    fn config_env_lands_in_the_launch_environment() {
        let mut cfg = Config::new();
        cfg.defaults.env.insert("MANGOHUD".into(), "1".into());
        let mut i = input();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &[]);

        assert_eq!(i.env.get("MANGOHUD").map(String::as_str), Some("1"));
        assert_eq!(applied.env_from_config.len(), 1);
        assert_eq!(applied.env_from_config[0].2, "config-default");
    }

    #[test]
    fn wrappers_go_in_front_outermost_first() {
        let mut cfg = Config::new();
        cfg.games.insert(
            "1145360".into(),
            Settings { wrappers: vec!["gamemoderun".into(), "mangohud".into()], ..Default::default() },
        );
        let mut i = input();
        let original_len = i.command_os.len();
        apply(&mut i, &cfg.resolve("1145360"), &[]);

        assert_eq!(i.command[0], "gamemoderun");
        assert_eq!(i.command[1], "mangohud");
        assert_eq!(i.command_os.len(), original_len + 2);
    }

    #[test]
    fn an_empty_wrapper_is_skipped_and_recorded_rather_than_breaking_the_command() {
        let mut cfg = Config::new();
        cfg.defaults.wrappers = vec!["".into()];
        let mut i = input();
        let before = i.command_os.clone();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &[]);

        assert_eq!(i.command_os, before, "the command must be untouched");
        assert!(!applied.errors.is_empty());
    }

    /// Two tools the fixture's command can actually be pointed at. Built here
    /// rather than recorded, because the fixture's Proton is whatever this
    /// machine had installed on the day it was recorded.
    ///
    /// Named per test, because `is_windows_layer` asks the filesystem whether
    /// the `proton` script is there — so two tests sharing a directory means
    /// one deleting the other's tools mid-assertion. That failure only appears
    /// in a parallel run, which is the kind that gets dismissed as a fluke.
    fn two_protons(name: &str) -> (PathBuf, Vec<crate::engine::compat_tools::CompatTool>) {
        use crate::engine::compat_tools::CompatTool;

        let root = std::env::temp_dir().join(format!("stlx-swap-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let make = |dir: &str, appid: &str| -> CompatTool {
            let path = root.join(dir);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("proton"), "#!/usr/bin/env python3\n").unwrap();
            CompatTool {
                name: dir.to_string(),
                display_name: dir.to_string(),
                source: "compatibilitytools.d".to_string(),
                path,
                layer: Some("proton".to_string()),
                requires_appid: Some(appid.to_string()),
                version: None,
                commandline: Some("/proton %verb%".to_string()),
            }
        };
        let tools = vec![make("proton-current", "4183110"), make("proton-other", "4183110")];
        (tools[0].path.join("proton"), tools)
    }

    /// The fixture's command with its Proton link replaced by ours.
    fn input_running(proton: &Path) -> LaunchInput {
        let mut i = input();
        for arg in i.command_os.iter_mut() {
            if arg.to_string_lossy().ends_with("/proton") {
                *arg = proton.to_path_buf().into_os_string();
            }
        }
        i.command = i.command_os.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        i
    }

    #[test]
    fn choosing_a_windows_layer_rewrites_the_command_steam_gave_us() {
        // The choice Steam's own dropdown can no longer express once stlx is
        // what is selected in it (spec §15).
        let (current, tools) = two_protons("choose");
        let mut cfg = Config::new();
        cfg.games.insert(
            "1145360".into(),
            Settings { compat_tool: Some("proton-other".into()), ..Default::default() },
        );

        let mut i = input_running(&current);
        let before = i.command_os.len();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &tools);

        assert!(i.command.iter().any(|a| a.ends_with("proton-other/proton")));
        assert!(!i.command.iter().any(|a| a.ends_with("proton-current/proton")));
        assert_eq!(i.command_os.len(), before, "a substitution, not an insertion");

        let change = applied.changes.iter().find(|c| c.what == "windows layer").unwrap();
        assert_eq!(change.scope, "config-game");
    }

    #[test]
    fn a_tool_that_is_not_installed_leaves_the_command_alone_and_says_so() {
        // Renaming a directory must not stop a game starting (spec §9).
        let (current, tools) = two_protons("missing");
        let mut cfg = Config::new();
        cfg.defaults.compat_tool = Some("proton-that-was-deleted".into());

        let mut i = input_running(&current);
        let before = i.command_os.clone();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &tools);

        assert_eq!(i.command_os, before);
        assert!(applied.errors.iter().any(|e| e.message.contains("is installed")));
        assert!(applied.changes.is_empty());
    }

    #[test]
    fn a_container_runtime_is_refused_as_a_windows_layer() {
        let (current, mut tools) = two_protons("container");
        tools[1].layer = Some("container-runtime".to_string());

        let mut cfg = Config::new();
        cfg.defaults.compat_tool = Some("proton-other".into());
        let mut i = input_running(&current);
        let before = i.command_os.clone();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &tools);

        assert_eq!(i.command_os, before);
        assert!(applied.errors.iter().any(|e| e.message.contains("not a Windows layer")));
    }

    #[test]
    fn needing_a_different_runtime_is_a_warning_and_not_a_refusal() {
        // Steam built the container for the tool it thought was running, and
        // we cannot change that from inside it. Saying so beats letting it
        // surface later as an unexplained crash — and beats refusing, because
        // for many games it works anyway.
        let (current, mut tools) = two_protons("runtime");
        tools[1].requires_appid = Some("1628350".to_string());

        let mut cfg = Config::new();
        cfg.defaults.compat_tool = Some("proton-other".into());
        let mut i = input_running(&current);
        let applied = apply(&mut i, &cfg.resolve("1145360"), &tools);

        assert!(i.command.iter().any(|a| a.ends_with("proton-other/proton")), "still swapped");
        assert!(applied.errors.iter().any(|e| e.message.contains("1628350")));
    }

    #[test]
    fn picking_what_steam_already_picked_changes_nothing() {
        let (current, tools) = two_protons("same");
        let mut cfg = Config::new();
        cfg.defaults.compat_tool = Some("proton-current".into());

        let mut i = input_running(&current);
        let before = i.command_os.clone();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &tools);

        assert_eq!(i.command_os, before);
        assert!(applied.changes.is_empty(), "nothing was changed, so nothing is claimed");
        assert!(applied.errors.is_empty());
    }

    #[test]
    fn a_launch_with_no_proton_to_replace_is_reported_rather_than_guessed_at() {
        let (_, tools) = two_protons("noproton");
        let mut cfg = Config::new();
        cfg.defaults.compat_tool = Some("proton-other".into());

        // The fixture's own Proton, which is not one of ours.
        let mut i = input();
        let before = i.command_os.clone();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &tools);

        assert_eq!(i.command_os, before);
        assert!(applied.errors.iter().any(|e| e.message.contains("no Proton in this command")));
    }

    #[test]
    fn describe_matches_apply_when_everything_succeeds() {
        // Two lists of the same thing WILL drift unless something forbids it.
        // `apply` reports what happened and `describe` what was wanted, so
        // they legitimately differ when a setting cannot be carried out — but
        // never when it can.
        let (current, tools) = two_protons("describe");
        let mut cfg = Config::new();
        cfg.defaults.env.insert("MANGOHUD".into(), "1".into());
        cfg.defaults.wrappers = vec!["gamemoderun".into()];
        cfg.defaults.gate_timeout_secs = Some(90);
        cfg.games.insert(
            "1145360".into(),
            Settings {
                compat_tool: Some("proton-other".into()),
                env: [("PROTON_LOG".to_string(), "1".to_string())].into_iter().collect(),
                wait_for_vr: Some(true),
                ..Default::default()
            },
        );

        let settings = cfg.resolve("1145360");
        let mut i = input_running(&current);
        let applied = apply(&mut i, &settings, &tools);
        let described = describe(&settings, Some("proton-current"), &tools);

        let flatten = |cs: &[Change]| -> Vec<String> {
            cs.iter().map(|c| format!("{}|{}|{}", c.what, c.scope, c.detail)).collect()
        };
        assert_eq!(flatten(&applied.changes), flatten(&described));
    }

    #[test]
    fn applying_twice_stacks_and_that_is_why_an_edit_rebuilds_from_scratch() {
        // Not a bug — a constraint, pinned so it cannot be forgotten. When the
        // window edits a setting, the launch is recomputed from the ORIGINAL
        // command (spec §3). Re-applying to the already-applied input instead
        // would prepend the wrapper a second time and swap a Proton that had
        // already been swapped, and both failures would reach the game.
        let mut cfg = Config::new();
        cfg.defaults.wrappers = vec!["gamemoderun".into()];

        let mut i = input();
        apply(&mut i, &cfg.resolve("1145360"), &[]);
        apply(&mut i, &cfg.resolve("1145360"), &[]);

        assert_eq!(i.command[0], "gamemoderun");
        assert_eq!(i.command[1], "gamemoderun", "stacked, as it must be assumed to");
    }

    #[test]
    fn gates_are_listed_as_changes_even_though_this_does_not_act_on_them() {
        // Holding a game for two minutes is the most conspicuous thing stlx
        // can do to a launch, so it must appear in the same list as the rest.
        let mut cfg = Config::new();
        cfg.defaults.gate_timeout_secs = Some(90);
        cfg.games.insert(
            "1145360".into(),
            Settings { wait_for_vr: Some(true), ..Default::default() },
        );
        let mut i = input();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &[]);

        let gates: Vec<&Change> =
            applied.changes.iter().filter(|c| c.what == "gate").collect();
        assert_eq!(gates.len(), 2, "the wait and its deadline: {:?}", applied.changes);
        assert_eq!(gates[0].scope, "config-game");
        assert_eq!(gates[1].scope, "config-default");
    }

    #[test]
    fn a_timeout_with_nothing_to_wait_for_is_not_a_change() {
        // A deadline on its own changes nothing about the launch, and listing
        // it would claim stlx did something when it did not.
        let mut cfg = Config::new();
        cfg.defaults.gate_timeout_secs = Some(90);
        let mut i = input();
        assert!(apply(&mut i, &cfg.resolve("1145360"), &[]).changes.is_empty());
    }

    #[test]
    fn no_config_changes_nothing() {
        let cfg = Config::new();
        let mut i = input();
        let before_cmd = i.command_os.clone();
        let before_env = i.env.clone();
        let applied = apply(&mut i, &cfg.resolve("1145360"), &[]);

        assert_eq!(i.command_os, before_cmd);
        assert_eq!(i.env, before_env);
        assert!(applied.env_from_config.is_empty());
    }
}
