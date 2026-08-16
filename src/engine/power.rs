//! What the machine is set to do about speed, at the moment of the launch.
//!
//! A baseline, and it is the point. Something else may change all of this the
//! instant the game starts — gamemode raises the governor, a laptop's daemon
//! lowers it when the lid warms up — and none of that is legible afterwards
//! without knowing what it started from. A report that says "powersave, EPP
//! power" is the difference between "this game stutters" and "this machine was
//! asked to be quiet".
//!
//! **Every value is a file, read verbatim.** Nothing here is a benchmark or a
//! recommendation of a number to type; it is a list of what the kernel says,
//! with a warning on the two or three settings that have a known cost. Which
//! also means it stays right when the drivers change under it.

use crate::engine::input::LaunchInput;
use crate::snapshot::{Fact, Filesystem, Graphics};

/// Variables that change what any of this means for the launch.
pub const OVERRIDES: &[&str] = &["POWER_PROFILE", "STEAM_GAMESCOPE_TDP", "GAMEMODERUNEXEC"];

pub fn inspect(input: &LaunchInput, graphics: &Graphics, filesystems: &[Filesystem]) -> Vec<Fact> {
    let mut out = Vec::new();
    cpu(input, &mut out);
    gpu(input, graphics, &mut out);
    disks(input, filesystems, &mut out);
    out
}

