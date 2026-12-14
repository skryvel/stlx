//! What the kernel offers a Windows game, and what it does not.
//!
//! The launch cannot say any of this — it is a property of the machine — but
//! it decides whether Proton's synchronisation primitives work at all, and
//! "fsync silently fell back" is the sort of thing that shows up as stutter
//! rather than as an error.
//!
//! **Same rule as storage: only facts with a known failure mode.** Reading a
//! kernel version and printing it is easy and worthless; saying that this
//! kernel is too old for the syscall Proton wants is the useful part. Anything
//! else is reported plainly with no opinion attached.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, Fact};

/// `futex_waitv` landed in 5.16, and it is what modern Proton's fsync uses.
///
/// Older Proton used an out-of-tree `FUTEX_WAIT_MULTIPLE` patch, which is why
/// distro kernels once advertised "fsync support" as a feature. That patch is
/// unknowable from here — there is no flag for it — so this reports the
/// upstream syscall only, and says so rather than implying a verdict on
/// patched kernels.
const FUTEX_WAITV_SINCE: (u32, u32) = (5, 16);

pub fn inspect(input: &LaunchInput) -> (Vec<Fact>, Vec<EngineError>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();

    let release = read_trimmed(input, "/proc/sys/kernel/osrelease");
    match &release {
        Some(r) => out.push(Fact::plain("kernel", r)),
        None => errors.push(EngineError::new("kernel", "no /proc/sys/kernel/osrelease")),
    }

    if let Some(version) = release.as_deref().and_then(parse_version) {
        let ok = version >= FUTEX_WAITV_SINCE;
        out.push(Fact {
            what: "fsync".to_string(),
            detail: if ok {
                "futex_waitv is available".to_string()
            } else {
                format!("kernel {}.{} has no futex_waitv", version.0, version.1)
            },
            concern: (!ok).then(|| {
                "Proton's fsync needs futex_waitv, added in 5.16. On an unpatched kernel \
                 it falls back to esync, which is slower — and silently, so this shows up \
                 as stutter rather than as an error."
                    .to_string()
            }),
            offer: None,
            path: None,
            example: None,
            wrapper: None,
            docs: None,
        });
    }

    out.extend(cmdline(input));

    out.push(ntsync(input));

    if let Some(fact) = open_files(input) {
        out.push(fact);
    }

    (out, errors)
}

/// The newer in-kernel Windows synchronisation primitive.
///
/// Presence is not enough: the node ships root-only on some setups, and a
/// device wine cannot open is the same as no device — except that everything
/// says you have it. So this reports access, not existence.
fn ntsync(input: &LaunchInput) -> Fact {
    let path = input.resolve("/dev/ntsync");
    if !path.exists() {
        return Fact::plain("ntsync", "absent (kernel 6.14+, and optional)");
    }

    match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
        Ok(_) => Fact::plain("ntsync", "present and usable"),
        Err(e) => Fact {
            what: "ntsync".to_string(),
            detail: format!("present but not openable: {e}"),
            concern: Some(
                "The device exists, so tools will report ntsync as supported, but wine \
                 cannot open it. Usually a permissions problem — the udev rule that makes \
                 /dev/ntsync world-accessible is missing."
                    .to_string(),
            ),
            offer: None,
            path: None,
            example: None,
            wrapper: None,
            docs: None,
        },
    }
}

/// esync's cost is file descriptors — one per synchronisation object.
///
/// A game can want tens of thousands. The old 4096 default is a documented way
/// to make esync fail, and it fails as a crash partway into a level rather
/// than as anything that names a limit.
fn open_files(input: &LaunchInput) -> Option<Fact> {
    let text = std::fs::read_to_string(input.resolve("/proc/self/limits")).ok()?;
    let line = text.lines().find(|l| l.starts_with("Max open files"))?;
    let mut fields = line.split_whitespace().skip(3);
    let soft = fields.next()?.to_string();
    let hard = fields.next()?.to_string();

    let low = hard.parse::<u64>().is_ok_and(|h| h < 4096);
    Some(Fact {
        what: "open files".to_string(),
        detail: format!("{soft} soft, {hard} hard"),
        concern: low.then(|| {
            "esync needs one file descriptor per synchronisation object and a game can \
             want tens of thousands. This limit is low enough to break it, and it breaks \
             as a crash partway in rather than as anything that mentions a limit."
                .to_string()
        }),
        offer: None,
        path: None,
        example: None,
        wrapper: None,
        docs: None,
    })
}

