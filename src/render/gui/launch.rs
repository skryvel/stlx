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

/// Make a configuration file that is not there, then hand it to the desktop.
///
/// The report says where MangoHud will look and that nothing is there. This
/// is the rest of that sentence — the useful next step is a text editor open
/// on that path, and getting there by hand means creating a directory,
/// remembering that `Game.exe` becomes `Game.conf`, and finding the example.
///
/// **It will not overwrite.** The existence check is here as well as in
/// `Row::as_place`, because the two are separated by however long the window
/// has been open and the file may have appeared in between. A file somebody
/// spent an evening on is not something to lose to a double-press.
///
/// `example` is copied verbatim when it is there — MangoHud's own annotated
/// four hundred lines beat any starter written here. When it is not, the file
/// gets a comment naming the thing it configures, so an editor opening on an
/// empty buffer at least says what it is for.
pub(crate) fn create_and_open(
    path: &std::path::Path,
    example: Option<&std::path::Path>,
) -> (bool, String) {
    let (ok, made) = create(path, example);
    if !ok {
        return (ok, made);
    }
    let (_, opened) = open_externally(&path.display().to_string());
    (true, format!("{made} — {opened}"))
}

/// The half that touches the filesystem, and nothing else.
///
/// Separate from opening because opening starts a program on somebody's
/// desktop, and this is the half worth testing — the first version of these
/// tests popped up a text editor every time the suite ran.
pub(crate) fn create(
    path: &std::path::Path,
    example: Option<&std::path::Path>,
) -> (bool, String) {
    if path.exists() {
        // Not an error: the thing you wanted is there, so the caller goes
        // ahead and opens it.
        return (true, format!("{} already exists", path.display()));
    }

    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return (false, format!("could not make {}: {e}", parent.display()));
    }

    let contents = match example {
        Some(from) => match std::fs::read(from) {
            Ok(bytes) => bytes,
            // The example was there when the snapshot was taken and is not
            // now, or is unreadable. Still worth making the file.
            Err(_) => starter(path),
        },
        None => starter(path),
    };

    // `create_new`, so two presses a second apart cannot race into a truncate.
    match std::fs::File::create_new(path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, &contents))
    {
        Ok(()) => (true, format!("created {}", path.display())),
        Err(e) => (false, format!("could not create {}: {e}", path.display())),
    }
}

/// What goes in a configuration file we have no example for.
///
/// A comment, and a true one: an editor opening on an empty buffer says
/// nothing about what the file is or where its options are written down.
fn starter(path: &std::path::Path) -> Vec<u8> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    format!(
        "# {name}\n\
         #\n\
         # Created by stlx. Empty means every default is in force — this file\n\
         # existing changes nothing until something below it is uncommented.\n\
         #\n\
         # The options are documented by whoever reads this file, not here.\n"
    )
    .into_bytes()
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
    // The program as asked for, not the `systemd-run` scaffolding below it:
    // the scaffolding is ours and changes with what is installed, while this
    // is the thing somebody clicked.
    let whole: Vec<&str> = std::iter::once(program).chain(args.iter().copied()).collect();
    crate::trace::command("starting outside Steam's tree", &whole);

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
    crate::trace::command("running", &["sh", "-c", command]);
    let mut sh = std::process::Command::new("sh");
    sh.arg("-c").arg(command);
    detach(&mut sh);
    match sh.spawn() {
        Ok(child) => (true, format!("started (pid {})", child.id())),
        Err(e) => (false, format!("could not start: {e}")),
    }
}
