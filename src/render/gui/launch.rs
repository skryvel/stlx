//! Starting something that is not this process, and surviving it.

/// Hand a path or URL to the desktop, and never wait for it.
///
/// `spawn`, not `status`: this can be called from a launch path, and a
/// browser taking four seconds to start must not be four seconds of a game
/// not starting. Under Flatpak `xdg-open` goes through the portal, which is
/// the behaviour we want anyway.
pub(crate) fn open_externally(target: &str) -> (bool, String) {
    match std::process::Command::new("xdg-open").arg(target).spawn() {
        // "asked", not "opened". Spawning only proves xdg-open started; it
        // exits 0 the moment it has handed off, so whether anything actually
        // appeared is not knowable from here without waiting on a process we
        // must not wait on. Claiming success would be the report lying about
        // something the reader can see for themselves.
        Ok(_) => (true, format!("asked xdg-open to open {target}")),
        Err(e) => (false, format!("could not run xdg-open: {e}")),
    }
}

/// Run a reconstructed command through a shell, detached.
///
/// A shell because the reconstructed strings are shell syntax — they contain
/// `VAR=value` prefixes and quoting that only a shell resolves. That is also
/// why this is offered on the tool's own output and nowhere else.
/// Start a program that is nobody's descendant.
///
/// **`setsid` was not enough, and the reason is in Valve's reaper.** It calls
/// `prctl` to make itself a CHILD SUBREAPER, so an orphaned descendant is
/// reparented to it rather than to init — at any depth, session or no session.
/// The helper therefore stayed inside the tree Steam watches, and Steam went
/// on showing the game as running after the launch had been stopped. Measured
/// on a real launch: `stop and open` lutris left the game "running" forever.
///
/// `systemd-run --user` asks the service manager to start it instead, so the
/// program is systemd's child and not in our tree at all. Failing that — no
/// systemd, no user bus — it falls back to the old way, which still opens the
/// program and only leaves the bookkeeping wrong.
pub(crate) fn start_outside(program: &str, args: &[&str], envs: &[(&str, String)]) -> (bool, String) {
    if let Some(runner) = which("systemd-run") {
        let mut command = std::process::Command::new(runner);
        command.args(["--user", "--collect", "--quiet", "--"]);
        command.arg(program).args(args);
        for (key, value) in envs {
            command.env(key, value);
        }
        // `systemd-run` returns as soon as the unit is started, so waiting on
        // it is quick and turns "did this work" into an answer rather than a
        // guess.
        match command.status() {
            Ok(status) if status.success() => {
                return (true, format!("started {program}, outside Steam's tree"));
            }
            // A user manager that refused is worth saying, then working
            // around rather than surrendering to.
            Ok(_) | Err(_) => {}
        }
    }

    let mut command = std::process::Command::new(program);
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    detach(&mut command);
    match command.spawn() {
        Ok(child) => (
            true,
            format!(
                "started {program} ({}) — Steam may go on showing the game as running",
                child.id()
            ),
        ),
        Err(e) => (false, format!("could not start {program}: {e}")),
    }
}

/// The first match on `PATH`, or nothing.
pub(crate) fn which(program: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| std::path::Path::new(d).join(program))
        .find(|p| p.is_file())
}

/// Put a child in its own session. Kept for the fallback path and for
/// anything started while stlx stays alive, where being in our tree is
/// harmless.
pub(crate) fn detach(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `setsid` is async-signal-safe and this runs in the child
    // between fork and exec, which is the only place it is allowed.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

pub(crate) fn run_detached(command: &str) -> (bool, String) {
    let mut sh = std::process::Command::new("sh");
    sh.arg("-c").arg(command);
    detach(&mut sh);
    match sh.spawn() {
        Ok(child) => (true, format!("started (pid {})", child.id())),
        Err(e) => (false, format!("could not start: {e}")),
    }
}
