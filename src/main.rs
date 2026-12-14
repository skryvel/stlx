//! stlx — see what a Steam launch is actually about to do.
//!
//! THE CARDINAL RULE (spec §9): any failure still `exec`s the game. This
//! program sits inside `%command%`, so anything that can stop a game starting
//! gets uninstalled the first time it misbehaves.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

fn main() {
    // First, before anything opens a window: Steam launched us, so it has
    // injected its overlay into US. See `NO_OVERLAY`.
    keep_the_overlay_off_our_window();

    // args_os, never args: the String variant PANICS on non-UTF-8, and that
    // would abort the launch before catch_unwind is even reachable.
    let argv: Vec<OsString> = std::env::args_os().collect();

    let parsed = match stlx::cli::parse(&argv) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("stlx: {e}");
            usage();
            std::process::exit(2);
        }
    };

    match parsed.mode.as_str() {
        "snap" => snap(parsed, false),
        "inspect" => snap(parsed, true),
        "last" => last(parsed),
        "diff" => diff(parsed),
        "prefix" => prefix(parsed),
        "tools" => tools(),
        "games" => games(),
        "bundle" => bundle(parsed),
        "controller" => controller(parsed),
        // Asked for, so it goes to stdout and exits cleanly — a usage message
        // on stderr with a failure code is for a mistake, not a question.
        "help" => {
            usage_to(&mut std::io::stdout());
            std::process::exit(0);
        }
        "version" => {
            println!("stlx {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        other => {
            eprintln!("stlx: unknown mode '{other}'");
            usage();
            std::process::exit(2);
        }
    }
}

/// Everything config decides about a launch, computed from scratch.
///
/// A function rather than inline code because it has to be runnable **twice**:
/// once to show, and again after an edit. Spec §3's pipeline order —
/// `show → edit → snapshot → write → exec` — is unimplementable otherwise,
/// because settings changed in the window would land after the snapshot that
/// claims to describe the launch.
///
/// Recomputing from the original command is what makes it safe to run twice.
/// Re-applying to an already-applied input would stack wrappers and swap a
/// Proton that had already been swapped.
fn resolve_launch(
    command: &[OsString],
    redact: bool,
    cfg: &stlx::config::Config,
    key: &str,
    tools: &[stlx::engine::compat_tools::CompatTool],
    extra_errors: &[stlx::snapshot::EngineError],
) -> (
    stlx::engine::input::LaunchInput,
    stlx::snapshot::Snapshot,
    Vec<(String, String)>,
    stlx::config::ResolvedSettings,
) {
    let mut input =
        stlx::engine::input::LaunchInput::from_process(command.to_vec(), redact);

    let settings = cfg.resolve(key);
    let applied = stlx::engine::apply::apply(&mut input, &settings, tools);

    // The environment the game will actually inherit. `apply` only writes into
    // the engine's view; handing these to exec is what makes them real.
    let env_for_exec: Vec<(String, String)> = applied
        .env_from_config
        .iter()
        .map(|(k, v, _)| (k.clone(), v.clone()))
        .chain(applied.env_extended.iter().cloned())
        .collect();

    let mut snap = stlx::engine::build_snapshot(&input);

    // Record what config did, so the snapshot does not present configured
    // values as though Steam had supplied them.
    snap.applied = applied.changes;
    for (key, _value, origin) in &applied.env_from_config {
        if let Some(v) = snap.env.iter_mut().find(|v| &v.key == key) {
            v.origin = (*origin).to_string();
        }
    }
    snap.errors.extend(applied.errors);
    snap.errors.extend(extra_errors.iter().map(|e| {
        stlx::snapshot::EngineError::new(&e.stage, e.message.clone())
    }));

    (input, snap, env_for_exec, settings)
}

// The recompute after an edit is the only thing that reassigns these, and it
// only exists when there is a window to edit in.
#[cfg_attr(not(feature = "gui"), allow(unused_mut))]
/// Move stlx to just behind Steam's reaper, and re-exec the launch.
///
/// **Why.** Steam's Stop button does not kill "whatever I started" — it kills
/// the process group Valve's `reaper` creates for the game. Running from
/// `%command%` puts stlx *before* the reaper, so while the inspector is open
/// the reaper does not exist, there is no group, and Stop acts on nothing.
/// Measured: stlx sits in Steam's own session id, and a Stop leaves it alive.
///
/// Behind the reaper, the reaper is our parent and kills us on Stop, using
/// Valve's existing machinery rather than anything we invent.
///
/// **The cardinal rule governs this.** A rewrite that goes wrong stops a game
/// from launching, so the shape must be recognised exactly — the reaper, then
/// its `--` — and anything else is left completely alone. Lutris and non-Steam
/// launches have no reaper and take the untouched path.
fn relocate(command: &[OsString]) -> Option<Vec<OsString>> {
    // Already relocated: the head variable is present, and re-entering would
    // be an exec loop with a game at the end of it.
    if std::env::var_os(stlx::engine::input::HEAD_VAR).is_some() {
        return None;
    }

    let reaper = command
        .iter()
        .position(|a| std::path::Path::new(a).file_name().is_some_and(|n| n == "reaper"))?;
    // The FIRST separator after the reaper, which is where its own arguments
    // end and the launch it supervises begins.
    let split = command[reaper..].iter().position(|a| a == "--")? + reaper + 1;
    if split >= command.len() {
        return None; // a reaper with nothing after it is not a launch
    }

    let me = std::env::current_exe().ok()?;

    // EVERYTHING before the split goes in front, including anything the launch
    // options put there — `stlx ~/bin/logi-launch %command%`.
    //
    // **That means such a wrapper runs before the window opens, and stays run
    // after a Cancel.** A worse arrangement was tried and reverted: moving the
    // wrapper behind us, next to the game it wraps, which is what
    // `stlx A B %command%` reads like. It cost more than it bought.
    //
    // Valve's reaper is a CHILD SUBREAPER. Below it, every process a wrapper
    // leaves behind is adopted by the reaper and waited for, so one stray
    // background job keeps Steam's library entry green after the game exits
    // and outside anything Stop can reach. Above it, those same strays
    // reparent past the reaper and Steam's bookkeeping stays correct.
    // Measured with a real `PR_SET_CHILD_SUBREAPER` stand-in, a 1s game and a
    // wrapper leaking one 5s grandchild: below, the reaper exited after 5.00s;
    // above, after 1.00s.
    //
    // So the order here is not a preference, it is what keeps "is the game
    // running, and can it be stopped" answerable. A wrapper that runs early is
    // visible and diagnosable; a launch Steam cannot let go of is neither.
    let (head, tail) = command.split_at(split);

    // SAFETY-adjacent: this is the one place stlx writes its own environment,
    // and it is read back by `LaunchInput::from_process`, which removes it so
    // it never reaches the report.
    unsafe {
        std::env::set_var(
            stlx::engine::input::HEAD_VAR,
            head.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(&stlx::engine::input::HEAD_SEP.to_string()),
        );
    }

    let mut out: Vec<OsString> = head.to_vec();
    out.push(me.into_os_string());
    out.push(OsString::from("inspect"));
    out.extend(tail.iter().cloned());
    Some(out)
}

