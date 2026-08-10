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

use crate::config::ResolvedSettings;
use crate::engine::input::LaunchInput;
use crate::snapshot::EngineError;
use std::ffi::OsString;

/// What config changed, so the snapshot can record it rather than presenting
/// the result as if it had come from Steam.
#[derive(Debug, Default)]
pub struct Applied {
    /// Variables set by config, with the scope that set them.
    pub env_from_config: Vec<(String, String, &'static str)>,
    pub wrappers: Vec<String>,
    pub errors: Vec<EngineError>,
}

pub fn apply(input: &mut LaunchInput, settings: &ResolvedSettings) -> Applied {
    let mut applied = Applied::default();

    for (key, resolved) in &settings.env {
        let origin = match resolved.origin {
            crate::config::Origin::Default => "config-default",
            crate::config::Origin::Game => "config-game",
        };
        input.env.insert(key.clone(), resolved.value.clone());
        applied.env_from_config.push((key.clone(), resolved.value.clone(), origin));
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
            prefixed.extend(input.command_os.iter().cloned());
            input.command_os = prefixed;
            input.command =
                input.command_os.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        }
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
