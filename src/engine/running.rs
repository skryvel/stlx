//! What a game is actually doing, while it does it.
//!
//! Everything here is `/proc`, and everything here is only answerable while
//! something runs — which is why it belongs to the watching window rather than
//! to the report. A launch that has not happened has no processes and no
//! loaded libraries, and a snapshot claiming otherwise would be inventing.
//!
//! **Rooted, so it can be tested.** Every read goes through a directory that
//! is `/` in life and a fixture in tests. A module that can only be exercised
//! by having a game running is a module nobody exercises.

use std::path::{Path, PathBuf};

/// One process in the game's tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// What it calls itself.
    ///
    /// **From `cmdline`, falling back to `comm`.** `comm` is the obvious
    /// source and it is what this used, but the kernel stores it in
    /// `TASK_COMM_LEN` bytes — sixteen, one of them the terminator — so any
    /// name longer than fifteen characters arrives cut: `PillarsOfEterni`.
    /// That is not a rendering problem to work around in the window, it is the
    /// wrong field. `cmdline` holds the whole argument vector, untruncated,
    /// and its first entry is the program.
    ///
    /// `comm` still answers for the processes `cmdline` cannot: a kernel
    /// thread has an empty one, and so does a process caught mid-`exec`.
    pub name: String,
    pub nice: i64,
    pub threads: u32,
    /// `Cpus_allowed_list`, verbatim: `0-23`, or `4-7` for something pinned.
    pub cpus: String,
}

/// The processes descended from `pid`, including it.
///
/// Descent computed from `ppid` rather than from process groups or sessions: a
/// game under Proton re-parents freely, and the wine server is nobody's child
/// by the time you look. The tree is what somebody means by "the game".
pub fn tree(root: &Path, pid: u32) -> Vec<Process> {
    let mut parents: Vec<(u32, u32)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("proc")) else {
        return Vec::new();
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let Some(child) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if let Some(parent) = ppid(&entry.path()) {
            parents.push((child, parent));
        }
    }

    // Breadth-first from the root, so a deep tree costs no recursion and a
    // cycle — which /proc should never produce, but a fixture might — cannot
    // hang the window.
    let mut wanted = vec![pid];
    let mut seen = vec![pid];
    while let Some(next) = wanted.pop() {
        for (child, parent) in &parents {
            if *parent == next && !seen.contains(child) {
                seen.push(*child);
                wanted.push(*child);
            }
        }
    }

    let mut out: Vec<Process> = seen.iter().filter_map(|p| read(root, *p)).collect();
    out.sort_by_key(|p| p.pid);
    out
}

/// The Windows DLLs a process has mapped, by path.
///
/// From `maps`, which is what the process actually loaded — not what the
/// prefix contains and not what an override asked for. This is the answer to
/// "did my substitution take" for a game that is already running, where the
/// prefix's files can only answer "what would it load next time".
pub fn dlls(root: &Path, pid: u32) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root.join(format!("proc/{pid}/maps"))) else {
        return Vec::new();
    };

    let mut out: Vec<String> = text
        .lines()
        // A maps line is `addr perms offset dev inode path`, and the path is
        // whatever follows the inode — including spaces, which is why this
        // splits a fixed number of times rather than on every space.
        .filter_map(|line| line.splitn(6, char::is_whitespace).nth(5))
        .map(str::trim)
        .filter(|path| path.to_ascii_lowercase().ends_with(".dll"))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The graphics drivers a process has actually loaded.