// These bindings are reassigned only when a window has handed an edited config
// back, so the engine-only build sees five `unused_mut` warnings for code that
// is correct in both. Scoped to the build that is missing the writer rather
// than blanket-allowed, so a genuinely redundant `mut` still gets caught in the
// build everyone compiles.
#[cfg_attr(not(feature = "gui"), allow(unused_mut))]
fn snap(parsed: stlx::cli::Parsed, show_window: bool) -> ! {
    if parsed.command.is_empty() {
        eprintln!("stlx: {} needs a command to run", parsed.mode);
        usage();
        std::process::exit(2);
    }

    let command = parsed.command.clone();

    // Only when a window will hold the launch open: the silent path execs
    // immediately, so there is nothing for Steam to fail to stop.
    if show_window
        && let Some(moved) = relocate(&command)
    {
        // If this exec fails we simply carry on where we are — a launch that
        // works with a stubborn window beats no launch at all.
        stlx::trace::command("moving behind the reaper", &moved);
        let err = std::process::Command::new(&moved[0]).args(&moved[1..]).exec();
        eprintln!("stlx: could not relocate behind the reaper ({err}); continuing here");
    }

    let mut cancelled = false;
    let mut watch = parsed.options.watch;
    // Asked for by the window: run what Steam gave us, with none of our own
    // settings, wrappers or gates.
    let mut original = false;
    // Whether a window answered the question. Once one has, nothing else gets
    // to turn watching back on behind the reader's back.
    let mut watched_by_choice = false;
    // Programs to start with the game and end when it ends. From config, so
    // it is remembered rather than asked for on every launch.
    // Program plus arguments, because a tool somebody defined may need them
    // and a list of bare paths silently dropped them.
    let mut with_game: Vec<Vec<String>> = Vec::new();
    // Everything the running window needs, gathered in one place because it
    // is all gathered at one moment: inside the guarded block below, where the
    // snapshot exists. Nothing outside that block may read the snapshot, and
    // the window opens long after it has gone out of scope.
    #[cfg(feature = "gui")]
    let mut watching = stlx::render::gui::Watching::default();
    // Config can prepend wrappers or swap the Proton, so the command that
    // finally execs is NOT the one we were given, and the environment the game
    // inherits is not this process's. Both have to come back out of the
    // closure or the snapshot describes a launch that never happened.
    let mut final_command: Option<Vec<OsString>> = None;
    let mut final_env: Vec<(String, String)> = Vec::new();
    // The CPUs the launch is kept on, from the same resolve as `final_env`.
    let mut final_cpus: Option<Vec<usize>> = None;

    // Everything before the exec is best-effort and cannot abort it.
    #[allow(unused_assignments)]
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // A first read, only to find config and the Steam root. Nothing is
        // applied to it; the real input is built inside `resolve_launch`.
        let probe = stlx::engine::input::LaunchInput::from_process(command.clone(), false);

        let cfg_path = stlx::config::path(&probe.env);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (mut cfg, load_outcome) = stlx::config::load(&cfg_path, now);
        let mut save = parsed.options.save;

        // The same key the snapshot will carry: config has to be resolved
        // before `apply`, which is before the snapshot exists.
        let key = stlx::engine::identity::game_key(&probe);

        // Errors that belong to this run rather than to the launch, so they
        // survive a recompute instead of being re-derived from nothing.
        let mut extra: Vec<stlx::snapshot::EngineError> = Vec::new();
        if let stlx::config::LoadOutcome::MovedAside { moved_to, error } = &load_outcome {
            // Loud, per the move-aside rule: stderr, the snapshot, and (in a
            // window) a banner.
            eprintln!(
                "stlx: config could not be parsed and was moved to {}: {error}",
                moved_to.display()
            );
            extra.push(stlx::snapshot::EngineError::new(
                "config",
                format!("unparseable config moved to {}: {error}", moved_to.display()),
            ));
        }
        for w in &parsed.warnings {
            extra.push(stlx::snapshot::EngineError::new("cli", w.clone()));
        }

        // Installed only where a window will hold the launch open. On the
        // silent path the default disposition (terminate) is already right,
        // and catching a signal there could leave a game starting after Steam
        // believed it had stopped it. See src/signals.rs.
        if show_window {
            stlx::signals::install();
        }

        // Enumerated only when something needs them: a configured Windows
        // layer, or a window that offers to change it. Otherwise this is a
        // handful of pointless directory reads in front of a waiting game.
        let tools = if cfg.resolve(&key).compat_tool.is_some() || show_window {
            let roots =
                stlx::engine::compat_tools::library_roots(&probe.env, &probe.steam_root);
            stlx::engine::compat_tools::list(&probe.steam_root, &roots).0
        } else {
            Vec::new()
        };

        let (mut input, mut snap, mut env_for_exec, mut settings) = resolve_launch(
            &command,
            parsed.options.redact,
            &cfg,
            &key,
            &tools,
            &extra,
        );
        final_command = Some(input.command_os.clone());
        final_env = env_for_exec.clone();
        final_cpus = settings.cpus.as_ref().and_then(|r| stlx::engine::cpu_topology::parse_list(&r.value));

        // Precondition gate (spec §11.3), before the window: if the game
        // cannot usefully start yet, holding it is the whole point, and the
        // gate exists for exactly the moments nobody is at the keyboard.
        //
        if show_window {
            // A failure to open a window — no display, no GL, running over
            // SSH — must not hold the game hostage. Report and fall through
            // to the exec (spec §9).
            #[cfg(feature = "gui")]
            match stlx::render::gui::show(
                // Cloned, not moved: the window consumes what it is given, and
                // the overwhelmingly common outcome is no edit at all — in
                // which case this snapshot is still the one to write.
                snap.clone(),
                stlx::render::gui::Mode::Inspect,
                Some(stlx::render::gui::Editing {
                    path: cfg_path,
                    config: cfg.clone(),
                    // From the ORIGINAL command, not the snapshot: the
                    // snapshot is built after `apply`, so reading it back
                    // would present our own swap as Steam's choice.
                    steam_choice: stlx::engine::compat_tools::in_command(
                        &tools,
                        &probe.command,
                    )
                    .cloned(),
                    tools: tools.clone(),
                    // The same function the launch itself is resolved by, so
                    // an edit made in the window cannot show one thing and
                    // start another. Everything it needs is cloned in: the
                    // window outlives none of it, but a boxed closure has to
                    // own what it reads.
                    resolve: {
                        let redact = parsed.options.redact;
                        let (command, key, tools, extra) =
                            (command.clone(), key.clone(), tools.clone(), extra.clone());
                        Some(Box::new(move |cfg: &stlx::config::Config| {
                            resolve_launch(&command, redact, cfg, &key, &tools, &extra).1
                        }))
                    },
                }),
                save,
                Some(stlx::uistate::path(&input.state_root)),
                probe,
            ) {
                Ok(decision) => {
                    cancelled = decision.outcome == stlx::render::gui::Outcome::Cancel;
                    // **The launch Steam asked for, and nothing of ours.**
                    //
                    // Everything below this point either applies settings or
                    // waits on a gate, and both are stlx's contribution — so
                    // the honest way to run without them is to stop here and
                    // exec what we were handed, in the environment we were
                    // handed it in. The snapshot still gets written: what it
                    // describes is the resolved launch, and a comparison is
                    // worth nothing if only one side is recorded.
                    if decision.outcome == stlx::render::gui::Outcome::Original {
                        original = true;
                    }
                    // Asked for by the window rather than only by a flag, so
                    // the feature is reachable by somebody who has never read
                    // `--help`.
                    //
                    // **The window's answer is final.** It used to be one of
                    // several things that could turn watching ON, so a launch
                    // with a tool queued watched whichever button was pressed
                    // — and the two buttons became one behaviour with two
                    // names. There are three answers on that window and each
                    // means what it says: run and go, run and stay, run
                    // without any of this.
                    watched_by_choice = true;
                    watch = decision.outcome == stlx::render::gui::Outcome::Watch;
                    save = decision.save;

                    // The whole reason the window hands config back: an edit
                    // made in front of a waiting game applies to THAT game,
                    // not to the next one (spec §3).
                    if let Some(edited) = decision.edited {
                        cfg = edited;
                        (input, snap, env_for_exec, settings) = resolve_launch(
                            &command,
                            parsed.options.redact,
                            &cfg,
                            &key,
                            &tools,
                            &extra,
                        );
                        final_command = Some(input.command_os.clone());
                        final_env = env_for_exec;
                        final_cpus = settings
                            .cpus
                            .as_ref()
                            .and_then(|r| stlx::engine::cpu_topology::parse_list(&r.value));
                    }
                }
                Err(e) => eprintln!("stlx: could not open the inspector, continuing: {e}"),
            }
            #[cfg(not(feature = "gui"))]
            eprintln!("stlx: this build has no gui; snapshot written, continuing");
        }

        if cancelled {
            return;
        }

        // Asked to run what Steam asked for. Everything below is stlx's own
        // contribution — the gates, the tools kept open, the units started —
        // so the honest way to run without it is to stop adding here. The
        // snapshot is still written by the block above: a comparison is worth
        // nothing if only one of the two sides is recorded.
        if original {
            return;
        }

        // AFTER the window, which is where the decision is made.
        //
        // It ran before, and that was wrong three ways. The report is what
        // says whether a VR runtime is active and why it is not, so being made
        // to wait for one before being allowed to look at the answer is
        // backwards. Cancelling meant having already waited out the deadline
        // for a launch that was never going to happen. And worst: `wait for
        // VR` is a SETTING, so the switch that turns the waiting off sat
        // behind the waiting — the same trap as needing to know about a flag
        // to reach the button that explains the flag.
        //
        // Fail-open is structural here. The gate needs a window to be visible
        // and skippable as §11.3 demands, so a window that cannot open means
        // no gate — the launch proceeds rather than being held invisibly.
        // Gates come from flags OR config; flags do not disable a configured
        // gate, they add to it.
        let mut conditions = Vec::new();
        let mut deadline = settings.gate_timeout_secs.as_ref().map(|r| r.value).unwrap_or(0);
        if parsed.options.wait_vr.is_some()
            || settings.wait_for_vr.as_ref().is_some_and(|r| r.value)
        {
            conditions.push(stlx::engine::gate::Condition::Vr);
        }
        if let Some(secs) = parsed.options.wait_vr {
            deadline = deadline.max(secs);
        }
        if let Some(want) = settings.wait_for_input.as_ref() {
            let name = (!want.value.is_empty()).then(|| want.value.clone());
            conditions.push(stlx::engine::gate::Condition::Input(name));
        }
        if let Some((secs, ref name)) = parsed.options.wait_input {
            conditions.push(stlx::engine::gate::Condition::Input(name.clone()));
            deadline = deadline.max(secs);
        }
        if let Some(want) = settings.wait_for_module.as_ref().filter(|r| !r.value.is_empty()) {
            conditions.push(stlx::engine::gate::Condition::Module(want.value.clone()));
        }
        if let Some((secs, ref name)) = parsed.options.wait_module {
            conditions.push(stlx::engine::gate::Condition::Module(name.clone()));
            deadline = deadline.max(secs);
        }
        if !conditions.is_empty() && deadline == 0 {
            deadline = stlx::cli::DEFAULT_WAIT_VR_SECS;
        }
        if !conditions.is_empty() {
            // **What was already yours, before stlx touches anything.**
            //
            // The whole of "stop it afterwards" is this comparison: active
            // before, active after, and only the difference is ours to stop.
            // A list of units to stop would be a list that eventually kills a
            // runtime somebody had up for their own reasons because a game
            // happened to end, which is the rudest thing this tool could do.
            //
            // Over every unit stlx knows how to start, not just the configured
            // ones, so the gate's own button is covered by the same rule.
            #[cfg(feature = "gui")]
            let before: Vec<&str> = stlx::engine::gate::known_units()
                .into_iter()
                .filter(|u| stlx::engine::gate::is_active(u))
                .collect();
            // Start what was asked for BEFORE waiting for it, and only if the
            // wait would actually happen. Forgetting to start the runtime is
            // the commonest VR failure there is, and a gate waiting for
            // something nobody is going to start is a gate that only ever
            // times out.
            //
            // Never fatal: a unit that refuses to start is a reason to go on
            // waiting and let the deadline expire into a launch (§11.3), not a
            // reason to stop one.
            if stlx::engine::gate::first_unmet(&conditions, &input).is_some()
                && let Some(units) = settings.start_for_gate.as_ref()
            {
                for unit in &units.value {
                    // Units only. A module needs a password, and asking for
                    // one before a window has even opened — with nothing on
                    // screen saying why — is the wrong shape entirely; that
                    // one is a button, and a line for `modules-load.d`.
                    let remedy = stlx::engine::gate::Remedy {
                        name: unit.clone(),
                        how: stlx::engine::gate::How::Unit(unit.clone()),
                    };
                    let (ok, message) = stlx::engine::gate::start(&remedy);
                    if !ok {
                        eprintln!("stlx: {message}");
                    }
                }
            }
            // A gate holds the launch for minutes, which is the longest stlx
            // is ever unstoppable through Steam. It needs the handlers too.
            stlx::signals::install();
            let settle = settings
                .gate_settle_secs
                .as_ref()
                .map(|r| r.value)
                .unwrap_or(stlx::cli::DEFAULT_GATE_SETTLE_SECS);
            run_gate(&input, conditions, deadline, settle, &mut cancelled);
            if cancelled {
                return;
            }

            #[cfg(feature = "gui")]
            if settings.stop_after_gate.as_ref().is_some_and(|r| r.value) {
                watching.stop_after = stlx::engine::gate::known_units()
                    .into_iter()
                    .filter(|u| !before.contains(u) && stlx::engine::gate::is_active(u))
                    .map(str::to_string)
                    .collect();
                // Something to close afterwards means the game has to be
                // watched, or there is nothing alive to do the closing — the
                // same reasoning as a tool opened with the game.
                watch = watch || (!watched_by_choice && !watching.stop_after.is_empty());
            }
        }

        // LAST, so it describes the launch after every edit (spec §3) — and
        // only if it is wanted at all. `save` starts from the flag and the
        // window may clear it; nothing has been written up to this point, so
        // "do not save" really means nothing was ever on disk.
        if !save {
            return;
        }
        // Only when the service was actually asked for: without it nothing is
        // listening, and a button that fails every time it is pressed is
        // worse than one that is not there.
        // Read after any edit the window made, so ticking a tool applies to
        // the launch that is about to happen rather than the next one.
        with_game = settings
            .with_game
            .as_ref()
            .map(|r| r.value.clone())
            .unwrap_or_default()
            .into_iter()
            // The arguments live with the tool that declared them, and
            // `with_game` stores the path because that is what gets started.
            // Rejoining them here is the one place that knows both.
            .map(|program| {
                let args = settings
                    .tools
                    .iter()
                    .find(|t| t.run == program)
                    .map(|t| t.args.clone())
                    .unwrap_or_default();
                std::iter::once(program).chain(args).collect()
            })
            .collect();
        // Something that must be closed with the game means the game is
        // watched, whichever button ended the window.
        watch = watch || (!watched_by_choice && !with_game.is_empty());

        #[cfg(feature = "gui")]
        {
            watching.key = snap.key.clone();
            watching.logs = snap.logs.clone();
            watching.name = snap.game_name.clone().unwrap_or_default();
            watching.light =
                stlx::uistate::load(&stlx::uistate::path(&input.state_root)).light;
            watching.prefix = snap
                .prefix
                .as_ref()
                .filter(|p| p.exists)
                .map(|p| p.pfx_path.clone());

            if snap
                .container
                .iter()
                .any(|f| f.what == "launcher service" && !f.detail.starts_with("off"))
            {
                watching.inside = snap
                    .container
                    .iter()
                    .find(|f| f.what == "launch client")
                    .map(|f| stlx::render::gui::Inside {
                        client: f.detail.clone(),
                        appid: snap.appid,
                        proton: snap
                            .chain
                            .iter()
                            .find(|l| l.role == "proton")
                            .map(|l| l.path.clone()),
                    });
            }
        }

        if let Err(e) = stlx::store::write(&input.state_root, &snap, parsed.options.keep) {
            // Nowhere else for this to go: there is no log file by design, and
            // a dialog would be worse than useless in a launch path. Steam
            // captures stderr, so this is discoverable without inventing a
            // logging subsystem.
            eprintln!("stlx: could not write snapshot: {e}");
        }
    }));

    // Steam asked for a stop while a window held the launch. Reported onward
    // as the signal it was, so the supervisor sees what it is waiting for
    // rather than an invented exit status that would look like a crash.
    if let Some(sig) = stlx::signals::received() {
        eprintln!("stlx: stopped by signal {sig}; the game was not started");
        stlx::signals::die(sig);
    }

    // The one sanctioned way this program stops a launch: the user said so.
    // Spec §9 constrains failures, not instructions — and note the asymmetry,
    // that only an explicit click gets here. A panic, a dead event loop or a
    // closed window all fall through to the exec.
    if cancelled {
        eprintln!("stlx: cancelled; the game was not started");
        std::process::exit(0);
    }

    // **What Steam handed us, in the environment it handed us.**
    //
    // `final_command` is the command after our wrappers and any swapped compat
    // tool; `final_env` carries our variables. Asked for the original, neither
    // applies — and `exec` with this process's own environment is exactly what
    // would have happened had stlx not been in the launch options at all.
    if original {
        eprintln!("stlx: running the launch as Steam asked for it, with nothing applied");
        exec("running as Steam asked, nothing applied", &parsed.command, &[]);
    }

    // **Pinned here, after "run original" has gone its own way** and before
    // either way the launch starts, so both inherit it: this thread's mask is
    // what `exec` and `spawn` hand down. A failure is reported and ignored —
    // a game on every CPU is a game that started (spec §9).
    if let Some(cpus) = &final_cpus {
        match stlx::engine::cpu_topology::pin_this_thread(cpus) {
            Ok(()) => eprintln!(
                "stlx: keeping the game on CPUs {}",
                stlx::engine::cpu_topology::format_list(cpus)
            ),
            Err(e) => eprintln!("stlx: could not keep the game on its CPUs ({e}); it runs on all of them"),
        }
    }

    let command = final_command.as_deref().unwrap_or(&parsed.command);

    // Asked for, or the game replaces us. `exec` is the default because it
    // has no failure modes of its own: the game's exit status IS ours, and
    // there is no stlx left to misbehave.
    if watch {
        #[cfg(feature = "gui")]
        supervise(command, &final_env, &with_game, watching);
        #[cfg(not(feature = "gui"))]
        supervise(command, &final_env, &with_game);
    }

    // The wrapped command when config supplied wrappers, the original
    // otherwise — and the original if anything above panicked, since the
    // cardinal rule outranks applying settings.
    exec("launching", command, &final_env)
}

