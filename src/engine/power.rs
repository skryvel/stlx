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
    gamemode(input, &mut out);
    out
}

/// The program whose entire job is the settings above.
///
/// **Offered here rather than in Tools, because it is not a tool.** A tool runs
/// beside the game; gamemode goes in FRONT of it, and what it changes is the
/// governor and the GPU level this section has just finished reporting. Put it
/// anywhere else and it is a thing you have to already know about; put it here
/// and it is the answer to the row above it.
///
/// Attached only when `gamemoderun` is really on `PATH`, the same rule as the
/// `MANGOHUD=1` offer: an offer to run through something that is not installed
/// is a button that fails.
///
/// **What it will actually do is in a file, so the file is what gets read.**
/// The first version of this row said gamemode "would raise these while the
/// game runs", which was three kinds of wrong: vague about which, wrong about
/// the GPU — those optimisations are off unless somebody opts in — and a guess
/// where there was something to measure. It is not even the same key between
/// versions: the gamemode on this machine has `defaultgov` and
/// `igpu_desiredgov` and no `desiredgov` at all.
///
/// So the row says it is installed, the row under it says what its
/// configuration asks for, and neither claims an outcome.
fn gamemode(input: &LaunchInput, out: &mut Vec<Fact>) {
    // Skipped entirely when the section found nothing: an offer with no
    // context is an advertisement.
    if out.is_empty() {
        return;
    }
    // **Whether it is already in this launch is knowable, and from one place.**
    // `gamemoderun` is nine lines of shell whose entire content is
    // `LD_PRELOAD=libgamemodeauto.so.0` and then `exec` — read on this machine
    // rather than taken from documentation. So by the time stlx runs inside
    // `%command%` the wrapper has already replaced itself and there is nothing
    // in the chain to find; what is left, and what actually decides it, is the
    // variable. That makes this true however gamemode got there — a wrapper in
    // Steam's launch options, a desktop file, or somebody's shell.
    let preloaded = input
        .env
        .get("LD_PRELOAD")
        .is_some_and(|v| v.contains("libgamemodeauto"));

    if preloaded {
        // No offer: it is already on, and a button saying "run this through
        // gamemoderun" beside a row saying it already does is the sort of
        // thing that makes somebody press it twice.
        out.push(Fact::plain(
            "gamemode",
            "in this launch — libgamemodeauto is preloaded, so it will be asked for",
        ));
    } else {
        let Some(found) = on_path(input, "gamemoderun") else { return };
        out.push(Fact {
            wrapper: Some("gamemoderun".to_string()),
            ..Fact::plain("gamemode", format!("not in this launch; installed at {found}"))
        });
    }

    match gamemode_config(input) {
        Some((file, settings)) => out.push(Fact {
            path: Some(file.clone()),
            ..Fact::plain("gamemode asks for", format!("{}   ({file})", settings.join(", ")))
        }),
        // A place, which the window turns into "create it and open it". Named
        // rather than left silent, because "gamemode is installed and does
        // whatever it does" is the question this section is trying to answer.
        None => {
            if let Some(home) = input.env.get("HOME").filter(|h| !h.is_empty()) {
                out.push(Fact::at(
                    "gamemode config (none yet)",
                    format!("{}/.config/gamemode.ini", home.trim_end_matches('/')),
                ));
            }
        }
    }
}