fn read_trimmed(input: &LaunchInput, path: &str) -> Option<String> {
    let text = std::fs::read_to_string(input.resolve(path)).ok()?;
    let trimmed = text.trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// `6.14.2-arch1-1` becomes `(6, 14)`.
fn parse_version(release: &str) -> Option<(u32, u32)> {
    let mut parts = release.split(['.', '-']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// Kernel command-line parameters that change how a game runs.
///
/// **A name table, and flagged as one.** Nothing on the machine says which
/// parameters matter to a game; these are the ones with a known effect, and
/// everything else on the line is passed over.
///
/// The middle column is what it does, in the terms somebody debugging would
/// want. The last is set only where there is a failure mode, per the rule that
/// a warning with no consequence behind it is noise.
const PARAMETERS: &[(&str, &str, Option<&str>)] = &[
    ("amdgpu.ppfeaturemask", "unlocks the GPU's power and clock controls", None),
    ("amdgpu.dcdebugmask", "display workarounds, PSR among them", None),
    ("amd_pstate", "which CPU scaling driver runs", None),
    (
        "split_lock_detect",
        "what the kernel does about a split lock",
        Some(
            "A game that takes split locks is stalled hard while this is on, and it shows \
             up as periodic hitching rather than as an error anywhere.",
        ),
    ),
    ("mitigations", "CPU vulnerability mitigations", None),
    ("preempt", "kernel preemption model", None),
    ("threadirqs", "interrupt handlers in threads", None),
    ("nvidia_drm.modeset", "NVIDIA kernel modesetting", NVIDIA_MODESET),
    ("nvidia-drm.modeset", "NVIDIA kernel modesetting", NVIDIA_MODESET),
    ("nvidia.NVreg_PreserveVideoMemoryAllocations", "keeps VRAM across suspend", None),
    (
        "clearcpuid",
        "hides CPU features from everything",
        Some(
            "Whatever is hidden here is hidden from the game too. A cleared bit that a game \
             or its anti-cheat expects is a crash with nothing pointing at the cause.",
        ),
    ),
    ("amdgpu.si_support", "amdgpu claiming older GCN cards", None),
    ("amdgpu.cik_support", "amdgpu claiming older GCN cards", None),
    ("radeon.si_support", "radeon claiming older GCN cards", None),
    ("radeon.cik_support", "radeon claiming older GCN cards", None),
    ("iommu", "IO memory management", None),
    ("amd_iommu", "IO memory management", None),
    ("intel_iommu", "IO memory management", None),
    ("pcie_aspm", "PCIe power saving", None),
];

const NVIDIA_MODESET: Option<&str> = Some(
    "Wayland compositors need this on. With it off a session either does not start or falls \
     back to Xwayland, and the game sees the fallback rather than the driver.",
);

/// The gaming-relevant part of `/proc/cmdline`, and only that part.
///
/// **Selected, never dumped.** A real command line carries `root=UUID=…` and
/// `cryptdevice=UUID=…`: the identifiers of the disks this machine boots from.
/// A snapshot is built to be pasted into a bug report, and the anonymiser
/// cannot help here — its rules are made of paths and usernames, and nothing
/// tells it that a particular hex string names a filesystem. Reporting only
/// what is recognised is both the safe behaviour and the useful one.
fn cmdline(input: &LaunchInput) -> Vec<Fact> {
    let Ok(text) = std::fs::read_to_string(input.resolve("/proc/cmdline")) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let (name, value) = match token.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (token, None),
        };
        let Some((_, what, concern)) = PARAMETERS.iter().find(|(p, _, _)| *p == name) else {
            continue;
        };
        out.push(Fact {
            what: "boot option".to_string(),
            detail: match value {
                Some(v) => format!("{name}={v} — {what}"),
                None => format!("{name} — {what}"),
            },
            concern: concern.map(str::to_string),
            offer: None,
            path: None,
            example: None,
            wrapper: None,
            docs: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_from_the_shapes_distros_actually_ship() {
        assert_eq!(parse_version("7.1.6-arch1-1"), Some((7, 1)));
        assert_eq!(parse_version("6.1.0-18-amd64"), Some((6, 1)));
        assert_eq!(parse_version("5.15.0-91-generic"), Some((5, 15)));
        // SteamOS-style, and a bare one.
        assert_eq!(parse_version("6.11.11-valve10-1-neptune-611"), Some((6, 11)));
        assert_eq!(parse_version("6.14"), Some((6, 14)));
    }

    #[test]
    fn nonsense_yields_nothing_rather_than_a_guess() {
        // A version we cannot read means the fsync row is omitted, not that
        // fsync is declared broken (spec §5.1).
        assert_eq!(parse_version("unknown"), None);
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("6"), None);
    }

    #[test]
    fn the_futex_waitv_boundary_is_where_the_syscall_landed() {
        assert!((5, 16) >= FUTEX_WAITV_SINCE);
        assert!((6, 0) >= FUTEX_WAITV_SINCE);
        assert!(!((5, 15) >= FUTEX_WAITV_SINCE));
        // The comparison must be on the pair, not on the minor alone: 6.4 is
        // newer than 5.16 despite 4 < 16.
        assert!((6, 4) >= FUTEX_WAITV_SINCE);
    }

    #[test]
    fn a_fixture_without_proc_reports_what_it_could_not_read() {
        let input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        let (facts, errors) = inspect(&input);

        assert_eq!(errors.len(), 1, "the missing osrelease is worth saying");
        // ntsync is still answered: absent is a real answer.
        assert!(facts.iter().any(|f| f.what == "ntsync"));
        // And nothing claims a kernel version it never read.
        assert!(!facts.iter().any(|f| f.what == "fsync"));
    }
}

#[cfg(test)]
mod cmdline_tests {
    use super::*;

    /// Named per test: these run in parallel threads, and one shared
    /// directory means each one deletes the file another just wrote — which
    /// is exactly how two of these failed while the code was right.
    fn with_cmdline(label: &str, line: &str) -> Vec<Fact> {
        let root =
            std::env::temp_dir().join(format!("stlx-cmdline-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("proc")).unwrap();
        std::fs::write(root.join("proc/cmdline"), line).unwrap();

        let mut input = LaunchInput::from_fixture("tests/fixtures/slr-proton").unwrap();
        input.fs_root = root;
        cmdline(&input)
    }

    #[test]
    fn the_identifiers_on_a_real_boot_line_are_not_reported() {
        // The reason this selects rather than dumps. A real line carries the
        // UUIDs of the disks the machine boots from, and a snapshot is built
        // to be pasted — the anonymiser cannot save us here, because nothing
        // tells it that a hex string is a filesystem.
        let facts = with_cmdline(
            "uuids",
            "BOOT_IMAGE=/vmlinuz-linux root=UUID=aa03df2d-551f-4b6e-8ffd-a933357fd25d rw \
             cryptdevice=UUID=9917a8bf-32cc-4922-9bce-e5c40db90db7:cryptroot quiet \
             amd_pstate=active amdgpu.ppfeaturemask=0xffffffff",
        );
        let all = facts.iter().map(|f| f.detail.clone()).collect::<Vec<_>>().join("\n");

        assert!(!all.contains("aa03df2d"), "a disk UUID reached the report:\n{all}");
        assert!(!all.contains("cryptdevice"), "the crypt device reached it:\n{all}");
        assert!(!all.contains("BOOT_IMAGE"));

        assert!(all.contains("amdgpu.ppfeaturemask=0xffffffff"));
        assert!(all.contains("amd_pstate=active"));
        assert_eq!(facts.len(), 2, "only what is recognised");
    }

    #[test]
    fn only_the_ones_with_a_consequence_carry_a_warning() {
        let facts = with_cmdline("concerns", "amdgpu.ppfeaturemask=0xffffffff clearcpuid=514");
        let mask = facts.iter().find(|f| f.detail.contains("ppfeaturemask")).unwrap();
        let cleared = facts.iter().find(|f| f.detail.contains("clearcpuid")).unwrap();

        assert!(mask.concern.is_none(), "unlocking clocks breaks nothing by itself");
        assert!(cleared.concern.is_some(), "a hidden CPU feature is hidden from the game");
    }

    #[test]
    fn a_bare_flag_is_reported_without_inventing_a_value() {
        let facts = with_cmdline("bare", "threadirqs mitigations=off");
        assert!(facts.iter().any(|f| f.detail.starts_with("threadirqs —")));
        assert!(facts.iter().any(|f| f.detail.starts_with("mitigations=off —")));
    }
}