/// Hold the launch until every requested condition is met. Never fatal.
#[allow(unused_variables)]
fn run_gate(
    input: &stlx::engine::input::LaunchInput,
    conditions: Vec<stlx::engine::gate::Condition>,
    secs: u64,
    settle: u64,
    cancelled: &mut bool,
) {
    let Some(unmet) = stlx::engine::gate::first_unmet(&conditions, input) else {
        return; // nothing to wait for
    };

    #[cfg(feature = "gui")]
    {
        use stlx::render::gui::WaitOutcome;
        let waited = stlx::render::gui::wait_for(
            input,
            conditions,
            std::time::Duration::from_secs(secs),
            std::time::Duration::from_secs(settle),
        );
        match waited {
            // Both the Cancel button and closing the window, which now mean
            // the same thing — see `wait_for`.
            Ok(WaitOutcome::Cancel) => {
                *cancelled = true;
                eprintln!("stlx: cancelled at the gate; the game was not started");
            }
            Ok(WaitOutcome::TimedOut) => {
                eprintln!("stlx: {} after {secs}s; launching anyway", unmet.describe());
            }
            Ok(_) => {}
            Err(e) => eprintln!("stlx: could not show the gate, launching: {e}"),
        }
    }

    #[cfg(not(feature = "gui"))]
    eprintln!("stlx: {}, and this build has no window to wait in; launching", unmet.describe());
}

