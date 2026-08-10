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

fn scope(origin: Origin) -> &'static str {
    match origin {
        Origin::Default => "config-default",
        Origin::Game => "config-game",
    }
}

pub fn apply(input: &mut LaunchInput, settings: &ResolvedSettings) -> Applied {
    let mut applied = Applied::default();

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

    // Gates are acted on by the caller, not here, but they are still something
    // config did to the launch — and holding a game for two minutes is the
    // most conspicuous thing this tool can do. It belongs in the same list.
    let mut gated = false;
    if let Some(r) = &settings.wait_for_vr
        && r.value
    {
        gated = true;
        applied.changes.push(Change {
            what: "gate".to_string(),
            detail: "wait for a VR runtime before starting".to_string(),
            scope: scope(r.origin).to_string(),
        });
    }
    if let Some(r) = &settings.wait_for_input {
        gated = true;
        applied.changes.push(Change {
            what: "gate".to_string(),
            detail: match r.value.as_str() {
                "" => "wait for any controller before starting".to_string(),
                name => format!("wait for a controller matching \"{name}\""),
            },
            scope: scope(r.origin).to_string(),
        });
    }
    if let Some(r) = &settings.gate_timeout_secs
        && gated
    {
        applied.changes.push(Change {
            what: "gate".to_string(),
            detail: format!("give up waiting after {}s and launch anyway", r.value),
            scope: scope(r.origin).to_string(),
        });
    }

    applied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Settings};

    fn input() -> LaunchInput {
        LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap()
    }

    #[test]
    fn config_env_lands_in_the_launch_environment() {
        let mut cfg = Config::new();
        cfg.defaults.env.insert("MANGOHUD".into(), "1".into());
        let mut i = input();
        let applied = apply(&mut i, &cfg.resolve(1145360));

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
        apply(&mut i, &cfg.resolve(1145360));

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
        let applied = apply(&mut i, &cfg.resolve(1145360));

        assert_eq!(i.command_os, before, "the command must be untouched");
        assert!(!applied.errors.is_empty());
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
        let applied = apply(&mut i, &cfg.resolve(1145360));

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
        assert!(apply(&mut i, &cfg.resolve(1145360)).changes.is_empty());
    }

    #[test]
    fn no_config_changes_nothing() {
        let cfg = Config::new();
        let mut i = input();
        let before_cmd = i.command_os.clone();
        let before_env = i.env.clone();
        let applied = apply(&mut i, &cfg.resolve(1145360));

        assert_eq!(i.command_os, before_cmd);
        assert_eq!(i.env, before_env);
        assert!(applied.env_from_config.is_empty());
    }
}