/// The scaling governor, the driver behind it, and how hard it is being asked
/// to save power.
fn cpu(input: &LaunchInput, out: &mut Vec<Fact>) {
    let driver = read(input, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver");
    let governor = read(input, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");

    if let Some(governor) = &governor {
        // **`powersave` means two different things and only one of them is
        // bad.** Under `intel_pstate` or `amd-pstate-epp` it is the ordinary
        // mode — the driver picks frequencies itself and the energy preference
        // below is what actually decides how eagerly. Under the old
        // `acpi-cpufreq` it really is the slow one. Warning on the word alone
        // would be wrong on most current machines, which is exactly how people
        // learn to ignore warnings.
        let pstate = driver.as_deref().is_some_and(|d| d.contains("pstate"));
        let slow = governor == "powersave" && !pstate;
        out.push(Fact {
            concern: slow.then(|| {
                "With this driver, `powersave` really does hold the clocks down — it is not \
                 the modern pstate meaning of the word. Under load that shows up as frame \
                 pacing that never settles rather than as a low average."
                    .to_string()
            }),
            ..Fact::plain(
                "governor",
                match &driver {
                    Some(d) => format!("{governor}  (driver: {d})"),
                    None => governor.clone(),
                },
            )
        });
    }

    // The one that decides how a pstate driver behaves, and the one nobody
    // looks at. `power` is its most conservative setting.
    if let Some(epp) =
        read(input, "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference")
    {
        let quiet = epp == "power";
        out.push(Fact {
            concern: quiet.then(|| {
                "`power` is the most power-saving of the energy preferences, so the CPU is \
                 slow to raise its clocks even though the governor looks normal. \
                 `balance_performance` or `performance` is what a game wants; this is the \
                 setting most likely to be costing frames without anything saying so."
                    .to_string()
            }),
            ..Fact::plain("energy preference", epp)
        });
    }

    if let Some(boost) = read(input, "/sys/devices/system/cpu/cpufreq/boost") {
        let off = boost == "0";
        out.push(Fact {
            concern: off.then(|| {
                "Boost is off, so no core will go above its base clock. Games are usually \
                 limited by one thread going as fast as it can, which is precisely what \
                 this caps."
                    .to_string()
            }),
            ..Fact::plain("boost", if off { "off" } else { "on" })
        });
    }

    // Reported without an opinion: turning SMT off is a deliberate choice
    // people make for security or for latency, and both are defensible.
    if let Some(smt) = read(input, "/sys/devices/system/cpu/smt/control") {
        out.push(Fact::plain("smt", smt));
    }

    if let Some(profile) = read(input, "/sys/firmware/acpi/platform_profile") {
        out.push(Fact::plain("platform profile", profile));
    }
}

/// What the graphics card has been told about its own clocks.
///
/// Over the cards the GPU section already found, rather than a fresh scan —
/// one place decides what counts as a card on this machine.
fn gpu(input: &LaunchInput, graphics: &Graphics, out: &mut Vec<Fact>) {
    for card in &graphics.cards {
        let path =
            format!("/sys/class/drm/{}/device/power_dpm_force_performance_level", card.card);
        let Some(level) = read(input, &path) else { continue };
        // `auto` and `high` are both fine; `low` is a clamp somebody applied.
        let clamped = level == "low";
        out.push(Fact {
            concern: clamped.then(|| {
                "This card is forced to its lowest clocks, which is a setting rather than a \
                 state — something set it and nothing resets it at reboot on most systems."
                    .to_string()
            }),
            ..Fact::plain(&card.card, format!("dpm {level}"))
        });
    }
}

/// The I/O scheduler on the hardware the game is actually stored on.
///
/// **Followed down through `slaves`, because the mount is rarely the disk.**
/// A game on LUKS over LVM is three device-mapper layers deep, and every one
/// of them reports `none` for its scheduler because dm does not have one. The
/// answer is at the bottom, and a partition keeps its queue on the disk above
/// it — so this walks down to the leaves and then up one if it has to.
fn disks(input: &LaunchInput, filesystems: &[Filesystem], out: &mut Vec<Fact>) {
    let mut seen: Vec<String> = Vec::new();

    for fs in filesystems {
        let Some(source) = fs.source.as_deref().and_then(|s| s.strip_prefix("/dev/")) else {
            continue;
        };
        for disk in leaves(input, source) {
            if seen.contains(&disk) {
                continue;
            }
            seen.push(disk.clone());

            let Some(scheduler) = queue(input, &disk, "scheduler") else { continue };
            // `[bfq] mq-deadline none` — the chosen one is the bracketed one.
            let chosen = scheduler
                .split_whitespace()
                .find(|s| s.starts_with('['))
                .map(|s| s.trim_matches(['[', ']']).to_string())
                .unwrap_or(scheduler);
            let kind = match queue(input, &disk, "rotational").as_deref() {
                Some("1") => "spinning",
                Some("0") => "solid state",
                _ => "",
            };
            out.push(Fact::plain(
                &format!("{disk} ({})", fs.what),
                if kind.is_empty() {
                    chosen
                } else {
                    format!("{chosen}  ({kind})")
                },
            ));
        }
    }
}

/// The real block devices under a device-mapper name, or the name itself.
fn leaves(input: &LaunchInput, name: &str) -> Vec<String> {
    let dir = format!("/sys/class/block/{name}/slaves");
    let Ok(entries) = std::fs::read_dir(input.resolve(&dir)) else {
        return vec![name.to_string()];
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    if names.is_empty() {
        return vec![name.to_string()];
    }
    names.sort();
    // Recursive, because dm stacks: LUKS on LVM on a partition.
    names.iter().flat_map(|n| leaves(input, n)).collect()
}

/// A queue attribute, on the device or on the disk it is a partition of.
fn queue(input: &LaunchInput, name: &str, attr: &str) -> Option<String> {
    read(input, &format!("/sys/class/block/{name}/queue/{attr}"))
        .or_else(|| read(input, &format!("/sys/class/block/{name}/../queue/{attr}")))
}

fn read(input: &LaunchInput, path: &str) -> Option<String> {
    std::fs::read_to_string(input.resolve(path))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::GraphicsCard;
    use std::path::{Path, PathBuf};

    fn scratch(label: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stlx-power-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn put(root: &Path, path: &str, text: &str) {
        let full = root.join(path.trim_start_matches('/'));
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, format!("{text}\n")).unwrap();
    }

    fn input(root: &Path) -> LaunchInput {
        let mut i = LaunchInput::from_process(Vec::new(), true);
        i.env.clear();
        i.fs_root = root.to_path_buf();
        i
    }

    fn cpufreq(root: &Path, driver: &str, governor: &str) {
        put(root, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_driver", driver);
        put(root, "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor", governor);
    }

    fn find<'a>(facts: &'a [Fact], what: &str) -> &'a Fact {
        facts.iter().find(|f| f.what == what).unwrap_or_else(|| panic!("no {what} in {facts:?}"))
    }

    #[test]
    fn powersave_under_a_pstate_driver_is_not_a_problem() {
        // The trap. `powersave` is the ordinary mode for intel_pstate and
        // amd-pstate-epp, and warning on the word would be wrong on nearly
        // every current machine — which is how people learn to ignore orange.
        let root = scratch("pstate");
        cpufreq(&root, "amd-pstate-epp", "powersave");

        let facts = inspect(&input(&root), &Graphics::default(), &[]);
        let governor = find(&facts, "governor");
        assert!(governor.detail.contains("amd-pstate-epp"), "{}", governor.detail);
        assert!(governor.concern.is_none(), "pstate powersave is normal");
    }

    #[test]
    fn powersave_under_the_old_driver_is() {
        let root = scratch("acpi");
        cpufreq(&root, "acpi-cpufreq", "powersave");

        let facts = inspect(&input(&root), &Graphics::default(), &[]);
        assert!(find(&facts, "governor").concern.is_some());
    }

    #[test]
    fn the_energy_preference_is_the_setting_nobody_looks_at() {
        // Measured on a real machine: governor `powersave`, driver
        // `amd-pstate-epp`, preference `power`. Everything looks ordinary and
        // the last one is costing frames.
        let root = scratch("epp");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference", "power");

        let facts = inspect(&input(&root), &Graphics::default(), &[]);
        assert!(find(&facts, "governor").concern.is_none());
        assert!(
            find(&facts, "energy preference").concern.is_some(),
            "`power` is the most power-saving preference and nothing else says so"
        );
    }

    #[test]
    fn a_performance_preference_is_left_alone() {
        let root = scratch("epp-perf");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference", "performance");

        let facts = inspect(&input(&root), &Graphics::default(), &[]);
        assert!(find(&facts, "energy preference").concern.is_none());
    }

    #[test]
    fn boost_off_is_worth_saying() {
        let root = scratch("boost");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/sys/devices/system/cpu/cpufreq/boost", "0");

        let facts = inspect(&input(&root), &Graphics::default(), &[]);
        let boost = find(&facts, "boost");
        assert_eq!(boost.detail, "off");
        assert!(boost.concern.is_some());
    }

    #[test]
    fn a_card_clamped_low_says_that_something_set_it() {
        let root = scratch("dpm");
        put(root.as_path(), "/sys/class/drm/card1/device/power_dpm_force_performance_level", "low");
        let graphics = Graphics {
            cards: vec![GraphicsCard {
                card: "card1".to_string(),
                driver: Some("amdgpu".to_string()),
                pci_id: None,
                name: None,
            }],
            mesa_workarounds: Vec::new(),
        };

        let facts = inspect(&input(&root), &graphics, &[]);
        let card = find(&facts, "card1");
        assert_eq!(card.detail, "dpm low");
        assert!(card.concern.is_some());
    }

    #[test]
    fn the_scheduler_comes_from_the_disk_under_three_layers_of_device_mapper() {
        // A game on LUKS over LVM over a partition: every dm layer reports
        // `none` because dm has no scheduler, and the answer is at the bottom.
        // The partition keeps its queue on the disk above it, which is the
        // other half of getting this wrong.
        let root = scratch("dm");
        put(root.as_path(), "/sys/class/block/dm-3/slaves/dm-1/.keep", "");
        put(root.as_path(), "/sys/class/block/dm-1/slaves/nvme0n1p2/.keep", "");
        put(root.as_path(), "/sys/class/block/nvme0n1/queue/scheduler", "[none] mq-deadline kyber bfq");
        put(root.as_path(), "/sys/class/block/nvme0n1/queue/rotational", "0");
        // The partition sits inside the disk, as sysfs really lays it out.
        std::fs::create_dir_all(root.join("sys/class/block/nvme0n1/nvme0n1p2")).unwrap();
        std::os::unix::fs::symlink(
            root.join("sys/class/block/nvme0n1/nvme0n1p2"),
            root.join("sys/class/block/nvme0n1p2"),
        )
        .unwrap();

        let fs = Filesystem {
            what: "game".to_string(),
            path: "/mnt/games/x".to_string(),
            mount_point: "/mnt/games".to_string(),
            fstype: "btrfs".to_string(),
            concern: None,
            available_bytes: None,
            total_bytes: None,
            source: Some("/dev/dm-3".to_string()),
        };

        let facts = inspect(&input(&root), &Graphics::default(), std::slice::from_ref(&fs));
        let disk = find(&facts, "nvme0n1p2 (game)");
        assert_eq!(disk.detail, "none  (solid state)", "the chosen one is the bracketed one");
    }

    #[test]
    fn a_machine_that_says_nothing_produces_nothing() {
        // No cpufreq at all — a VM, a container, an architecture without it.
        // Silence is the honest answer, not a row saying "unknown".
        let root = scratch("bare");
        std::fs::create_dir_all(&root).unwrap();
        assert!(inspect(&input(&root), &Graphics::default(), &[]).is_empty());
    }
}