fn last(parsed: stlx::cli::Parsed) -> ! {
    // Any key, not just an appid: a Lutris game is filed under its name.
    let Some(key) = parsed.command.first().map(|a| a.to_string_lossy().into_owned())
    else {
        eprintln!("stlx: last needs a game key (an appid, or what `stlx games` lists)");
        usage();
        std::process::exit(2);
    };

    let json = parsed.command.iter().any(|a| a == "--json");
    let gui = parsed.command.iter().any(|a| a == "--gui");
    let anonymous = parsed.command.iter().any(|a| a == "--anonymous");

    match stlx::store::load_latest(&read_roots(), &key) {
        Some(snap) => {
            // Render-time only. The stored file stays locally truthful; what
            // changes is the copy on its way to a bug report.
            let snap = if anonymous {
                stlx::anon::Scrubber::from_snapshot(&snap).snapshot(&snap)
            } else {
                snap
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&snap).unwrap_or_default());
            } else if gui {
                // The clipboard-safe route (spec §10.5): nothing is waiting on
                // this process, so it can hold the selection for as long as
                // the window is open.
                #[cfg(feature = "gui")]
                if let Err(e) =
                    stlx::render::gui::show(
                        snap,
                        stlx::render::gui::Mode::Review,
                        editing(),
                        // Nothing is written in review; the snapshot being
                        // looked at is already on disk.
                        false,
                        read_roots().first().map(|r| stlx::uistate::path(r)),
                        stlx::engine::input::LaunchInput::from_process(Vec::new(), true),
                    )
                {
                    eprintln!("stlx: could not open the inspector: {e}");
                    std::process::exit(1);
                }
                #[cfg(not(feature = "gui"))]
                {
                    eprintln!("stlx: this build has no gui; showing the text report");
                    print!("{}", stlx::render::text::render(&snap));
                }
            } else {
                print!("{}", stlx::render::text::render(&snap));
            }
            std::process::exit(0);
        }
        // Told apart, because the advice differs and one of the two answers
        // would be a lie: a game whose snapshots are all from an older stlx
        // HAS launched, and saying otherwise sends someone to check their
        // launch options for a problem that is not there.
        None if stlx::store::has_unreadable(&read_roots(), &key) => {
            eprintln!(
                "stlx: {key} has snapshots, but they were written by an older stlx.\n\
                 They are not migrated — a stale observation is replaced by taking\n\
                 another one. Start the game once and it will be filed again.\n"
            );
            std::process::exit(1);
        }
        None => {
            eprintln!(
                "stlx: nothing filed under {key} — it has never launched under stlx.\n\
                 Add this to its Steam launch options and start it once:\n\
                 \n    stlx snap %command%\n"
            );
            std::process::exit(1);
        }
    }
}

