//! Engine golden tests.
//!
//! Engine behaviour is asserted against three real recordings:
//!
//! - `slr-proton`           Hades, Proton under SteamLinuxRuntime_4
//! - `slr-proton-beamng`    BeamNG.drive, same shape without game arguments
//! - `native-in-container`  This War of Mine, native ELF in a soldier container
//!
//! `synthetic-loader` is hand-built and exercises the LOADER's mechanics only
//! (NUL parsing, spaces, empty values, rerooting). It must never be used to
//! assert engine behaviour.
//!
//! Still missing: a recording with a third-party wrapper (SteamTinkerLaunch)
//! in the chain.

use stlx::engine::input::LaunchInput;

const SYNTH: &str = "tests/fixtures/synthetic-loader";
const HADES: &str = "tests/fixtures/slr-proton";
const BEAMNG: &str = "tests/fixtures/slr-proton-beamng";
const NATIVE: &str = "tests/fixtures/native-in-container";
const STL: &str = "tests/fixtures/stl-in-chain";

fn load(fx: &str) -> LaunchInput {
    LaunchInput::from_fixture(fx).unwrap()
}

// ---------------------------------------------------------------- identity

#[test]
fn identity_reads_appid_and_name() {
    let (id, errs) = stlx::engine::identity::resolve(&load(HADES));
    assert_eq!(id.appid, 1_145_360);
    assert!(!id.is_shortcut);
    assert!(errs.is_empty(), "{errs:?}");
}

#[test]
fn identity_falls_back_to_the_reaper_appid_token() {
    // Steam passes AppId=<id> as an argv token to `reaper`, independently of
    // SteamAppId (spec §7.2). Strip the env vars and it must still resolve.
    let mut input = load(HADES);
    input.env.remove("SteamAppId");
    input.env.remove("SteamGameId");
    let (id, _) = stlx::engine::identity::resolve(&input);
    assert_eq!(id.appid, 1_145_360);
}

// ------------------------------------------------------------------- chain

#[test]
fn chain_decomposes_a_real_proton_launch() {
    let (chain, _) = stlx::engine::chain::decompose(&load(HADES));
    let roles: Vec<&str> = chain.iter().map(|l| l.role.as_str()).collect();
    assert_eq!(
        roles,
        vec!["steam-launch-wrapper", "reaper", "slr-entry-point", "proton", "game"]
    );
    assert!(chain.last().unwrap().path.ends_with("Hades.exe"));
}

#[test]
fn chain_keeps_the_games_own_arguments_on_the_game_link() {
    let (chain, _) = stlx::engine::chain::decompose(&load(HADES));
    let game = chain.last().unwrap();
    // Hades contributes ten of its own arguments.
    assert_eq!(game.args.len(), 10);
    assert!(game.args.iter().any(|a| a == "/DirectLoadShell=true"));
}

#[test]
fn chain_finds_the_scout_on_soldier_shim() {
    let (chain, _) = stlx::engine::chain::decompose(&load(NATIVE));
    let roles: Vec<&str> = chain.iter().map(|l| l.role.as_str()).collect();
    assert_eq!(
        roles,
        vec!["steam-launch-wrapper", "reaper", "slr-entry-point", "slr-shim", "game"]
    );
    // No Proton anywhere: this is a native ELF in a container.
    assert!(!roles.contains(&"proton"));
}

#[test]
fn chain_reads_the_proton_version_from_disk() {
    let (chain, _) = stlx::engine::chain::decompose(&load(HADES));
    let proton = chain.iter().find(|l| l.role == "proton").unwrap();
    assert_eq!(proton.version.as_deref(), Some("1784681208 cachyos-11.0-20260703-slr"));
}

// ----------------------------------------------------------------- runtime

#[test]
fn runtime_records_the_container_verbatim() {
    let (rt, _) = stlx::engine::runtime::detect(&load(HADES));
    // NOT an enum: SLR 4.0 matches neither "sniper" nor "soldier".
    assert_eq!(rt.container.as_deref(), Some("SteamLinuxRuntime_4"));
    assert_eq!(
        rt.windows_layer.as_deref(),
        Some("proton-cachyos-11.0-20260703-slr-x86_64")
    );
    assert!(!rt.flatpak);
}

#[test]
fn runtime_separates_container_from_windows_layer() {
    let (rt, _) = stlx::engine::runtime::detect(&load(NATIVE));
    assert_eq!(rt.container.as_deref(), Some("SteamLinuxRuntime_soldier"));
    assert_eq!(rt.container_shim.as_deref(), Some("scout-on-soldier-entry-point-v2"));
    // The whole point: containerised AND native are not alternatives.
    assert_eq!(rt.windows_layer, None);
}

// ----------------------------------------------------------- wrapped chain

#[test]
fn chain_classifies_a_third_party_wrapper() {
    let (chain, _) = stlx::engine::chain::decompose(&load(STL));
    let roles: Vec<&str> = chain.iter().map(|l| l.role.as_str()).collect();
    // No SLR entry point at all: STL replaces the whole runtime layer and
    // takes the same `waitforexitandrun` verb Proton would.
    assert_eq!(roles, vec!["steam-launch-wrapper", "reaper", "wrapper", "game"]);
    assert!(chain.last().unwrap().path.ends_with("AoE2DE_s.exe"));
    assert_eq!(chain.last().unwrap().args, vec!["SKIPINTRO"]);
}

#[test]
fn a_wrapper_means_the_windows_layer_is_not_knowable() {
    let (rt, errs) = stlx::engine::runtime::detect(&load(STL));
    assert_eq!(rt.container, None);
    // The target is a .exe, but nothing in the launch says which Proton will
    // run it — the wrapper decides later, internally. Saying "native" here
    // would be confidently wrong.
    assert_eq!(rt.windows_layer, None);
    assert!(
        errs.iter().any(|e| e.message.contains("wrapper")),
        "the unknowability must be recorded, not silently reported as native"
    );
}

// ------------------------------------------------------------------ prefix

#[test]
fn prefix_is_reported_for_a_proton_game() {
    let (prefix, _) = stlx::engine::prefix::resolve(&load(BEAMNG));
    let p = prefix.expect("BeamNG has a prefix");
    assert!(p.exists);
    assert!(p.pfx_path.ends_with("/pfx"));
}

#[test]
fn a_compatdata_directory_does_not_imply_a_wine_prefix() {
    // Steam sets STEAM_COMPAT_DATA_PATH for native launches too, and creates an
    // EMPTY compatdata directory. Reporting a prefix here would be a lie.
    let (prefix, _) = stlx::engine::prefix::resolve(&load(NATIVE));
    let p = prefix.expect("the variable is set, so the section exists");
    assert!(!p.exists, "no pfx inside compatdata for a native game");
    assert_eq!(p.wine_version, None);
}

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
fn steam_root_lives_inside_the_fixture_filesystem_root() {
    let input = LaunchInput::from_fixture(SYNTH).unwrap();
    // `root/` is the FILESYSTEM root; the Steam root sits inside it at the same
    // absolute path it would have on a real machine.
    assert!(input.steam_root.starts_with(SYNTH));
    assert!(input.steam_root.ends_with(".local/share/Steam"));
    // Regression guard: steam_root is ALREADY rerooted. Passing it through
    // resolve() again would yield <fixture>/root/<fixture>/root/... See Task 5.
    assert!(input.steam_root.join("userdata").exists());
}
