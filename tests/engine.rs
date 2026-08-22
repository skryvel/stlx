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
const DEGRADED: &str = "tests/fixtures/degraded";
const TWO_NARROWED: &str = "tests/fixtures/two-accounts-narrowed";
const TWO_AMBIGUOUS: &str = "tests/fixtures/two-accounts-ambiguous";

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
fn chain_reads_the_runtime_version_from_versions_txt() {
    // SLR ships no `version` file at all — the number lives in VERSIONS.txt's
    // `depot` row. Reading toolmanifest.vdf instead reported its first line,
    // the comment "// Generated file, do not edit", as the runtime version.
    let (chain, _) = stlx::engine::chain::decompose(&load(HADES));
    let slr = chain.iter().find(|l| l.role == "slr-entry-point").unwrap();
    assert_eq!(slr.version.as_deref(), Some("4.0.20260714.251823"));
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

// ------------------------------------------------------------- launchopts

#[test]
fn launchopts_survives_vdf_escaped_quotes() {
    // The real value is:
    //   PROTON_LOG=1 RUST_LOG=\"xrizer=all,…\" …/record-launch.sh  %command%
    // A naive "([^"]*)" regex truncates at the first \" and reports
    // `RUST_LOG=\` — wrong provenance, confidently stated.
    let (opts, errs) = stlx::engine::launchopts::read(&load(BEAMNG), 284_160);
    let opts = opts.expect("BeamNG has launch options");
    assert!(opts.contains("PROTON_LOG=1"));
    assert!(opts.contains("tracked_property=debug"), "truncated at an escape: {opts}");
    assert!(errs.is_empty(), "{errs:?}");
}

#[test]
fn launchopts_is_none_when_unreadable_and_never_fatal() {
    let (opts, errs) = stlx::engine::launchopts::read(&load(DEGRADED), 1_145_360);
    assert_eq!(opts, None);
    assert!(!errs.is_empty(), "the failure must be recorded as data");
}

#[test]
fn the_appid_narrows_two_candidate_accounts() {
    let (opts, _) = stlx::engine::launchopts::read(&load(TWO_NARROWED), 1_145_360);
    let opts = opts.expect("only one account has this appid");
    assert!(!opts.contains("OTHER_ACCOUNT"));
}

#[test]
fn genuinely_ambiguous_accounts_yield_nothing_rather_than_a_guess() {
    // Reading the wrong account's file gives confidently wrong provenance,
    // which spec §7.1 rules worse than admitting ignorance.
    let (opts, errs) = stlx::engine::launchopts::read(&load(TWO_AMBIGUOUS), 1_145_360);
    assert_eq!(opts, None);
    assert!(errs.iter().any(|e| e.message.contains("ambiguous")));
}

// --------------------------------------------------------------------- env

#[test]
fn env_attributes_variables_set_in_launch_options() {
    let input = load(BEAMNG);
    let (opts, _) = stlx::engine::launchopts::read(&input, 284_160);
    let (vars, _) = stlx::engine::env::collect(&input, opts.as_deref());

    let origin = |k: &str| {
        vars.iter().find(|v| v.key == k).unwrap_or_else(|| panic!("{k} missing")).origin.clone()
    };
    assert_eq!(origin("PROTON_LOG"), "launch-options");
    assert_eq!(origin("RUST_LOG"), "launch-options");
    assert_eq!(origin("SteamAppId"), "steam");
    assert_eq!(origin("HOME"), "inherited");
}

#[test]
fn without_launch_options_nothing_is_guessed() {
    let input = load(BEAMNG);
    let (vars, _) = stlx::engine::env::collect(&input, None);
    let origin = |k: &str| {
        vars.iter().find(|v| v.key == k).unwrap().origin.clone()
    };
    // Steam's own variables are still identifiable by name…
    assert_eq!(origin("SteamAppId"), "steam");
    // …but everything else is unknown rather than assumed inherited.
    assert_eq!(origin("PROTON_LOG"), "unknown");
    assert_eq!(origin("HOME"), "unknown");
}

// ------------------------------------------------------------------ vulkan

#[test]
fn vulkan_enumerates_icds_from_the_fixture_tree() {
    let (vk, _) = stlx::engine::vulkan::inspect(&load(HADES));
    // The path AND what the driver is: a list of filenames is a list somebody
    // has to already know how to read, and `radeon_icd.json` says nothing
    // about being Mesa's open one.
    let radeon = vk
        .available_icds
        .iter()
        .find(|p| p.contains("radeon_icd.json"))
        .unwrap_or_else(|| panic!("{:?}", vk.available_icds));
    assert!(radeon.contains("RADV"), "{radeon}");
    assert!(radeon.contains("open source"), "{radeon}");
    // Nothing selects an ICD in this launch.
    assert_eq!(vk.selected, None);
    assert_eq!(vk.selected_via, None);
}

#[test]
fn vulkan_reports_which_variable_made_the_selection() {
    let mut input = load(HADES);
    input.env.insert("VK_DRIVER_FILES".into(), "/usr/share/vulkan/icd.d/radeon_icd.json".into());
    let (vk, _) = stlx::engine::vulkan::inspect(&input);
    assert_eq!(vk.selected_via.as_deref(), Some("VK_DRIVER_FILES"));
}

// -------------------------------------------------------------------- logs

#[test]
fn logs_report_where_proton_output_will_land() {
    let (logs, _) = stlx::engine::logs::locate(&load(BEAMNG), 284_160);
    let proton = logs.iter().find(|l| l.what == "proton").unwrap();
    assert!(proton.enabled, "PROTON_LOG=1 is set via launch options");
    assert!(proton.path.ends_with("steam-284160.log"));
}

#[test]
fn a_disabled_log_is_listed_rather_than_omitted() {
    // The report should be able to say "off", not stay silent.
    let (logs, _) = stlx::engine::logs::locate(&load(HADES), 1_145_360);
    let proton = logs.iter().find(|l| l.what == "proton").unwrap();
    assert!(!proton.enabled);
}

// ---------------------------------------------------------------- commands

#[test]
fn commands_keep_the_original_verbatim() {
    let input = load(HADES);
    let (cmds, _) = stlx::engine::commands::derive(&input);
    assert_eq!(cmds.original, input.command);
}

#[test]
fn a_plain_steam_chain_reconstructs_faithfully() {
    // Verified 2026-08-09: re-entering the SLR container and running an
    // arbitrary command in the prefix works, with the environment replayed
    // verbatim. Nothing here is approximate any more.
    let (cmds, errs) = stlx::engine::commands::derive(&load(HADES));
    assert!(cmds.straight_proton.is_some());
    assert!(!cmds.approximate);
    assert!(!errs.iter().any(|e| e.stage == "commands"), "{errs:?}");
}

#[test]
fn a_wrapped_chain_cannot_be_reconstructed() {
    // Rerunning STL just reruns STL, which then picks its own Windows layer.
    // That is a different thing, not an approximation of this launch.
    let (cmds, errs) = stlx::engine::commands::derive(&load(STL));
    assert!(cmds.approximate);
    assert!(errs.iter().any(|e| e.message.contains("selects its own")), "{errs:?}");
}

#[test]
fn shell_into_prefix_does_not_depend_on_the_spike() {
    // It needs only STEAM_COMPAT_DATA_PATH, so it is emitted unconditionally.
    let (cmds, _) = stlx::engine::commands::derive(&load(HADES));
    let shell = cmds.shell_into_prefix.expect("prefix path is known");
    assert!(shell.contains("1145360"));
}

// ------------------------------------------------------------------ prefix

#[test]
fn prefix_is_reported_for_a_proton_game() {
    let (prefix, _) = stlx::engine::prefix::resolve(&load(BEAMNG), &[]);
    let p = prefix.expect("BeamNG has a prefix");
    assert!(p.exists);
    assert!(p.pfx_path.ends_with("/pfx"));
}

#[test]
fn a_compatdata_directory_does_not_imply_a_wine_prefix() {
    // Steam sets STEAM_COMPAT_DATA_PATH for native launches too, and creates an
    // EMPTY compatdata directory. Reporting a prefix here would be a lie.
    let (prefix, _) = stlx::engine::prefix::resolve(&load(NATIVE), &[]);
    let p = prefix.expect("the variable is set, so the section exists");
    assert!(!p.exists, "no pfx inside compatdata for a native game");
    assert_eq!(p.made_by, None);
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
