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
    /// What it calls itself: `comm`, which for wine is the Windows executable
    /// rather than `wine` — the one place the kernel knows the game's name.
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

fn ppid(dir: &Path) -> Option<u32> {
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    // `comm` can contain spaces and brackets, so everything before the LAST
    // `)` is skipped rather than split on — the classic way this is got wrong.
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

fn read(root: &Path, pid: u32) -> Option<Process> {
    let dir = root.join(format!("proc/{pid}"));
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    let after = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = after.split_whitespace().collect();
    // `nice` is the 19th field of stat, which is the 17th after `comm`.
    let nice = fields.get(16).and_then(|n| n.parse().ok()).unwrap_or(0);

    let name = std::fs::read_to_string(dir.join("comm"))
        .ok()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        // The name in `stat` is the same thing, and having it twice means one
        // of them can be missing without losing the answer.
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
mod real_proc_tests {
    use super::*;

    #[test]
    fn what_is_read_matches_what_the_tools_report() {
        // Against the live `/proc`, because the fixture is only as right as
        // my idea of the format — and the first version of it was wrong about
        // where `nice` sits, which the fixture happily agreed with.
        let me = std::process::id();
        let found = tree(&real_root(), me);
        let Some(mine) = found.iter().find(|p| p.pid == me) else {
            // A restricted namespace with no readable /proc. Nothing to
            // check, and nothing to fail.
            return;
        };

        let expected_nice = std::fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|s| s.rsplit_once(')').map(|(_, rest)| rest.to_string()))
            .and_then(|rest| {
                rest.split_whitespace().nth(16).and_then(|n| n.parse::<i64>().ok())
            });
        if let Some(expected) = expected_nice {
            assert_eq!(mine.nice, expected, "nice should be the field the kernel calls nice");
        }

        let expected_cpus = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("Cpus_allowed_list:"))
                    .and_then(|l| l.split_once(':'))
                    .map(|(_, v)| v.trim().to_string())
            });
        if let Some(expected) = expected_cpus {
            assert_eq!(mine.cpus, expected);
        }
        assert!(!mine.name.is_empty());
    }
}