/// Config for a window opened outside a launch.
///
/// Loading it here means `stlx last <appid> --gui` can edit settings with no
/// game waiting, which is the calmer place to do it. An unparseable file is
/// moved aside exactly as it is on the launch path — the same rule, not a
/// second one.
#[cfg(feature = "gui")]
fn editing() -> Option<stlx::render::gui::Editing> {
    let env: std::collections::BTreeMap<String, String> = std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect();
    let path = stlx::config::path(&env);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let (config, outcome) = stlx::config::load(&path, now);
    if let stlx::config::LoadOutcome::MovedAside { moved_to, error } = &outcome {
        eprintln!(
            "stlx: config could not be parsed and was moved to {}: {error}",
            moved_to.display()
        );
    }
    // No launch in front of us, so nothing has chosen a Proton to preview.
    Some(stlx::render::gui::Editing {
        path,
        config,
        tools: installed_tools().0,
        steam_choice: None,
        // Nothing is waiting: this window is looking at a snapshot of a launch
        // that already happened, and the one thing it must not do is redraw it
        // as the machine is now.
        resolve: None,
    })
}

fn diff(parsed: stlx::cli::Parsed) -> ! {
    let args: Vec<String> =
        parsed.command.iter().map(|a| a.to_string_lossy().into_owned()).collect();

    let Some(key) = args.first().cloned() else {
        eprintln!("stlx: diff needs a game key");
        usage();
        std::process::exit(2);
    };

    let all = stlx::store::load_all(&read_roots(), &key);
    if all.len() < 2 {
        eprintln!(
            "stlx: {key} has {} snapshot(s); diff needs two.\n\
             Launch it again under stlx and there will be something to compare.",
            all.len()
        );
        std::process::exit(1);
    }

    // Explicit timestamps if given, otherwise the two newest (spec §6).
    let picked: Option<(&stlx::snapshot::Snapshot, &stlx::snapshot::Snapshot)> = match (
        args.get(1).and_then(|a| a.parse::<u64>().ok()),
        args.get(2).and_then(|a| a.parse::<u64>().ok()),
    ) {
        (Some(a), Some(b)) => {
            let find = |t: u64| all.iter().find(|s| s.recorded_at_unix == t);
            match (find(a), find(b)) {
                (Some(x), Some(y)) => Some((x, y)),
                _ => {
                    eprintln!("stlx: no snapshot with that timestamp; available:");
                    for s in &all {
                        eprintln!("  {}", s.recorded_at_unix);
                    }
                    std::process::exit(1);
                }
            }
        }
        _ => Some((&all[all.len() - 2], &all[all.len() - 1])),
    };

    let (old, new) = picked.expect("length checked above");
    print!("{}", stlx::render::diff::render(old, new));
    std::process::exit(0);
}

/// Tier 1 (spec §11): what is inside the prefix, read LIVE.
///
/// Deliberately not part of any snapshot: `snap` never leaves tier 0, and a
/// prefix's contents change independently of the launch a snapshot records.
fn prefix(parsed: stlx::cli::Parsed) -> ! {
    let Some(key) = parsed.command.first().map(|a| a.to_string_lossy().into_owned()) else {
        eprintln!("stlx: prefix needs a game key");
        usage();
        std::process::exit(2);
    };

    let Some(snap) = stlx::store::load_latest(&read_roots(), &key) else {
        eprintln!("stlx: nothing filed under {key}, so the prefix path is unknown");
        std::process::exit(1);
    };

    let Some(path) = stlx::engine::prefix_details::path_from_snapshot(&snap) else {
        eprintln!("stlx: {key} has no wine prefix (native game, or never created)");
        std::process::exit(1);
    };

    let d = stlx::engine::prefix_details::inspect(&path);
    print!("{}", stlx::render::text::render_prefix(&d));
    std::process::exit(0);
}

/// Tier 1 (spec §11): which compatibility tools are installed.
///
/// The library roots come from `STEAM_COMPAT_LIBRARY_PATHS` as recorded in
/// snapshots, not from `libraryfolders.vdf`. Steam hands that variable to
/// every launch, so a tool that has seen one launch already knows where the
/// libraries are — and §4.3's "do not re-derive what the launch tells you"
/// applies just as well to a question asked afterwards.
fn tools() -> ! {
    let (tools, errors) = installed_tools();
    print!("{}", stlx::render::text::render_tools(&tools));
    for e in &errors {
        eprintln!("stlx: [{}] {}", e.stage, e.message);
    }
    std::process::exit(if tools.is_empty() { 1 } else { 0 });
}

