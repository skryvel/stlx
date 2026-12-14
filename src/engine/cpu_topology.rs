//! Which CPUs share what, read from sysfs, and keeping a launch on some of them.
//!
//! **The L3 cache is the grouping that matters, not the "die".** On a Ryzen
//! with two CCDs the kernel reports `die_id` 0 for every CPU; what separates
//! the two halves is which CPUs share an L3 (`cache/index3/shared_cpu_list`).
//! That is also the boundary a game pays for crossing, so it is the one the
//! presets are built from. An X3D's V-cache CCD is the group whose L3 is
//! larger, and Intel's P- and E-cores come from `/sys/devices/cpu_core` and
//! `cpu_atom`. All of it is plain files; nothing here needs root.
//!
//! **Keeping a launch on CPUs is two things.** The affinity, set on stlx
//! itself just before the launch starts so everything below inherits it —
//! the reaper, the container, Proton, wineserver, the game — with no `taskset`
//! process in the chain. And the count Wine tells the game: pinned to 6 CPUs,
//! a game still told there are 24 starts 24 workers on 6. Proton's
//! `PROTON_CPU_TOPOLOGY` (`N:cpu,cpu,…`, copied by Proton into Wine's
//! `WINE_CPU_TOPOLOGY`) says how many there are and which.

use std::path::Path;

/// The variables that tell Wine which CPUs the game has. Proton copies the
/// first into the second, and it outranks Proton's own per-game limits.
pub const VARS: [&str; 2] = ["PROTON_CPU_TOPOLOGY", "WINE_CPU_TOPOLOGY"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cpu {
    pub id: usize,
    /// The lowest CPU of its SMT siblings: two CPUs with the same `core` are
    /// one physical core.
    pub core: usize,
    pub package: usize,
    /// Index into `Topology::l3`.
    pub l3: Option<usize>,
    /// The firmware's ranking of this core (`acpi_cppc/highest_perf`):
    /// higher is a better core. The preferred-core order the kernel uses.
    pub rank: Option<u32>,
    /// `P` or `E` on a hybrid Intel; `None` everywhere else.
    pub kind: Option<char>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct L3 {
    pub cpus: Vec<usize>,
    pub size: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Topology {
    pub cpus: Vec<Cpu>,
    pub l3: Vec<L3>,
    pub packages: usize,
}

/// A named choice of CPUs, built from what this machine has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub label: String,
    pub cpus: Vec<usize>,
}

/// The kernel's list format, `0-5,12-17`. `None` for anything else, an empty
/// list included: an empty affinity is an error, not "all".
pub fn parse_list(text: &str) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (usize, usize) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
                if a > b || b - a > 4096 {
                    return None;
                }
                out.extend(a..=b);
            }
            None => out.push(part.parse().ok()?),
        }
    }
    out.sort_unstable();
    out.dedup();
    (!out.is_empty()).then_some(out)
}

/// The same format back, with runs collapsed: what the kernel would print.
pub fn format_list(cpus: &[usize]) -> String {
    let mut sorted = cpus.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut parts = Vec::new();
    let mut i = 0;
    while i < sorted.len() {
        let start = sorted[i];
        let mut end = start;
        while i + 1 < sorted.len() && sorted[i + 1] == end + 1 {
            i += 1;
            end = sorted[i];
        }
        parts.push(if start == end { start.to_string() } else { format!("{start}-{end}") });
        i += 1;
    }
    parts.join(",")
}

/// `N:cpu,cpu,…`, the format `PROTON_CPU_TOPOLOGY` takes — the same string
/// Proton builds from the affinity itself on ARM.
pub fn wine_topology(cpus: &[usize]) -> String {
    let list: Vec<String> = cpus.iter().map(usize::to_string).collect();
    format!("{}:{}", cpus.len(), list.join(","))
}

fn read(root: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(root.join(path.trim_start_matches('/'))).ok().map(|s| s.trim().to_string())
}