/// The gamemode configuration in force, and where it came from.
///
/// The files gamemode itself looks in, in its own order — read out of the
/// daemon rather than from documentation: `/usr/share/gamemode`, then
/// `$XDG_CONFIG_HOME` (or `~/.config`), then `/etc`. The last one found wins,
/// which is why this walks the list rather than stopping at the first.
///
/// Section headings are dropped and the settings reported as written. Which
/// section a key lives in is gamemode's business; what a reader wants is "what
/// has somebody asked for", and `renice=8` says that whichever heading it sits
/// under.
fn gamemode_config(input: &LaunchInput) -> Option<(String, Vec<String>)> {
    let home = input.env.get("HOME").cloned().unwrap_or_default();
    let config_home = input
        .env
        .get("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("{}/.config", home.trim_end_matches('/')));

    let mut found = None;
    for dir in ["/usr/share/gamemode".to_string(), config_home, "/etc".to_string()] {
        let path = format!("{dir}/gamemode.ini");
        let Some(text) = read(input, &path) else { continue };
        let settings: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with([';', '#', '[']))
            .map(str::to_string)
            .collect();
        found = Some((path, settings));
    }
    found
}

/// The first match on the launch's own `PATH`.
///
/// The launch's, not this process's: a game started under Flatpak or through a
/// wrapper has a different one, and what matters is whether the program will
/// be found when the command runs.
fn on_path(input: &LaunchInput, program: &str) -> Option<String> {
    input
        .env
        .get("PATH")?
        .split(':')
        .filter(|d| !d.is_empty() && d.starts_with('/'))
        .map(|d| format!("{d}/{program}"))
        .find(|p| input.resolve(p).is_file())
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
    read_at(&input.fs_root, path)
}