/// Show what a controller actually sends.
///
/// Exists because the window's controller support did nothing on a real wheel
/// and no amount of reasoning from a machine without one substitutes for
/// looking. Every event is printed with what it meant, or `-` if nothing.
fn controller(parsed: stlx::cli::Parsed) -> ! {
    let secs: u64 = parsed
        .command
        .first()
        .and_then(|a| a.to_string_lossy().parse().ok())
        .unwrap_or(15);

    let probe = stlx::engine::input::LaunchInput::from_process(Vec::new(), true);
    let mut reader = stlx::engine::gamepad::Reader::open(&probe);
    if reader.is_empty() {
        eprintln!(
            "stlx: no joystick-class device under /dev/input/by-id, or no permission \
             to read one.\nCheck that your user is in the `input` group."
        );
        std::process::exit(1);
    }

    println!("Watching for {secs}s. Press buttons and work the d-pad.\n");
    println!("  {:<10} {:>6} {:>7}  {:<10} DEVICE", "TYPE", "CODE", "VALUE", "MEANS");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut anything = false;
    while std::time::Instant::now() < deadline {
        for e in reader.watch() {
            anything = true;
            let kind = match e.kind {
                0x01 => "button",
                0x03 => "axis",
                other => return_kind(other),
            };
            println!(
                "  {:<10} {:>6} {:>7}  {:<10} {}",
                kind,
                format!("0x{:x}", e.code),
                e.value,
                e.nudge.map_or("-".to_string(), |n| format!("{n:?}").to_lowercase()),
                e.device
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    if !anything {
        println!("\n  Nothing arrived. The device is open but sending no events.");
    } else {
        println!(
            "\nAnything showing `-` is not wired up. Send this output and it can be."
        );
    }
    std::process::exit(0);
}

fn return_kind(kind: u16) -> &'static str {
    match kind {
        0x00 => "sync",
        0x15 => "force",
        _ => "other",
    }
}

/// What has been recorded, and under what key.
/// Everything someone needs to look at a crash, scrubbed, in one directory.
///
/// **The point is that it is one gesture, repeatable.** The logs a Proton
/// problem needs are scattered — Proton's beside the home directory, DXVK's
/// next to the executable, others wherever a tool decided — and the person
/// helping you asks for a different one each round. Collecting them by hand is
/// tedious once and infuriating on the third update to the same issue.
///
/// Scrubbed on the way out, and said out loud to be best effort: a snapshot's
/// rules are built from what stlx knows about this launch, and a game's log is
/// somebody else's file that can name things nothing here has ever seen.
fn bundle(parsed: stlx::cli::Parsed) -> ! {
    let Some(key) = parsed.command.first().map(|a| a.to_string_lossy().into_owned()) else {
        eprintln!("stlx: bundle needs a game key (an appid, or what `stlx games` lists)");
        usage();
        std::process::exit(2);
    };
    let roots = read_roots();
    let Some(snap) = stlx::store::load_latest(&roots, &key) else {
        if stlx::store::has_unreadable(&roots, &key) {
            eprintln!("stlx: {key} has snapshots, but they were written by an older stlx.");
        } else {
            eprintln!("stlx: nothing filed under {key} — start the game once under stlx first.");
        }
        std::process::exit(1);
    };

    let scrubber = stlx::anon::Scrubber::from_snapshot(&snap);
    let clean = scrubber.snapshot(&snap);
    let dir = roots[0]
        .join("stlx")
        .join("bundles")
        .join(format!("{key}-{}", snap.recorded_at_unix));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("stlx: could not make {}: {e}", dir.display());
        std::process::exit(1);
    }

    let mut wrote: Vec<String> = Vec::new();
    let write = |name: &str, body: String, wrote: &mut Vec<String>| {
        if std::fs::write(dir.join(name), body).is_ok() {
            wrote.push(name.to_string());
        }
    };
    write("report.txt", stlx::render::text::render(&clean), &mut wrote);
    write(
        "snapshot.json",
        serde_json::to_string_pretty(&clean).unwrap_or_default(),
        &mut wrote,
    );

    // The logs THIS launch names, rather than a hunt through the filesystem.
    // A target that is not an absolute path is a description of where output
    // went — `(stderr)` — and there is no file to copy.
    for log in &snap.logs {
        if !log.path.starts_with('/') {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&log.path) else {
            continue;
        };
        let name = format!("{}.log", log.what);
        write(&name, scrubber.text(&text), &mut wrote);
    }

    let _ = std::fs::write(
        dir.join("README.txt"),
        format!(
            "stlx bundle for {key}\n\n\
             Every file here has been scrubbed: home directory, username, library paths and \n\
             anything shaped like a network address are replaced. That is best effort, not a \n\
             guarantee — a game's log can name things stlx has never seen. Read it before \n\
             posting it.\n\n\
             Contents:\n{}\n",
            wrote.iter().map(|n| format!("  {n}")).collect::<Vec<_>>().join("\n")
        ),
    );

    println!("{}", dir.display());
    for name in &wrote {
        println!("  {name}");
    }
    println!("\nScrubbed, best effort. Read it before posting it.");
    std::process::exit(0);
}

fn games() -> ! {
    let roots = read_roots();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut all = stlx::store::load_every(&roots);
    // Most recently played first: the game you are here about is almost
    // always the one you just ran.
    all.sort_by_key(|s| std::cmp::Reverse(s.recorded_at_unix));

    let lines: Vec<stlx::render::text::GameLine> = all
        .iter()
        .map(|snap| stlx::render::text::GameLine {
            key: snap.key.clone(),
            name: snap.game_name.clone().unwrap_or_else(|| "(unknown game)".to_string()),
            exe: snap
                .chain
                .iter()
                .find(|l| l.role == "game")
                .map(|l| l.path.clone()),
            snapshots: stlx::store::load_all(&roots, &snap.key).len(),
            last_seen: stlx::render::ago(snap.recorded_at_unix, now),
        })
        .collect();

    print!("{}", stlx::render::text::render_games(&lines));
    std::process::exit(if lines.is_empty() { 1 } else { 0 });
}

/// Compat tools, for a command run outside a launch.
///
/// The library roots come from `STEAM_COMPAT_LIBRARY_PATHS` as recorded in
/// snapshots. Steam hands that variable to every launch, so a tool that has
/// seen one launch already knows where the libraries are — and §4.3's "do not
/// re-derive what the launch tells you" holds for a question asked afterwards.
fn installed_tools() -> (Vec<stlx::engine::compat_tools::CompatTool>, Vec<stlx::snapshot::EngineError>)
{
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    let steam_root = home.join(".local/share/Steam");

    let mut roots = vec![steam_root.clone()];
    for snap in stlx::store::load_every(&read_roots()) {
        let env = snap
            .env
            .iter()
            .map(|v| (v.key.clone(), v.value.clone()))
            .collect::<std::collections::BTreeMap<_, _>>();
        roots.extend(stlx::engine::compat_tools::library_roots(&env, &steam_root));
    }
    roots.sort();
    roots.dedup();

    stlx::engine::compat_tools::list(&steam_root, &roots)
}

/// Host state root first, then the Flatpak sandbox's — a `snap` running inside
/// Flatpak Steam writes where an ordinary terminal would never look (spec §8).
/// Order matters: an earlier root wins an identical timestamp.
fn read_roots() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    let host = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/state"));

    vec![host, stlx::store::flatpak_state_root(&home)]
}