///
/// **The only unambiguous answer there is.** Everything before a launch is
/// inference: several ICDs can be installed, `AMD_VULKAN_ICD` and
/// `VK_DRIVER_FILES` and the loader's own ordering all have a say, and the
/// application picks a device at the end of it. A library that is MAPPED is
/// none of those things — it is the driver, running, in this game.
///
/// Matched on the library names the drivers ship under, which is a name table
/// and flagged as one. A driver missing from it is simply not listed, and
/// nothing here claims the list is everything a process loaded.
pub fn graphics(root: &Path, pid: u32) -> Vec<(String, &'static str)> {
    const KNOWN: &[(&str, &str)] = &[
        ("libvulkan_radeon", "RADV — Mesa's AMD driver, open source"),
        ("libvulkan_intel", "ANV — Mesa's Intel driver, open source"),
        ("libvulkan_nouveau", "NVK — Mesa's NVIDIA driver, open source"),
        ("libvulkan_lvp", "lavapipe — software rendering on the CPU"),
        ("libvulkan_virtio", "virtio — a virtual machine's GPU"),
        ("libamdvlk", "AMDVLK — AMD's own Vulkan driver"),
        ("libGLX_nvidia", "NVIDIA — proprietary, OpenGL"),
        ("libEGL_nvidia", "NVIDIA — proprietary, EGL"),
        ("libnvidia-glcore", "NVIDIA — proprietary, OpenGL core"),
        ("radeonsi_dri", "radeonsi — Mesa's AMD OpenGL driver, open source"),
        ("iris_dri", "iris — Mesa's Intel OpenGL driver, open source"),
        ("zink_dri", "zink — OpenGL on top of Vulkan"),
        ("swrast_dri", "swrast — software OpenGL on the CPU"),
        ("llvmpipe", "llvmpipe — software rendering on the CPU"),
    ];

    let Ok(text) = std::fs::read_to_string(root.join(format!("proc/{pid}/maps"))) else {
        return Vec::new();
    };

    let mut out: Vec<(String, &'static str)> = Vec::new();
    for path in text
        .lines()
        .filter_map(|line| line.splitn(6, char::is_whitespace).nth(5))
        .map(str::trim)
    {
        let file = path.rsplit('/').next().unwrap_or(path);
        for (marker, what) in KNOWN {
            // The PRO build gives itself away by where it lives, not by its
            // name: AMD ships the same `libamdvlk64.so` under
            // `/opt/amdgpu-pro`. Which of the two is running decides whether
            // a bug belongs to AMD's open tree or to a binary blob.
            let what = if *marker == "libamdvlk" && path.contains("amdgpu-pro") {
                "AMDVLK PRO — AMD's proprietary Vulkan driver"
            } else {
                what
            };
            if file.contains(marker) && !out.iter().any(|(p, _)| p == path) {
                out.push((path.to_string(), what));
            }
        }
    }
    out.sort();
    out
}

fn ppid(dir: &Path) -> Option<u32> {
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    // `comm` can contain spaces and brackets, so everything before the LAST
    // `)` is skipped rather than split on — the classic way this is got wrong.
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// The program this process is running, from its own argument vector.
///
/// **Both separators.** A wine process's `argv[0]` is a Windows path —
/// `Z:\home\you\…\Game.exe`, or `C:\Program Files\…` — so splitting on `/`
/// alone leaves the whole thing, and splitting on `\` alone leaves the whole
/// of a Linux one. Taking the last component under either rule is right for
/// both, and harmless for a name with no separator at all.
///
/// `None` where there is nothing to read: `cmdline` is empty for a kernel
/// thread, and for a process caught between `exec` and its new image.
fn program(dir: &Path) -> Option<String> {
    let raw = std::fs::read(dir.join("cmdline")).ok()?;
    // NUL-separated, and it ends with one. `argv[0]` is the first entry.
    let first = raw.split(|b| *b == 0).next()?;
    let argv0 = String::from_utf8_lossy(first);
    let name = argv0.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The parent of `pid`, from `stat`: the field after the state, which comes
/// after the bracketed name (and the name may itself contain `)`).
fn parent(root: &Path, pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(root.join(format!("proc/{pid}/stat"))).ok()?;
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// Every process `pid` runs under, nearest first, up to (not including)
/// pid 1. Bounded, so a looping fixture cannot hang the window.
fn ancestors(root: &Path, pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = pid;
    while let Some(up) = parent(root, at) {
        if up <= 1 || out.contains(&up) || out.len() > 64 {
            break;
        }
        out.push(up);
        at = up;
    }
    out
}

fn read(root: &Path, pid: u32) -> Option<Process> {
    let dir = root.join(format!("proc/{pid}"));
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    let after = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = after.split_whitespace().collect();
    // `nice` is the 19th field of stat, which is the 17th after `comm`.
    let nice = fields.get(16).and_then(|n| n.parse().ok()).unwrap_or(0);

    let name = program(&dir)
        .or_else(|| {
            std::fs::read_to_string(dir.join("comm"))
                .ok()
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
        })
        // The name in `stat` is the same thing as `comm`, and having it twice
        // means one of them can be missing without losing the answer.
        .or_else(|| {
            stat.split_once('(').and_then(|(_, rest)| rest.rsplit_once(')')).map(|(n, _)| n.to_string())
        })?;

    let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
    let field = |key: &str| -> Option<String> {
        status
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
    };

    Some(Process {
        pid,
        name,
        nice,
        threads: field("Threads:").and_then(|t| t.parse().ok()).unwrap_or(1),
        cpus: field("Cpus_allowed_list:").unwrap_or_default(),
    })
}

/// A process still running after the launch it belongs to has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub process: Process,
    /// It runs in this launch's wine prefix. Such a process keeps the
    /// prefix's wine server up, and Steam counts the game as running while
    /// the server is up: the usual reason the library still says "Playing".
    pub wine: bool,
}

/// What this launch left running: every process whose environment says it
/// belongs to this game, or runs in this launch's wine prefix, other than
/// stlx itself.
///
/// **By environment, not by tree.** The tree is gone by the time this is
/// asked, because the process it hung from has exited, and what outlives a
/// launch is exactly what left it: a helper started with `setsid`, a daemon
/// that detached, a wine process attached to the prefix from outside. They
/// all inherited Steam's `SteamGameId`, or carry the prefix's `WINEPREFIX`,
/// and nothing else unrelated to the game has either.
///
/// `key` is matched against `SteamGameId` and `SteamAppId`, so a shortcut
/// whose key is not a Steam id still finds its wine processes by prefix.
/// `me` is left out, and so is anything running stlx's own binary (`own`):
/// the report opened from this window is stlx, and not a leftover.
///
/// **So is everything stlx runs under.** Steam starts a launch inside its
/// own wrappers — a `reaper`, `steam-runtime-launch-client` — and those carry
/// the game's id too. They are waiting for stlx, not left behind by the
/// game: listed, they sat there until the window closed, and "Stop them"
/// would have stopped stlx's own parents.
pub fn leftovers(
    root: &Path,
    key: &str,
    prefix: Option<&str>,
    me: u32,
    own: Option<&Path>,
) -> Vec<Leftover> {
    let prefix = prefix.map(|p| p.trim_end_matches('/')).filter(|p| !p.is_empty());
    let ids = [format!("SteamGameId={key}"), format!("SteamAppId={key}")];
    let by_id = !key.is_empty() && key != "0";
    let Ok(entries) = std::fs::read_dir(root.join("proc")) else {
        return Vec::new();
    };
    let above = ancestors(root, me);
    let mut out = Vec::new();
    for entry in entries.filter_map(|e| e.ok()) {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if pid == me || above.contains(&pid) {
            continue;
        }
        let dir = entry.path();
        // Unreadable for somebody else's processes, which are not ours to
        // list anyway.
        let Ok(raw) = std::fs::read(dir.join("environ")) else { continue };
        let vars: Vec<&[u8]> = raw.split(|b| *b == 0).collect();
        let has = |want: &str| vars.contains(&want.as_bytes());
        let wine = prefix.is_some_and(|p| {
            vars.iter().any(|v| {
                v.strip_prefix(b"WINEPREFIX=")
                    .and_then(|w| std::str::from_utf8(w).ok())
                    .is_some_and(|w| w.trim_end_matches('/') == p)
            })
        });
        if !(wine || (by_id && ids.iter().any(|i| has(i)))) {
            continue;
        }
        if let Some(own) = own
            && std::fs::read_link(dir.join("exe")).is_ok_and(|e| e == own)
        {
            continue;
        }
        if let Some(process) = read(root, pid) {
            out.push(Leftover { process, wine });
        }
    }
    out.sort_by_key(|l| l.process.pid);
    out
}

/// What a change did, in the terms the window has to report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    /// How many threads took it.
    pub threads: usize,
    /// Why the rest did not, if any did not.
    pub refused: Option<String>,
}

/// Every thread of a process.
///
/// **Threads, not the process.** Linux `nice` and CPU affinity are per-THREAD
/// — POSIX says process, Linux does not — so setting either on the pid alone
/// moves one thread of a game that has forty, and the effect is invisible
/// while looking exactly like it worked. New threads inherit from their
/// creator, which is why this has to be applied to what exists now.
fn tasks(root: &Path, pid: u32) -> Vec<u32> {
    let dir = root.join(format!("proc/{pid}/task"));
    let Ok(entries) = std::fs::read_dir(dir) else {
        // No task directory means a fixture, or a process that has gone. The
        // pid is its own main thread either way.
        return vec![pid];
    };
    let mut out: Vec<u32> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.parse().ok()))
        .collect();
    out.sort_unstable();
    if out.is_empty() { vec![pid] } else { out }
}

