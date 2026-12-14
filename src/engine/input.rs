//! The engine's only view of the outside world.
//!
//! Nothing downstream reads ambient process state. Every stage takes a
//! `LaunchInput`, so tests can feed it a recorded fixture and assert on the
//! result with no Steam, no GPU and no game.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// How the outer stlx hands the already-run part of the launch to the inner
/// one.
///
/// Separated by ASCII Unit Separator, NOT by NUL: an environment value IS a
/// NUL-terminated string, so a NUL cannot appear inside one — `set_var`
/// rejects it outright. Spaces and newlines are both legal in argv, which
/// rules out the obvious separators; 0x1f is the character the encoding was
/// invented for.
pub const HEAD_VAR: &str = "STLX_HEAD";
pub const HEAD_SEP: char = '\u{1f}';

pub struct LaunchInput {
    /// The game's command, already stripped of stlx's own mode and flags by
    /// `cli::parse`. Original bytes — used for exec, never lossily converted.
    pub command_os: Vec<OsString>,
    /// Lossy display form, used for the snapshot.
    pub command: Vec<String>,
    /// The part of the launch that ran BEFORE us, when stlx has relocated
    /// itself behind Steam's reaper (see `main::relocate`). Empty otherwise.
    ///
    /// Kept separate because the two halves are used for different things:
    /// `command_os` is what gets `exec`d, and `head ++ command` is what the
    /// report describes. Merging them would exec the head a second time.
    pub head: Vec<String>,
    pub command_lossy: bool,
    pub env: BTreeMap<String, String>,
    /// Whether to redact secrets at capture. From `--no-redact`.
    pub redact: bool,
    pub steam_root: PathBuf,
    pub state_root: PathBuf,
    /// Prepended to absolute paths taken from the environment or hardcoded.
    /// `/` in production, `<fixture>/root` in tests.
    pub fs_root: PathBuf,
    /// The directory the game will start in.
    ///
    /// **Not derived from the executable's path — measured.** stlx sits inside
    /// `%command%`, so Steam started it with the working directory the game is
    /// meant to have, and `exec` hands that on unchanged. Our own cwd IS the
    /// game's. Guessing it from the exe would be wrong for every game whose
    /// binary lives in a subdirectory of its install — Hades is at
    /// `common/Hades/x64/Hades.exe` and starts in `common/Hades`.
    ///
    /// It matters because DXVK looks for `dxvk.conf` there, by a bare relative
    /// path. `None` when it cannot be read, or in a fixture that recorded none.
    pub cwd: Option<PathBuf>,
}