/// Replaces this process, so the game's exit status reaches Steam directly.
///
/// `env` ADDS to the inherited environment rather than replacing it: Steam's
/// hundreds of variables are most of what makes a launch work, and `env_clear`
/// here would be the most spectacular possible violation of spec §9.
/// Replace this process with the game.
///
/// Takes the step name because it is the only place a launch ends, and a log
/// that says WHICH ending this was is the difference between "the wrapper ran"
/// and "the wrapper was skipped". Nothing else may `exec` the launch.
fn exec(step: &str, command: &[OsString], env: &[(String, String)]) -> ! {
    stlx::trace::command(step, command);
    let err = std::process::Command::new(&command[0])
        .args(&command[1..])
        .envs(env.iter().map(|(k, v)| (k, v)))
        // Ours, never the game's.
        .env_remove(NO_OVERLAY)
        .exec();
    // Only reachable if exec itself failed.
    eprintln!("stlx: exec failed: {err}");
    std::process::exit(127);
}

/// The variable that name says: do not draw the Steam overlay on this process.
///
/// **stlx is not the game, and Steam cannot tell.** It launched us, so it
/// injects `gameoverlayrenderer.so` into US, and the overlay's notification —
/// "press Shift+Tab" — lands in the bottom-right corner of whatever window
/// this process puts on screen. Which is the inspector, and which is where the
/// Run button is. Reported as a toast sitting on top of the button for the
/// first few seconds of every launch.
///
/// Read out of the shipped library rather than remembered: it is one of a
/// dozen `SteamOverlay*` names in `gameoverlayrenderer.so`, and it is the one
/// Steam sets for its own helper processes.
const NO_OVERLAY: &str = "SteamNoOverlayUIDrawing";

/// Keep the overlay off our own window, and off nothing else.
///
/// Set for this process only. Every path that starts the game removes it
/// again, because the overlay belongs to the game — taking Shift+Tab away
/// from somebody would be a far worse bug than the one being fixed.
fn keep_the_overlay_off_our_window() {
    // SAFETY: single-threaded here — this runs before any window, any reader
    // thread and any child. Setting an environment variable once, at the top
    // of a program, is the case this is safe for.
    unsafe { std::env::set_var(NO_OVERLAY, "1") };
}

/// Run the game as a child and stay alive beside it.
///
/// **The cardinal rule still governs.** A spawn that fails returns, and the
/// caller execs as it always would — the game starts either way, and the only
/// thing lost is the watching. Supervising is the thing that is optional.
///
/// Steam's Stop still works: the reaper this process sits behind kills the
/// group, and the child is in it.
///
/// The exit status is passed on deliberately. Steam reads it, and a game that
/// crashed must not look like a game that finished — which is the one way
/// supervising could quietly change what the rest of the system sees.
#[cfg(feature = "gui")]
fn supervise(
    command: &[OsString],
    env: &[(String, String)],
    with_game: &[Vec<String>],
    watching: stlx::render::gui::Watching,
) {
    // Started WITH the game, which is what the button says: these stay our
    // children on purpose, because we have to be able to end them.
    //
    // Started ONCE, outside the restart loop. A wheel panel belongs with the
    // session rather than with one run of the game, and closing and reopening
    // it on every restart is the sort of flicker that makes a feature annoying.
    let mut ours: Vec<std::process::Child> = Vec::new();
    for command in with_game {
        let Some((program, args)) = command.split_first() else { continue };
        stlx::trace::command("starting with the game", command);
        let mut helper = std::process::Command::new(program);
        helper.args(args);
        if let Some(prefix) = &watching.prefix {
            helper.env("WINEPREFIX", prefix);
        }
        match helper.spawn() {
            Ok(child) => ours.push(child),
            Err(e) => eprintln!("stlx: could not start {program}: {e}"),
        }
    }

    let mut code = 0;
    let mut first = true;
    loop {
        match run_once(command, env, &watching) {
            Some((outcome, got)) => {
                code = got;
                first = false;
                match outcome {
                    stlx::render::gui::Watched::Restart => {
                        eprintln!("stlx: restarting the game");
                    }
                    // **The whole launch again, from the top.**
                    //
                    // Not a second copy of the inspect flow: this process
                    // replaces itself with a fresh stlx running the very
                    // arguments Steam gave it, so the report, the config
                    // reload, the gates and the apply all happen exactly as
                    // they do on any launch. A setting changed in that window
                    // therefore applies to the run it was changed for, which
                    // is the entire point and is not true of `stlx last`.
                    //
                    // Same pid, so Steam still sees one process where it put
                    // one. What stlx started is stopped first, or the new
                    // launch inherits a machine this one was meant to clean.
                    stlx::render::gui::Watched::Configure => {
                        for unit in &watching.stop_after {
                            let (ok, message) = stlx::engine::gate::stop(unit);
                            if !ok {
                                eprintln!("stlx: {message}");
                            }
                        }
                        for helper in &mut ours {
                            // SAFETY: our own child's pid; a dead one is an
                            // ESRCH we ignore.
                            unsafe { libc::kill(helper.id() as i32, libc::SIGTERM) };
                            let _ = helper.wait();
                        }
                        relaunch();
                    }
                    _ => break,
                }
            }
            // The cardinal rule, and only on the FIRST attempt: a game that
            // never started must still start, so we fall through to `exec`.
            // A restart that fails is a different thing — the game has already
            // run, and exec'ing it a second time from here would be a surprise.
            None if first => return,
            None => break,
        }
    }

    // What stlx started for this launch, ended with it.
    //
    // Only the difference between "active before" and "active after", worked
    // out before anything was touched — so a runtime somebody already had up
    // is left exactly as it was found.
    for unit in &watching.stop_after {
        let (ok, message) = stlx::engine::gate::stop(unit);
        if !ok {
            eprintln!("stlx: {message}");
        }
    }

    // Asked for when they were queued, and the reason `--watch` had to exist
    // for that answer to be available at all. SIGTERM rather than SIGKILL:
    // these are ordinary programs with settings to write out.
    for helper in &mut ours {
        // SAFETY: our own child's pid. A dead one is an ESRCH we deliberately
        // ignore — the program having closed itself is fine.
        unsafe { libc::kill(helper.id() as i32, libc::SIGTERM) };
        let _ = helper.wait();
    }

    // A signal becomes 128 + N, which is what every shell reports and what
    // anything reading our status expects. The negative form is the window's,
    // for saying "killed by signal 15" in words.
    std::process::exit(if code < 0 { 128 - code } else { code });
}