/// Ask the scheduler to be less generous with this process.
///
/// Positive values always work. NEGATIVE ones need `CAP_SYS_NICE` and are
/// refused for an ordinary user, which is reported rather than swallowed —
/// "I set it to -5" when the kernel said no is the kind of quiet lie this
/// codebase exists to avoid.
pub fn set_nice(root: &Path, pid: u32, nice: i32) -> Changed {
    let mut done = 0;
    let mut refused = None;
    for tid in tasks(root, pid) {
        // SAFETY: a pid read out of /proc; setpriority reports failure rather
        // than misbehaving on a process that has since exited.
        let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, nice) };
        if rc == 0 {
            done += 1;
            continue;
        }
        let err = std::io::Error::last_os_error();
        // A thread that ended between being listed and being changed is not
        // a failure — it is a game doing what games do. Recording it as one
        // hid the refusal that mattered behind "No such process", which is
        // how this was found: a test asking why a negative nice was refused
        // got told about a thread that had exited instead.
        if err.raw_os_error() == Some(libc::ESRCH) {
            continue;
        }
        if refused.is_none() {
            refused = Some(match err.raw_os_error() {
                Some(libc::EACCES) | Some(libc::EPERM) if nice < 0 => {
                    "a lower nice needs CAP_SYS_NICE, which stlx does not have".to_string()
                }
                _ => err.to_string(),
            });
        }
    }
    Changed { threads: done, refused }
}