/// This machine's topology under `root` (`/` for real; a scratch tree in
/// tests). Empty when sysfs is not there, which every caller treats as
/// "offer the text field only".
pub fn read_topology(root: &Path) -> Topology {
    let base = "sys/devices/system/cpu";
    let Some(online) = read(root, &format!("{base}/online")).and_then(|s| parse_list(&s)) else {
        return Topology::default();
    };
    let kind_of = |name: &str| read(root, &format!("sys/devices/{name}/cpus")).and_then(|s| parse_list(&s));
    let (p_cores, e_cores) = (kind_of("cpu_core"), kind_of("cpu_atom"));

    let mut l3: Vec<L3> = Vec::new();
    let mut cpus = Vec::new();
    for id in online {
        let at = |f: &str| read(root, &format!("{base}/cpu{id}/{f}"));
        let core = at("topology/thread_siblings_list")
            .and_then(|s| parse_list(&s))
            .and_then(|s| s.first().copied())
            .unwrap_or(id);
        let package = at("topology/physical_package_id").and_then(|s| s.parse().ok()).unwrap_or(0);
        // index3 is the L3 on every x86 the kernel describes; checked by level
        // rather than assumed, since the index numbering is the driver's.
        let group = (0..6).find_map(|i| {
            (at(&format!("cache/index{i}/level")).as_deref() == Some("3"))
                .then(|| at(&format!("cache/index{i}/shared_cpu_list")).and_then(|s| parse_list(&s)))
                .flatten()
                .map(|members| (members, at(&format!("cache/index{i}/size"))))
        });
        let l3_index = group.map(|(members, size)| {
            l3.iter().position(|g| g.cpus == members).unwrap_or_else(|| {
                l3.push(L3 { cpus: members, size });
                l3.len() - 1
            })
        });
        let rank = at("acpi_cppc/highest_perf")
            .or_else(|| at("cpufreq/amd_pstate_prefcore_ranking"))
            .and_then(|s| s.parse().ok());
        let kind = if p_cores.as_ref().is_some_and(|p| p.contains(&id)) {
            Some('P')
        } else if e_cores.as_ref().is_some_and(|e| e.contains(&id)) {
            Some('E')
        } else {
            None
        };
        cpus.push(Cpu { id, core, package, l3: l3_index, rank, kind });
    }
    let mut packages: Vec<usize> = cpus.iter().map(|c| c.package).collect();
    packages.sort_unstable();
    packages.dedup();
    Topology { cpus, l3, packages: packages.len() }
}

impl Topology {
    /// One CPU per physical core, the lowest-numbered sibling.
    pub fn one_per_core(&self, within: &[usize]) -> Vec<usize> {
        self.cpus.iter().filter(|c| c.id == c.core && within.contains(&c.id)).map(|c| c.id).collect()
    }

    pub fn all(&self) -> Vec<usize> {
        self.cpus.iter().map(|c| c.id).collect()
    }

    pub fn has_smt(&self) -> bool {
        self.cpus.iter().any(|c| c.id != c.core)
    }

    /// The `n` best physical cores within `within`, by the firmware's ranking
    /// (ties to the lower number), with their SMT siblings when `smt`.
    pub fn best(&self, n: usize, within: &[usize], smt: bool) -> Vec<usize> {
        let mut cores: Vec<&Cpu> =
            self.cpus.iter().filter(|c| c.id == c.core && within.contains(&c.id)).collect();
        cores.sort_by_key(|c| (std::cmp::Reverse(c.rank.unwrap_or(0)), c.id));
        let chosen: Vec<usize> = cores.iter().take(n).map(|c| c.core).collect();
        let mut out: Vec<usize> = self
            .cpus
            .iter()
            .filter(|c| chosen.contains(&c.core) && within.contains(&c.id) && (smt || c.id == c.core))
            .map(|c| c.id)
            .collect();
        out.sort_unstable();
        out
    }

    /// The choices worth one click on this machine, and only those: a single
    /// L3 group offers no "one group", a machine without SMT no "one per
    /// core".
    pub fn presets(&self) -> Vec<Preset> {
        let mut out = Vec::new();
        let biggest = self.l3.iter().filter_map(|g| size_kib(g.size.as_deref())).max();
        let uneven = self.l3.iter().filter_map(|g| size_kib(g.size.as_deref())).min() != biggest;
        if self.l3.len() > 1 {
            for (i, g) in self.l3.iter().enumerate() {
                let vcache = uneven && size_kib(g.size.as_deref()) == biggest;
                let size = g.size.as_deref().map(|s| format!(", {s} L3")).unwrap_or_default();
                let tag = if vcache { " (the larger cache)" } else { "" };
                out.push(Preset { label: format!("L3 group {i}{size}{tag}"), cpus: g.cpus.clone() });
            }
        }
        if self.has_smt() {
            out.push(Preset { label: "one thread per core".into(), cpus: self.one_per_core(&self.all()) });
            if self.l3.len() > 1 {
                for (i, g) in self.l3.iter().enumerate() {
                    out.push(Preset {
                        label: format!("L3 group {i}, one thread per core"),
                        cpus: self.one_per_core(&g.cpus),
                    });
                }
            }
        }
        let p: Vec<usize> = self.cpus.iter().filter(|c| c.kind == Some('P')).map(|c| c.id).collect();
        if !p.is_empty() && p.len() < self.cpus.len() {
            out.push(Preset { label: "P-cores only".into(), cpus: p });
        }
        out
    }
}