impl LaunchInput {
    /// Build from the real process. The only place ambient state is read.
    ///
    /// Takes the command already split out by `cli::parse` — it never computes
    /// an argv offset itself, because getting that offset wrong makes a flag
    /// the executable and stops the game launching (spec §9).
    ///
    /// Uses `vars_os`, never `vars`: the `String` variant PANICS on non-UTF-8,
    /// and a panic here would abort the launch.
    pub fn from_process(command_os: Vec<OsString>, redact: bool) -> Self {
        let command: Vec<String> =
            command_os.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let command_lossy = command_os.iter().any(|a| a.to_str().is_none());

        let mut env: BTreeMap<String, String> = std::env::vars_os()
            .map(|(k, v)| {
                (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())
            })
            .collect();

        // Taken OUT of the environment: it is stlx talking to itself, not part
        // of the launch, and leaving it in would put our own plumbing in every
        // report and in every pasted bug report.
        let head = env
            .remove(HEAD_VAR)
            .map(|v| v.split(HEAD_SEP).filter(|s| !s.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();

        LaunchInput {
            head,
            steam_root: default_steam_root(&env),
            state_root: default_state_root(&env),
            fs_root: PathBuf::from("/"),
            cwd: std::env::current_dir().ok(),
            command_os,
            command,
            command_lossy,
            redact,
            env,
        }
    }

    /// Build from a recorded fixture directory containing `argv`, `environ`
    /// and `root/`.
    pub fn from_fixture(dir: impl AsRef<Path>) -> std::io::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        let command = read_nul_separated(&dir.join("argv"))?;
        let env = read_nul_separated(&dir.join("environ"))?
            .into_iter()
            .filter_map(|e| e.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
            .collect();
        let root = dir.join("root");

        let mut input = LaunchInput {
            command_os: command.iter().map(OsString::from).collect(),
            command,
            head: Vec::new(),
            command_lossy: false,
            redact: true,
            // Placeholder: rerooted below, once `resolve` has an fs_root to work with.
            steam_root: PathBuf::new(),
            state_root: dir.join("state"),
            fs_root: root,
            // Recorded beside `argv` and `environ` when the capture had one.
            cwd: std::fs::read_to_string(dir.join("cwd"))
                .ok()
                .map(|c| PathBuf::from(c.trim())),
            env,
        };

        // `root/` is the FILESYSTEM root, not the Steam root. The Steam root lives
        // inside it at the same absolute path it has on a real machine, so the
        // fixture tree mirrors reality rather than inventing a layout.
        input.steam_root = input.resolve(default_steam_root(&input.env));

        Ok(input)
    }

    /// A copy carrying only what a poller needs: env plus roots.
    ///
    /// The gate re-checks the filesystem twice a second while the launch is
    /// held, and it must not borrow the original across the UI loop.
    pub fn clone_for_polling(&self) -> Self {
        LaunchInput {
            command_os: Vec::new(),
            command: Vec::new(),
            head: Vec::new(),
            command_lossy: false,
            env: self.env.clone(),
            redact: self.redact,
            cwd: self.cwd.clone(),
            steam_root: self.steam_root.clone(),
            state_root: self.state_root.clone(),
            fs_root: self.fs_root.clone(),
        }
    }

    /// The whole launch as the report should describe it.
    ///
    /// Anything answering "what did Steam run" uses this; anything that runs
    /// or edits the command uses `command_os`. The distinction only matters
    /// after a relocation, but getting it backwards there would exec the
    /// scaffolding twice.
    pub fn full_command(&self) -> Vec<String> {
        self.head.iter().chain(self.command.iter()).cloned().collect()
    }

    /// The machine itself, rather than a recording of one.
    ///
    /// Everything else in the engine reads files through `resolve`, so a
    /// fixture answers exactly as the machine it was recorded from. Asking a
    /// *running* program is the one thing a recording cannot stand in for —
    /// so whatever does that has to know which of the two it is looking at,
    /// or a test starts reporting on whoever is holding the keyboard.
    pub fn is_live(&self) -> bool {
        self.fs_root == Path::new("/")
    }

    /// Reroot an ABSOLUTE path under `fs_root`.
    ///
    /// Never call this on a path derived from `steam_root` or `state_root` —
    /// those are already rooted, and rerooting them yields `<root>/<root>/…`.
    ///
    /// **A relative path is a caller's mistake, and fatal only in tests.** It
    /// was a `debug_assert!`, and the binary Steam runs is often a debug build
    /// (`~/.local/bin/stlx` pointing at `target/debug`): a bare `gamemoderun`
    /// from config reached here, panicked before the window, and every launch
    /// after went straight to the game with no window — the cardinal rule
    /// held, and nothing else did. Outside tests a relative path is joined
    /// under the root, where it names nothing, which is the honest answer.
    pub fn resolve(&self, abs: impl AsRef<Path>) -> PathBuf {
        let abs = abs.as_ref();
        if cfg!(test) {
            assert!(abs.is_absolute(), "resolve() takes absolute paths only, got {abs:?}");
        }
        self.fs_root.join(abs.strip_prefix("/").unwrap_or(abs))
    }
}

fn home(env: &BTreeMap<String, String>) -> PathBuf {
    env.get("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn default_steam_root(env: &BTreeMap<String, String>) -> PathBuf {
    home(env).join(".local/share/Steam")
}

fn default_state_root(env: &BTreeMap<String, String>) -> PathBuf {
    env.get("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home(env).join(".local/state"))
}

/// Read a NUL-separated file into entries.
///
/// NUL is required: argv entries and environment values contain spaces and can
/// contain newlines, so line-based parsing corrupts them.
fn read_nul_separated(path: &Path) -> std::io::Result<Vec<String>> {
    let raw = std::fs::read(path)?;
    Ok(raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect())
}