/// Start this launch over, as if Steam had just asked for it.
///
/// `exec` rather than a spawn: the same pid keeps Steam's bookkeeping intact,
/// and there is no second stlx watching the first. On failure it simply
/// returns, and the caller carries on ending normally — the cardinal rule
/// applies to going round again as much as to going forward.
#[cfg(feature = "gui")]
fn relaunch() {
    use std::os::unix::process::CommandExt;

    let Ok(me) = std::env::current_exe() else { return };
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut whole: Vec<OsString> = vec![me.clone().into_os_string()];
    whole.extend(args.iter().cloned());
    stlx::trace::command("starting this launch again, from the report", &whole);
    let error = std::process::Command::new(me).args(args).exec();
    eprintln!("stlx: could not start again ({error}); ending instead");
}

/// One run of the game, from spawn to the window closing.
///
/// `None` when it could not be started at all. Split out of `supervise` so
/// that restarting is a loop rather than a second copy of everything —
/// the output threads, the tee and the draining all have to happen again, and
/// two copies of that is two places for the pipe-draining rule to be broken.
#[cfg(feature = "gui")]
fn run_once(
    command: &[OsString],
    env: &[(String, String)],
    watching: &stlx::render::gui::Watching,
) -> Option<(stlx::render::gui::Watched, i32)> {
    let started = std::time::Instant::now();
    // Piped, so the window can show what the game says — and TEED straight
    // back out below, because that output is Steam's console log and every
    // existing bug report tells people to look there.
    //
    // A pipe holds 64KB and a process nobody drains blocks on `write`, so the
    // reader threads below are not optional and are not conditional on
    // anybody looking. That is also the only reason this is safe to do here
    // and nowhere else: `exec` hands Steam's own descriptors to the game.
    let announced = stlx::trace::command("starting the game to watch it", command);
    let child = std::process::Command::new(&command[0])
        .args(&command[1..])
        .envs(env.iter().map(|(k, v)| (k, v)))
        // Ours, never the game's — see `NO_OVERLAY`.
        .env_remove(NO_OVERLAY)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();

    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("stlx: could not start the game to watch it ({e}); starting it normally");
            return None;
        }
    };

    // Two hundred lines is what a person scrolls; the count beside them says
    // how much went past. A fresh one per run: a restart is a new launch, and
    // reading the last one's crash under the new one's heading would be worse
    // than losing it.
    let tail = stlx::engine::output::Tail::new(200);
    // First line in the pane, before anything the game says: somebody watching
    // a launch is looking HERE, not at Steam's console log, and "what was
    // actually run" is the first question a wrong-looking launch raises.
    tail.note(announced);
    let (drained, wait_for_drain) = std::sync::mpsc::channel();
    let mut readers = 0;
    for (stream, is_err) in [
        (child.stdout.take().map(Box::new).map(|s| s as Box<dyn std::io::Read + Send>), false),
        (child.stderr.take().map(Box::new).map(|s| s as Box<dyn std::io::Read + Send>), true),
    ] {
        let Some(stream) = stream else { continue };
        let tail = std::sync::Arc::clone(&tail);
        let drained = drained.clone();
        readers += 1;
        std::thread::spawn(move || {
            if is_err {
                stlx::engine::output::tee(stream, true, &mut std::io::stderr(), &tail);
            } else {
                stlx::engine::output::tee(stream, false, &mut std::io::stdout(), &tail);
            }
            let _ = drained.send(());
        });
    }

    let (outcome, collected) =
        stlx::render::gui::watch(&mut child, started, watching, &tail);
    use stlx::render::gui::Watched;
    if outcome == Watched::Restart {
        // Asked for, so it is an instruction rather than a failure. The game
        // gets a chance to save: SIGTERM, and the wait below is what actually
        // ends this run.
        //
        // `Stop` used to be here too, and is not any more: stopping the game
        // is now something the window does to the child and stays open for,
        // rather than an answer it hands back on the way out.
        // SAFETY: our own child's pid, from a live Child.
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    }

    // The window reaps when it sees the game end, so this often finds nothing
    // left to wait for — which is why `collected` comes first.
    //
    // **A signalled process has no exit code, and `unwrap_or(0)` said it
    // finished.** `ExitStatus::code()` is `None` for anything killed, so a
    // game that segfaulted or was SIGKILLed reported success to Steam — the
    // one way supervising could quietly change what the rest of the system
    // sees, which is the thing this function's own doc comment promises not to
    // do. Older than today's changes and found by a test written for them.
    use std::os::unix::process::ExitStatusExt;
    let waited = child
        .wait()
        .ok()
        .map(|s| s.code().unwrap_or_else(|| -s.signal().unwrap_or(1)));

    // Let the readers finish before this run is over.
    //
    // `exit` does not wait for threads, so the last thing a game printed —
    // which is the whole reason anybody reads a crash log — was being lost
    // between the child exiting and stlx following it. Caught by the test
    // that says nothing is swallowed, intermittently, which is the only way
    // this kind of thing ever announces itself.
    //
    // BOUNDED, because EOF is not guaranteed: a grandchild that inherited the
    // pipe and outlived the game — wine leaves a wineserver behind — holds the
    // write end open forever, and stlx hanging after the game has ended would
    // be a worse failure than a truncated tail.
    for _ in 0..readers {
        let _ = wait_for_drain.recv_timeout(std::time::Duration::from_secs(2));
    }

    Some((outcome, collected.or(waited).unwrap_or(0)))
}

#[cfg(not(feature = "gui"))]
fn supervise(_command: &[OsString], _env: &[(String, String)], _with_game: &[Vec<String>]) {}

fn usage() {
    usage_to(&mut std::io::stderr());
}

fn usage_to(out: &mut impl std::io::Write) {
    let _ = writeln!(
        out,
        "stlx shows what a Steam launch is actually about to do, then runs it.\n\
         Each launch it records is a SNAPSHOT, filed under a KEY — an appid for a\n\
         Steam game, a name for anything else. `stlx games` lists them.\n\
         \nusage:\n  \
         stlx %command%                                  inspect: show it, then run\n  \
         stlx snap [--no-redact] [--no-save] [--keep N] %command%\n                                                  silent: snapshot, then run\n  \
         stlx inspect [--no-redact] %command%            same as the bare form\n  \
         stlx last <appid> [--json|--gui] [--anonymous]  show the newest snapshot\n  \
         stlx diff <appid> [<from> <to>]                 what changed between launches\n  \
         stlx prefix <appid>                             what is inside the wine prefix\n  \
         stlx tools                                      which compatibility tools are installed\n  \
         stlx games                                      what has been recorded, and its key\n  \
         stlx bundle <key>                               its logs and report, scrubbed, in one folder\n  \
         stlx --watch %command%                          stay open while the game runs,\n  \
         \u{20}                                               showing what it is doing\n  \
         stlx controller [SECONDS]                       what your controller actually sends\n  \
         stlx --version                                  which build this is\n  \
         stlx <wrapper> [ARGS] %command%                 run the game inside a wrapper\n\n  \
         --wait-vr [SECONDS]            hold until a VR runtime is ready (default 120)\n  \
         --wait-input [SECONDS|NAME]    hold until a controller is attached\n  \
         --wait-module NAME             hold until a kernel module is loaded"
    );
}
