//! Engine golden tests.
//!
//! The tests below use `synthetic-loader`, a hand-built fixture that exercises
//! the LOADER's mechanics only. Engine-behaviour assertions belong on the real
//! recordings (`slr-proton`, `native`, `stl-in-chain`) and are pending — see
//! plan Task 1 step 4.

use stlx::engine::input::LaunchInput;

const SYNTH: &str = "tests/fixtures/synthetic-loader";

#[test]
fn loads_a_fixture() {
    let input = LaunchInput::from_fixture(SYNTH).unwrap();
    assert!(!input.command.is_empty());
    assert!(input.env.contains_key("STEAM_COMPAT_DATA_PATH"));
}

#[test]
fn nul_parsing_preserves_spaces_within_entries() {
    let input = LaunchInput::from_fixture(SYNTH).unwrap();
    // A path with a space must remain ONE argv entry, not two.
    assert_eq!(input.command.last().unwrap(), "/games/Some Game/game.exe");
    assert_eq!(input.command.len(), 6);
}

#[test]
fn env_values_may_contain_spaces_and_equals() {
    let input = LaunchInput::from_fixture(SYNTH).unwrap();
    assert_eq!(
        input.env.get("STEAM_COMPAT_TOOL_PATHS").unwrap(),
        "/a/path with spaces:/b/other"
    );
    // An empty value is a value, not an absent key.
    assert_eq!(input.env.get("LD_PRELOAD").unwrap(), "");
}

#[test]
fn resolve_reroots_absolute_paths() {
    let input = LaunchInput::from_fixture(SYNTH).unwrap();
    let p = input.resolve("/usr/share/vulkan/icd.d");
    assert!(p.starts_with(SYNTH));
    assert!(p.ends_with("root/usr/share/vulkan/icd.d"));
    assert!(p.exists(), "fixture tree should contain the rerooted path");
}

#[test]
fn steam_root_is_already_rooted_and_must_not_be_resolved() {
    let input = LaunchInput::from_fixture(SYNTH).unwrap();
    // Regression guard: resolving a steam_root-derived path would double-root
    // it into <fixture>/root/<fixture>/root/... See plan Task 5.
    assert!(input.steam_root.ends_with("root"));
    assert!(input.steam_root.join("userdata").exists());
}
