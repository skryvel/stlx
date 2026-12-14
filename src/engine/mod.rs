pub mod apply;
pub mod audio;
pub mod chain;
pub mod commands;
pub mod compat_tools;
pub mod container;
pub mod dxvk;
pub mod output;
pub mod power;
pub mod env;
pub mod filesystems;
pub mod gamepad;
pub mod gate;
pub mod gpu;
pub mod helpers;
pub mod identity;
pub mod input;
pub mod cpu_topology;
pub mod hide_devices;
pub mod input_devices;
pub mod kernel;
pub mod launchopts;
pub mod logs;
pub mod overlay;
pub mod prefix;
pub mod prefix_details;
pub mod redact;
pub mod running;
pub mod registry;
pub mod runtime;
pub mod vr;
pub mod vulkan;

use crate::snapshot::Snapshot;
use input::LaunchInput;

/// Resolve the whole launch context.
///
/// Orchestration only — no parsing lives here. Every stage returns its errors
/// rather than raising them, and this function **never returns a Result**: a
/// stage that fails contributes an `EngineError` and the snapshot is still
/// produced (spec §9).
pub fn build_snapshot(input: &LaunchInput) -> Snapshot {
    // Test-only hook, deliberately inside the ENGINE rather than `main`, so
    // the fail-open test proves the engine's panic path is survivable.
    if input.env.contains_key("STLX_PANIC_FOR_TEST")
        || std::env::var_os("STLX_PANIC_FOR_TEST").is_some()
    {
        panic!("STLX_PANIC_FOR_TEST is set");
    }

    let (identity, identity_errors) = identity::resolve(input);
    let mut snap = Snapshot::empty(identity.appid);
    snap.key = identity.key;
    snap.game_name = identity.game_name;
    snap.is_shortcut = identity.is_shortcut;
    snap.recorded_at_unix = identity.recorded_at_unix;
    snap.argv_lossy = input.command_lossy;
    snap.errors.extend(identity_errors);

    let (chain, errs) = chain::decompose(input);
    snap.chain = chain;
    snap.errors.extend(errs);

    let (runtime, errs) = runtime::detect(input);
    snap.runtime = runtime;
    snap.errors.extend(errs);

    let (prefix, errs) = prefix::resolve(input, &snap.chain);
    snap.prefix = prefix;
    snap.errors.extend(errs);

    let (filesystems, errs) = filesystems::detect(input);
    snap.filesystems = filesystems;
    snap.errors.extend(errs);

    // The launch-options string is the ONE cross-stage value not carried by
    // the snapshot: it can itself contain a secret, and redaction has not run
    // yet, so storing it would leak into the file built to be shareable.
    let (launch_options, errs) = launchopts::read(input, snap.appid);
    snap.errors.extend(errs);

    let (env_vars, errs) = env::collect(input, launch_options.as_deref());
    snap.env = env_vars;
    snap.errors.extend(errs);

    snap.input_devices = input_devices::detect(input);

    let (kernel, errs) = kernel::inspect(input);
    snap.kernel = kernel;
    snap.errors.extend(errs);

    // After the chain: the Mesa workaround check needs the game's executable.
    let (cards, workarounds, errs) = gpu::inspect(input, &snap.chain);
    snap.graphics = crate::snapshot::Graphics { cards, mesa_workarounds: workarounds };
    snap.errors.extend(errs);

    snap.vr = vr::inspect(input);
    // After the chain and the identity: WirePlumber remembers where a game's
    // sound went by the name the game gives, which is one of those two.
    snap.audio = audio::inspect(input, &snap.chain, snap.game_name.as_deref());
    // After the chain: the per-game config file is named for the executable.
    snap.overlay = overlay::inspect(input, &snap.chain);
    snap.container = container::inspect(input, &snap.chain);
    // After the runtime: a native game has no DXVK, and the Windows layer is
    // what says so.
    snap.dxvk = dxvk::inspect(input, &snap.runtime);
    // After the cards and the filesystems: it reports on what those two found
    // rather than scanning for hardware a second time.
    snap.power = power::inspect(input, &snap.graphics, &snap.filesystems);

    let (vulkan, errs) = vulkan::inspect(input);
    snap.vulkan = vulkan;
    snap.errors.extend(errs);

    let (logs, errs) = logs::locate(input, snap.appid);
    snap.logs = logs;
    snap.errors.extend(errs);

    let (commands, errs) = commands::derive(input);
    snap.commands = commands;
    snap.errors.extend(errs);

    // LAST: commands must exist before their strings can be scrubbed.
    if input.redact {
        redact::apply(&mut snap);
    }

    snap
}