impl Topology {
    /// A first try for this machine, and why — or `None` with the reason
    /// pinning is unlikely to help here.
    ///
    /// The order is the order of what costs a game most:
    /// - **E-cores**, on a hybrid Intel: a busy thread landing on one runs
    ///   at a fraction of the speed, so P-cores only.
    /// - **Cache size**, on an X3D: the group with the larger L3 is the one
    ///   AMD built for games.
    /// - **Which L3 group**, on any other chip with several: one group, so the
    ///   game's threads share a cache instead of crossing between groups —
    ///   the one whose best cores the firmware ranks highest, compared best
    ///   core first, because the busiest one or two threads (the main and
    ///   physics threads, typically) set the frame time.
    pub fn suggestion(&self) -> Result<(Preset, String), String> {
        let p: Vec<usize> = self.cpus.iter().filter(|c| c.kind == Some('P')).map(|c| c.id).collect();
        if !p.is_empty() && p.len() < self.cpus.len() {
            return Ok((
                Preset { label: "P-cores only".into(), cpus: p },
                "this chip has slower E-cores; keeping the game off them stops a busy thread landing on one".into(),
            ));
        }
        if self.l3.len() < 2 {
            return Err("one L3 group: the game's threads already share one cache, and pinning rarely helps".into());
        }
        let sizes: Vec<Option<u64>> = self.l3.iter().map(|g| size_kib(g.size.as_deref())).collect();
        let biggest = sizes.iter().flatten().max().copied();
        if sizes.iter().flatten().min().copied() != biggest
            && let Some(i) = sizes.iter().position(|s| *s == biggest)
        {
            let g = &self.l3[i];
            return Ok((
                Preset { label: format!("L3 group {i}"), cpus: g.cpus.clone() },
                format!(
                    "group {i} has the larger cache ({}), the one built for games",
                    g.size.as_deref().unwrap_or("?")
                ),
            ));
        }
        // Each group's physical cores, best first, compared best first.
        let ranks = |g: &L3| -> Vec<u32> {
            let mut r: Vec<u32> = self
                .cpus
                .iter()
                .filter(|c| c.id == c.core && g.cpus.contains(&c.id))
                .map(|c| c.rank.unwrap_or(0))
                .collect();
            r.sort_unstable_by(|a, b| b.cmp(a));
            r
        };
        let (i, g) = self
            .l3
            .iter()
            .enumerate()
            .max_by(|(ia, a), (ib, b)| ranks(a).cmp(&ranks(b)).then(ib.cmp(ia)))
            .expect("two or more groups");
        let shown = |g: &L3| ranks(g).iter().take(3).map(u32::to_string).collect::<Vec<_>>().join(", ");
        let others: Vec<String> =
            self.l3.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, o)| shown(o)).collect();
        let why = if ranks(g).iter().all(|r| *r == 0) {
            format!("one group keeps the game's threads on one cache; group {i} is as good as any here")
        } else {
            format!(
                "one group keeps the game's threads on one cache, and group {i}'s best cores rank highest \
                 ({} against {}), where the busiest threads will run",
                shown(g),
                others.join("; ")
            )
        };
        Ok((Preset { label: format!("L3 group {i}"), cpus: g.cpus.clone() }, why))
    }
}

/// `32768K` or `96M` as KiB, for comparing L3 sizes.
fn size_kib(size: Option<&str>) -> Option<u64> {
    let s = size?.trim();
    let (num, mult) = match s.chars().last()? {
        'K' => (&s[..s.len() - 1], 1),
        'M' => (&s[..s.len() - 1], 1024),
        _ => (s, 1),
    };
    num.parse::<u64>().ok().map(|n| n * mult)
}