/// Pin a process to some CPUs.
pub fn set_cpus(root: &Path, pid: u32, list: &str) -> Changed {
    let cpus = parse_cpu_list(list);
    if cpus.is_empty() {
        return Changed {
            threads: 0,
            refused: Some(format!("`{list}` names no CPUs")),
        };
    }

    let mut done = 0;
    let mut refused = None;
    for tid in tasks(root, pid) {
        // SAFETY: a zeroed cpu_set_t filled through the kernel's own macros,
        // and a size that matches the type being passed.
        let ok = unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            for cpu in &cpus {
                libc::CPU_SET(*cpu, &mut set);
            }
            libc::sched_setaffinity(tid as libc::pid_t, size_of::<libc::cpu_set_t>(), &set) == 0
        };
        if ok {
            done += 1;
            continue;
        }
        // Same rule as `set_nice`: a thread that has gone is not a refusal.
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            continue;
        }
        if refused.is_none() {
            refused = Some(err.to_string());
        }
    }
    Changed { threads: done, refused }
}

/// `0-3,8` becomes the CPUs it names.
///
/// The same syntax `Cpus_allowed_list` is reported in, so what is read back
/// can be typed straight in again — which is most of what makes a control
/// like this usable.
pub fn parse_cpu_list(list: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in list.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.split_once('-') {
            Some((from, to)) => {
                let (Ok(from), Ok(to)) = (from.trim().parse(), to.trim().parse::<usize>()) else {
                    continue;
                };
                // A backwards range is a typo, not an empty set: reading it
                // the other way round is what was meant.
                let (from, to) = if from <= to { (from, to) } else { (to, from) };
                out.extend(from..=to);
            }
            None => {
                if let Ok(one) = part.parse() {
                    out.push(one);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Where `/proc` is. A parameter so tests can point somewhere else.
pub fn real_root() -> PathBuf {
    PathBuf::from("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-running-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A process in a fake `/proc`, in the shape the kernel writes.
    fn fake(root: &Path, pid: u32, ppid: u32, comm: &str, nice: i64, cpus: &str) {
        let dir = root.join(format!("proc/{pid}"));
        std::fs::create_dir_all(&dir).unwrap();
        // Shaped like the real thing, counted against a real
        // `/proc/self/stat`: after the bracketed name come state, ppid and
        // twelve more before `priority`, and `nice` is the one after that.
        // The first version of this fixture put nice one field early and the
        // parser was blamed for it.
        let mut stat = format!("{pid} ({comm}) S {ppid} {pid} {ppid} 0 -1 4194304");
        for _ in 0..8 {
            stat.push_str(" 0");
        }
        stat.push_str(&format!(" 20 {nice} 7 0 0"));
        std::fs::write(dir.join("stat"), stat).unwrap();
        std::fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
        std::fs::write(
            dir.join("status"),
            format!("Name:\t{comm}\nThreads:\t7\nCpus_allowed_list:\t{cpus}\n"),
        )
        .unwrap();
    }

    #[test]
    fn a_real_detached_process_is_found_in_the_real_proc() {
        // The fixture proves the matching; this proves the kernel's own
        // `environ` reads the way the fixture says it does.
        let pfx = format!("/nonexistent/stlx-test-{}/pfx", std::process::id());
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .env("SteamGameId", "stlx-test-key")
            .env("WINEPREFIX", &pfx)
            .spawn()
            .unwrap();
        let found = leftovers(&real_root(), "stlx-test-key", Some(&pfx), std::process::id(), None);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].process.pid, child.id());
        assert!(found[0].wine);
        assert_eq!(found[0].process.name, "sleep");
    }

    #[test]
    fn what_a_launch_leaves_behind_is_found_by_its_environment() {
        let root = scratch("leftovers");
        let env = |pid: u32, vars: &[&str]| {
            let raw: Vec<u8> = vars.iter().flat_map(|v| v.bytes().chain([0])).collect();
            std::fs::write(root.join(format!("proc/{pid}/environ")), raw).unwrap();
        };
        let pfx = "/steam/compatdata/1066890/pfx";
        // A wine process attached to the prefix from outside, with no Steam
        // ids at all: logi-launch's relay.
        fake(&root, 10, 1, "logi-tf-relay.e", 0, "0-23");
        env(10, &["HOME=/home/u", &format!("WINEPREFIX={pfx}/")]);
        // A helper that detached but kept Steam's environment.
        fake(&root, 11, 1, "logi-tf-sim", 0, "0-23");
        env(11, &["SteamGameId=1066890", "SteamAppId=1066890"]);
        // Somebody else's game, and a plain desktop process.
        fake(&root, 12, 1, "other", 0, "0-23");
        env(12, &["SteamGameId=440", "WINEPREFIX=/steam/compatdata/440/pfx"]);
        fake(&root, 13, 1, "fish", 0, "0-23");
        env(13, &["HOME=/home/u"]);
        // stlx itself, which has the same environment as everything it ran.
        fake(&root, 14, 1, "stlx", 0, "0-23");
        env(14, &["SteamGameId=1066890"]);
        // And one whose environment cannot be read: not ours, not listed.
        fake(&root, 15, 1, "root-thing", 0, "0-23");

        // And the Steam wrappers stlx itself runs under, which carry the id
        // too: 20 is stlx's parent, 21 its grandparent.
        fake(&root, 21, 1, "steam-runtime-l", 0, "0-23");
        env(21, &["SteamGameId=1066890"]);
        fake(&root, 20, 21, "reaper", 0, "0-23");
        env(20, &["SteamGameId=1066890"]);
        fake(&root, 14, 20, "stlx", 0, "0-23");
        env(14, &["SteamGameId=1066890"]);

        let found = leftovers(&root, "1066890", Some(pfx), 14, None);
        let shown: Vec<(u32, bool)> = found.iter().map(|l| (l.process.pid, l.wine)).collect();
        assert_eq!(shown, [(10, true), (11, false)], "stlx's own parents are not leftovers");

        // A key that is no Steam id still finds the prefix's wine processes.
        let found = leftovers(&root, "0", Some(pfx), 14, None);
        assert_eq!(found.iter().map(|l| l.process.pid).collect::<Vec<_>>(), [10]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The argument vector, as the kernel writes it: NUL-separated, NUL-ended.
    fn cmdline(root: &Path, pid: u32, argv: &[&str]) {
        let mut raw = Vec::new();
        for arg in argv {
            raw.extend_from_slice(arg.as_bytes());
            raw.push(0);
        }
        std::fs::write(root.join(format!("proc/{pid}/cmdline")), raw).unwrap();
    }

    #[test]
    fn the_driver_in_use_is_the_one_that_is_mapped() {
        // The only unambiguous answer there is. Before a launch it is
        // inference — several ICDs installed, several variables with a say,
        // and the application choosing at the end of it.
        let root = scratch("drivers");
        let dir = root.join("proc/500");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("maps"),
            "7f0 r-xp 0 00:1 1 /usr/lib/libvulkan_radeon.so\n             7f1 r-xp 0 00:1 2 /usr/lib/dri/radeonsi_dri.so\n             7f2 r-xp 0 00:1 3 /usr/lib/libc.so.6\n",
        )
        .unwrap();

        let found = graphics(&root, 500);
        let what: Vec<&str> = found.iter().map(|(_, w)| *w).collect();
        assert!(what.iter().any(|w| w.contains("RADV")), "{found:?}");
        assert!(what.iter().any(|w| w.contains("radeonsi")), "{found:?}");
        assert_eq!(found.len(), 2, "and nothing else: {found:?}");
        assert!(what.iter().all(|w| w.contains("open source")), "both are Mesa's");
    }

    #[test]
    fn the_proprietary_amd_driver_is_told_apart_by_where_it_lives() {
        // AMD ships the same `libamdvlk64.so` twice. Which one is running
        // decides whether a bug belongs to AMD's open tree or to a blob, and
        // the filename does not say — the path does.
        let root = scratch("amdpro");
        let dir = root.join("proc/501");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("maps"),
            "7f0 r-xp 0 00:1 1 /opt/amdgpu-pro/lib/libamdvlk64.so\n",
        )
        .unwrap();

        let found = graphics(&root, 501);
        assert_eq!(found[0].1, "AMDVLK PRO — AMD's proprietary Vulkan driver");

        // And the open build of the very same filename is not called that.
        let root = scratch("amdopen");
        let dir = root.join("proc/502");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("maps"), "7f0 r-xp 0 00:1 1 /usr/lib/libamdvlk64.so\n").unwrap();
        assert!(!graphics(&root, 502)[0].1.contains("open source"));
        assert!(graphics(&root, 502)[0].1.starts_with("AMDVLK —"));
    }

    #[test]
    fn software_rendering_is_named_as_such() {
        // A game that lands on lavapipe runs, and runs at a few frames a
        // second, and nothing anywhere says why.
        let root = scratch("swrast");
        let dir = root.join("proc/503");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("maps"), "7f0 r-xp 0 00:1 1 /usr/lib/libvulkan_lvp.so\n").unwrap();

        assert!(graphics(&root, 503)[0].1.contains("CPU"));
    }

    #[test]
    fn a_long_name_is_not_cut_at_fifteen_characters() {
        // `comm` lives in TASK_COMM_LEN bytes — sixteen, one of them the
        // terminator — so the list read `PillarsOfEterni` and looked like a
        // rendering bug. It was the wrong field.
        let root = scratch("longname");
        fake(&root, 300, 1, "PillarsOfEterni", -1, "0-23");
        cmdline(
            &root,
            300,
            &["Z:\\mnt\\games\\Pillars of Eternity II\\PillarsOfEternityII.exe", "-nolauncher"],
        );

        let found = tree(&root, 300);
        assert_eq!(found[0].name, "PillarsOfEternityII.exe");
    }

    #[test]
    fn a_linux_program_keeps_its_basename_too() {
        // The same rule has to hold for the half of the tree that is not wine,
        // where the separator is the other one.
        let root = scratch("linuxname");
        fake(&root, 310, 1, "srt-bwrap", 0, "0-23");
        cmdline(&root, 310, &["/usr/lib/steam-runtime-tools/srt-bwrap", "--args"]);

        assert_eq!(tree(&root, 310)[0].name, "srt-bwrap");
    }

    #[test]
    fn a_process_with_no_argument_vector_still_has_a_name() {
        // Kernel threads have an empty `cmdline`, and so does anything caught
        // between `exec` and its new image. `comm` is what is left.
        let root = scratch("nocmdline");
        fake(&root, 320, 1, "kworker/3:1", 0, "0-23");
        cmdline(&root, 320, &[]);

        assert_eq!(tree(&root, 320)[0].name, "kworker/3:1");
    }

    #[test]
    fn the_tree_is_everything_descended_from_the_game() {
        // What somebody means by "the game" is the tree: Proton starts a
        // wineserver and a dozen helpers, and the interesting one is rarely
        // the process Steam started.
        let root = scratch("tree");
        fake(&root, 100, 1, "reaper", 0, "0-23");
        fake(&root, 101, 100, "Hades.exe", 0, "0-23");
        fake(&root, 102, 101, "wineserver", -5, "0-3");
        fake(&root, 999, 1, "firefox", 0, "0-23");

        let found = tree(&root, 100);
        let pids: Vec<u32> = found.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [100, 101, 102], "the tree, and nothing else on the machine");
        assert_eq!(found[1].name, "Hades.exe");
        assert_eq!(found[2].nice, -5);
        assert_eq!(found[2].cpus, "0-3");
        assert_eq!(found[1].threads, 7);
    }

    #[test]
    fn a_name_with_spaces_and_brackets_does_not_shift_every_field() {
        // `comm` is unquoted in `stat` and can contain anything, so parsing
        // from the left moves `nice` and `ppid` by however many spaces are in
        // the name. Everything before the LAST bracket is skipped instead.
        let root = scratch("brackets");
        fake(&root, 200, 1, "Rocket League (64)", 3, "2-5");

        let found = tree(&root, 200);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].nice, 3, "nice, not a piece of the name");
        assert_eq!(found[0].name, "Rocket League (64)");
    }

    #[test]
    fn loaded_dlls_come_from_what_the_process_mapped() {
        // The prefix answers "what would it load next time". This answers
        // what it DID load, which is the question once a game is running.
        let root = scratch("maps");
        std::fs::create_dir_all(root.join("proc/300")).unwrap();
        std::fs::write(
            root.join("proc/300/maps"),
            "7f00-7f01 r-xp 00000000 00:1b 100 /prefix/drive_c/windows/system32/d3d11.dll\n\
             7f02-7f03 r--p 00000000 00:1b 101 /prefix/drive_c/windows/system32/d3d11.dll\n\
             7f04-7f05 r-xp 00000000 00:1b 102 /usr/lib/libc.so.6\n\
             7f06-7f07 r-xp 00000000 00:1b 103 /games/My Game/plugin.DLL\n\
             7f08-7f09 rw-p 00000000 00:00 0 \n",
        )
        .unwrap();

        let found = dlls(&root, 300);
        assert_eq!(
            found,
            [
                "/games/My Game/plugin.DLL",
                "/prefix/drive_c/windows/system32/d3d11.dll",
            ],
            "each once, spaces intact, and nothing that is not a DLL"
        );
    }

    #[test]
    fn a_process_that_has_gone_is_simply_absent() {
        // Everything here races the game exiting, and a window that panicked
        // because a process ended between two reads would be worse than one
        // that says nothing.
        let root = scratch("gone");
        assert!(tree(&root, 1).is_empty());
        assert!(dlls(&root, 1).is_empty());
    }
}