fn read_at(root: &std::path::Path, path: &str) -> Option<String> {
    std::fs::read_to_string(root.join(path.trim_start_matches('/')))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The settings that something else may have changed since the launch began.
///
/// **The reason the report records a baseline at all.** gamemode raises the
/// governor when the game starts and puts it back when it ends, and by the
/// time anybody looks there is nothing left to see — so this reads the same
/// files WHILE the game runs, and the two together are the only way to know
/// whether anything actually did what it said it would.
///
/// Only the ones that move. Disk schedulers and SMT do not change under a
/// game, and a list of unchanging rows would bury the three that do.
pub fn live(root: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut add = |what: &str, path: &str| {
        if let Some(v) = read_at(root, path) {
            out.push((what.to_string(), v));
        }
    };
    add("governor", "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor");
    add(
        "energy preference",
        "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference",
    );
    add("boost", "/sys/devices/system/cpu/cpufreq/boost");
    add("platform profile", "/sys/firmware/acpi/platform_profile");

    // Whichever cards exist, found the same way the GPU section finds them —
    // by asking sysfs rather than by assuming card0.
    if let Ok(entries) = std::fs::read_dir(root.join("sys/class/drm")) {
        let mut cards: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter(|n| n.starts_with("card") && !n.contains('-'))
            .collect();
        cards.sort();
        for card in cards {
            let path = format!("/sys/class/drm/{card}/device/power_dpm_force_performance_level");
            if let Some(v) = read_at(root, &path) {
                // The workload profile beside the level: amdgpu marks the
                // live one with `*` in a table of all of them.
                let profile = read_at(root, &format!("/sys/class/drm/{card}/device/pp_power_profile_mode"))
                    .and_then(|t| current_profile(&t));
                let shown = match profile {
                    Some(p) => format!("dpm {v}, {p}"),
                    None => format!("dpm {v}"),
                };
                out.push((card, shown));
            }
        }
    }
    // Shown, not offered: which scheduler the kernel runs is a diagnosis
    // ("is scx_lavd loaded right now?"), and sched_ext can change under a
    // running game, which is why it is read live.
    if let Some(s) = kernel_scheduler(root) {
        out.push(("scheduler".to_string(), s));
    }
    out
}

/// The row amdgpu marks with `*` in `pp_power_profile_mode`, by name:
/// `1 3D_FULL_SCREEN*:` and `  1 3D_FULL_SCREEN *` both give `3D_FULL_SCREEN`.
fn current_profile(table: &str) -> Option<String> {
    table.lines().find(|l| l.contains('*')).and_then(|l| {
        l.split(|c: char| c.is_whitespace() || c == '*' || c == ':')
            .find(|w| !w.is_empty() && w.chars().any(|c| c.is_ascii_alphabetic()))
            .map(str::to_string)
    })
}

/// The CPU scheduler: a sched_ext one by name when loaded, else the
/// built-in one, named BORE when the kernel was patched for it.
fn kernel_scheduler(root: &std::path::Path) -> Option<String> {
    match read_at(root, "/sys/kernel/sched_ext/state").as_deref() {
        Some("enabled") => {
            Some(read_at(root, "/sys/kernel/sched_ext/root/ops").unwrap_or_else(|| "sched_ext".to_string()))
        }
        Some(_) | None if root.join("proc/sys/kernel/sched_bore").exists() => Some("BORE".to_string()),
        Some(_) => Some("EEVDF (built in)".to_string()),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::GraphicsCard;

    #[test]
    fn the_starred_gpu_profile_is_the_live_one() {
        let table = "PROFILE_INDEX(NAME) CLOCK_TYPE(NAME) FPS MinActiveFreqType\n 0 BOOTUP_DEFAULT :\n 1 3D_FULL_SCREEN*:\n 0(GFXCLK) 0\n 4 VR :";
        assert_eq!(current_profile(table).as_deref(), Some("3D_FULL_SCREEN"));
        assert_eq!(current_profile("  0 BOOTUP_DEFAULT\n  5 VR *\n").as_deref(), Some("VR"));
        assert_eq!(current_profile("no star"), None);
    }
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
    fn gamemode_is_offered_beside_the_settings_it_would_change() {
        // Not in Tools: gamemode goes in FRONT of the game rather than beside
        // it, and what it changes is the governor this section just reported.
        let root = scratch("gamemode");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());

        let offer = find(&inspect(&i, &Graphics::default(), &[]), "gamemode").clone();
        assert_eq!(offer.wrapper.as_deref(), Some("gamemoderun"));
    }

    #[test]
    fn what_gamemode_asks_for_is_read_rather_than_claimed() {
        // The row used to say gamemode "would raise these while the game
        // runs", which was vague about which, wrong about the GPU, and a guess
        // where there was a file. It is not even the same key between
        // versions — the gamemode measured here has `defaultgov` and no
        // `desiredgov`.
        let root = scratch("gm-config");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");
        put(
            root.as_path(),
            "/etc/gamemode.ini",
            "; a comment\n[general]\nsoftrealtime=auto\nrenice=8\n\n[cpu]\npin_cores=true",
        );

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());
        i.env.insert("HOME".to_string(), "/home/me".to_string());

        let facts = inspect(&i, &Graphics::default(), &[]);
        assert_eq!(
            find(&facts, "gamemode").detail,
            "not in this launch; installed at /usr/bin/gamemoderun"
        );

        let asks = find(&facts, "gamemode asks for");
        assert!(
            asks.detail.starts_with("softrealtime=auto, renice=8, pin_cores=true"),
            "as written, comments and headings dropped: {}",
            asks.detail
        );
        assert_eq!(asks.path.as_deref(), Some("/etc/gamemode.ini"), "and it can be opened");
    }

    #[test]
    fn the_last_config_gamemode_reads_is_the_one_reported() {
        // Its own order, read out of the daemon: /usr/share, then the config
        // home, then /etc. Stopping at the first would report a distribution
        // default over somebody's own file.
        let root = scratch("gm-order");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");
        put(root.as_path(), "/usr/share/gamemode/gamemode.ini", "renice=0");
        put(root.as_path(), "/etc/gamemode.ini", "renice=8");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());
        i.env.insert("HOME".to_string(), "/home/me".to_string());

        let asks = find(&inspect(&i, &Graphics::default(), &[]), "gamemode asks for").clone();
        assert!(asks.detail.starts_with("renice=8"), "{}", asks.detail);
    }

    #[test]
    fn with_no_config_anywhere_the_place_for_one_is_named() {
        // "gamemode is installed and does whatever it does" is the question
        // this section is trying to answer, so silence is the wrong answer.
        let root = scratch("gm-none");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());
        i.env.insert("HOME".to_string(), "/home/me".to_string());

        let place = find(&inspect(&i, &Graphics::default(), &[]), "gamemode config (none yet)").clone();
        assert_eq!(place.path.as_deref(), Some("/home/me/.config/gamemode.ini"));
    }

    #[test]
    fn gamemode_already_in_the_launch_is_reported_rather_than_offered() {
        // `gamemoderun` is nine lines of shell that set LD_PRELOAD and `exec`,
        // so by the time stlx runs there is nothing left in the chain to find
        // — the variable is what is there and what actually decides it. Which
        // also makes this right when gamemode arrived some other way.
        let root = scratch("gm-on");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());
        i.env.insert("LD_PRELOAD".to_string(), "libgamemodeauto.so.0:libsomething.so".to_string());

        let gm = find(&inspect(&i, &Graphics::default(), &[]), "gamemode").clone();
        assert!(gm.detail.starts_with("in this launch"), "{}", gm.detail);
        assert!(
            gm.wrapper.is_none(),
            "offering to add what is already there is how somebody adds it twice"
        );
    }

    #[test]
    fn some_other_preload_is_not_gamemode() {
        let root = scratch("gm-otherpreload");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());
        i.env.insert("LD_PRELOAD".to_string(), "/usr/lib/libmangohud.so".to_string());

        let gm = find(&inspect(&i, &Graphics::default(), &[]), "gamemode").clone();
        assert_eq!(gm.wrapper.as_deref(), Some("gamemoderun"), "still an offer");
    }

    #[test]
    fn gamemode_that_is_not_installed_is_not_offered() {
        // The same rule as the MANGOHUD=1 offer: a button that runs something
        // absent is worse than no button.
        let root = scratch("nogamemode");
        cpufreq(&root, "amd-pstate-epp", "powersave");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());

        let facts = inspect(&i, &Graphics::default(), &[]);
        assert!(facts.iter().all(|f| f.what != "gamemode"), "{facts:?}");
    }

    #[test]
    fn an_offer_with_no_section_to_sit_in_is_not_made() {
        // On a machine with no cpufreq the section is empty, and a lone row
        // saying "gamemode is installed" is an advertisement rather than an
        // answer to anything.
        let root = scratch("advert");
        put(root.as_path(), "/usr/bin/gamemoderun", "#!/bin/sh");

        let mut i = input(&root);
        i.env.insert("PATH".to_string(), "/usr/bin".to_string());

        assert!(inspect(&i, &Graphics::default(), &[]).is_empty());
    }

    #[test]
    fn the_live_reading_is_the_same_files_the_baseline_came_from() {
        // One reading never answers "did gamemode do anything", because
        // whatever it changed it also changes back. The pair does.
        let root = scratch("live");
        cpufreq(&root, "amd-pstate-epp", "powersave");
        put(root.as_path(), "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference", "power");
        put(root.as_path(), "/sys/class/drm/card1/device/power_dpm_force_performance_level", "auto");
        // Not a card: a connector, which shares the directory.
        put(root.as_path(), "/sys/class/drm/card1-DP-1/status", "connected");

        let before = live(&root);
        assert_eq!(
            before,
            vec![
                ("governor".to_string(), "powersave".to_string()),
                ("energy preference".to_string(), "power".to_string()),
                ("card1".to_string(), "dpm auto".to_string()),
            ],
            "connectors are not cards"
        );

        // Something raises them while the game runs.
        put(root.as_path(), "/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference", "performance");
        put(root.as_path(), "/sys/class/drm/card1/device/power_dpm_force_performance_level", "high");

        let during = live(&root);
        assert_ne!(before, during, "the whole point is that this can differ");
        assert_eq!(during[1].1, "performance");
        assert_eq!(during[2].1, "dpm high");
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