/// Keep this thread, and so everything it starts from now on, on `cpus`.
///
/// **This thread, not the process:** Linux affinity is per thread, and a
/// child inherits the mask of the thread that forked it. stlx starts the
/// launch from the thread that calls this, which is the point; its window's
/// other threads stay where they were.
pub fn pin_this_thread(cpus: &[usize]) -> Result<(), String> {
    // SAFETY: a zeroed cpu_set_t is the empty set, CPU_SET writes within it
    // for any index below CPU_SETSIZE, and pid 0 is the calling thread.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for &c in cpus {
            if c >= libc::CPU_SETSIZE as usize {
                return Err(format!("CPU {c} is beyond what an affinity mask can hold"));
            }
            libc::CPU_SET(c, &mut set);
        }
        if libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4-core, 8-thread machine in two L3 groups — a small 5900X — written
    /// as sysfs would have it.
    fn two_ccds(name: &str, v_cache: bool) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("stlx-topo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let base = root.join("sys/devices/system/cpu");
        let w = |p: &std::path::Path, body: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w(&base.join("online"), "0-7\n");
        let ranks = [216, 171, 206, 186];
        for id in 0..8usize {
            let core = id % 4;
            let cpu = base.join(format!("cpu{id}"));
            w(&cpu.join("topology/thread_siblings_list"), &format!("{core},{}\n", core + 4));
            w(&cpu.join("topology/physical_package_id"), "0\n");
            w(&cpu.join("cache/index3/level"), "3\n");
            let group = if core < 2 { "0-1,4-5" } else { "2-3,6-7" };
            w(&cpu.join("cache/index3/shared_cpu_list"), &format!("{group}\n"));
            let size = if v_cache && core < 2 { "98304K" } else { "32768K" };
            w(&cpu.join("cache/index3/size"), &format!("{size}\n"));
            w(&cpu.join("acpi_cppc/highest_perf"), &format!("{}\n", ranks[core]));
        }
        root
    }

    #[test]
    fn lists_read_and_write_the_way_the_kernel_does() {
        assert_eq!(parse_list("0-5,12-17").unwrap().len(), 12);
        assert_eq!(parse_list(" 3, 1,2 ").unwrap(), [1, 2, 3]);
        assert_eq!(parse_list(""), None, "an empty mask is an error, never 'all'");
        assert_eq!(parse_list("5-2"), None);
        assert_eq!(parse_list("a"), None);
        assert_eq!(format_list(&[0, 1, 2, 3, 4, 5, 12, 13, 14, 15, 16, 17]), "0-5,12-17");
        assert_eq!(format_list(&[7, 3]), "3,7");
        assert_eq!(wine_topology(&[0, 1, 12]), "3:0,1,12");
    }

    #[test]
    fn the_l3_groups_are_the_ccds_and_the_presets_come_from_them() {
        let root = two_ccds("plain", false);
        let t = read_topology(&root);
        assert_eq!(t.cpus.len(), 8);
        assert_eq!(t.l3.len(), 2);
        assert_eq!(t.l3[0].cpus, [0, 1, 4, 5]);
        assert!(t.has_smt());
        assert_eq!(t.one_per_core(&t.all()), [0, 1, 2, 3]);
        let labels: Vec<String> = t.presets().into_iter().map(|p| p.label).collect();
        assert_eq!(
            labels,
            [
                "L3 group 0, 32768K L3",
                "L3 group 1, 32768K L3",
                "one thread per core",
                "L3 group 0, one thread per core",
                "L3 group 1, one thread per core"
            ]
        );
        // Best two cores by the firmware's ranking: core 0 (216) and core 2
        // (206) — across groups, because that is what was asked.
        assert_eq!(t.best(2, &t.all(), false), [0, 2]);
        assert_eq!(t.best(2, &t.all(), true), [0, 2, 4, 6]);
        assert_eq!(t.best(1, &t.l3[1].cpus, true), [2, 6], "within a group, the group's best");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_suggestion_follows_the_cache_then_the_best_cores() {
        // Ranks 216/171 in group 0 and 206/186 in group 1: group 0's best
        // core wins, though its average is lower.
        let root = two_ccds("suggest", false);
        let (pick, why) = read_topology(&root).suggestion().unwrap();
        assert_eq!(pick.cpus, [0, 1, 4, 5]);
        assert!(why.contains("216, 171 against 206, 186"), "{why}");
        let _ = std::fs::remove_dir_all(&root);

        let root = two_ccds("suggest-x3d", true);
        let (pick, why) = read_topology(&root).suggestion().unwrap();
        assert_eq!(pick.cpus, [0, 1, 4, 5]);
        assert!(why.contains("larger cache"), "{why}");
        let _ = std::fs::remove_dir_all(&root);

        assert!(Topology::default().suggestion().is_err(), "nothing to choose between");
    }

    #[test]
    fn the_v_cache_group_is_the_one_with_more_l3() {
        let root = two_ccds("x3d", true);
        let t = read_topology(&root);
        let presets = t.presets();
        assert!(presets[0].label.ends_with("(the larger cache)"), "{presets:?}");
        assert!(!presets[1].label.contains("larger"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn no_sysfs_is_an_empty_topology_not_a_panic() {
        let t = read_topology(Path::new("/nonexistent-stlx-root"));
        assert!(t.cpus.is_empty() && t.presets().is_empty());
    }

    #[test]
    fn this_machine_reads() {
        // Whatever it is: the real files parse, every CPU lands in a group
        // when there are groups, and pinning to all of them succeeds.
        let t = read_topology(Path::new("/"));
        if t.cpus.is_empty() {
            return;
        }
        if !t.l3.is_empty() {
            assert!(t.cpus.iter().all(|c| c.l3.is_some()));
        }
        let all = t.all();
        let worker = std::thread::spawn(move || pin_this_thread(&all));
        assert_eq!(worker.join().unwrap(), Ok(()));
    }
}