#[cfg(test)]
mod change_tests {
    use super::*;

    #[test]
    fn a_cpu_list_reads_the_way_the_kernel_writes_it() {
        // The same syntax `Cpus_allowed_list` reports in, so what is read
        // back can be typed straight in again.
        assert_eq!(parse_cpu_list("0-3"), [0, 1, 2, 3]);
        assert_eq!(parse_cpu_list("4"), [4]);
        assert_eq!(parse_cpu_list("0-1,4, 6-7"), [0, 1, 4, 6, 7]);
        // A typo rather than an empty set: backwards is still a range.
        assert_eq!(parse_cpu_list("3-1"), [1, 2, 3]);
        // Nonsense names no CPUs, which the caller refuses rather than
        // applying as "pinned to nothing".
        assert!(parse_cpu_list("").is_empty());
        assert!(parse_cpu_list("bananas").is_empty());
    }

    /// Both directions in one test, deliberately.
    ///
    /// They change this process's own nice, so as separate tests they raced:
    /// one reads the value while the other is setting it. The same trap the
    /// signal tests fell into, and the same fix.
    /// Everything that touches this process, in one test.
    ///
    /// Reading and changing both concern the same process-wide values, so as
    /// separate tests they raced: one asserts what `/proc` says while another
    /// is busy setting it. Two rounds of that were enough — this is one
    /// sequence, like the signal tests.
    #[test]
    fn reading_and_changing_agree_with_the_kernel() {
        // Against a real `/proc`, because a fixture is only as right as my
        // idea of the format — the first version of that fixture put `nice`
        // one field early and agreed with itself.
        //
        // **On a child, not on ourselves.** These calls are per-THREAD and
        // reach every thread of the process, so renicing and pinning the test
        // binary reached whatever else libtest was running at that moment.
        // That was a real flake, and the fix is also more honest: the window
        // only ever changes somebody ELSE's processes.
        let root = real_root();
        let mut child = match std::process::Command::new("sleep").arg("30").spawn() {
            Ok(c) => c,
            // No `sleep`, no test. Nothing here is worth a fixture.
            Err(_) => return,
        };
        let pid = child.id();

        let found = tree(&root, pid).into_iter().find(|p| p.pid == pid);
        let Some(mine) = found else {
            // A restricted namespace with no readable /proc.
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        assert_eq!(mine.name, "sleep", "the name comes from its own argument vector");

        // What the reader says, against the files it read it from.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let expected_nice: i64 = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .nth(16)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(mine.nice, expected_nice, "nice is the field the kernel calls nice");

        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let expected_cpus = status
            .lines()
            .find(|l| l.starts_with("Cpus_allowed_list:"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
            .unwrap();
        assert_eq!(mine.cpus, expected_cpus);

        let changed = set_cpus(&root, pid, "0");
        assert!(changed.threads >= 1, "{changed:?}");
        assert_eq!(tree(&root, pid).into_iter().find(|p| p.pid == pid).unwrap().cpus, "0");

        // Upwards only. Going down needs a capability this has no business
        // holding, and a test that needs privileges is a test nobody runs.
        let target = (mine.nice + 1).min(19) as i32;
        let changed = set_nice(&root, pid, target);
        assert!(changed.threads >= 1, "at least this thread: {changed:?}");
        assert!(changed.refused.is_none(), "raising nice needs nothing: {changed:?}");
        assert_eq!(
            tree(&root, pid).into_iter().find(|p| p.pid == pid).unwrap().nice,
            target as i64,
            "what was set is what is read back"
        );

        // Refused rather than swallowed: "set to -5" when the kernel said no
        // is exactly the quiet lie this codebase exists to avoid.
        let down = set_nice(&root, pid, -5);
        if let Some(why) = down.refused {
            assert!(why.contains("CAP_SYS_NICE"), "say what is missing: {why}");
        }

        let _ = child.kill();
        let _ = child.wait();
    }

        #[test]
    fn a_list_naming_nothing_is_refused_rather_than_applied() {
        let changed = set_cpus(&real_root(), std::process::id(), "nonsense");
        assert_eq!(changed.threads, 0, "nothing was touched");
        assert!(changed.refused.is_some_and(|r| r.contains("no CPUs")));
    }
}
