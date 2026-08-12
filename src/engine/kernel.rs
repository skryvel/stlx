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
        });
    }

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
