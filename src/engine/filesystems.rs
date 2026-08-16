//! Which filesystem the game and its prefix actually live on.
//!
//! This exists because "my game is on my NTFS Windows drive" is behind a
//! recurring class of reports that look like Proton bugs and are not. A wine
//! prefix needs unix permissions, symlinks and case-sensitive lookups; NTFS,
//! exFAT and network mounts each fail at least one of those, and the symptom
//! surfaces much later as a game that will not start.
//!
//! `/proc/self/mountinfo` rather than `statfs`: it names the filesystem type
//! in text, needs no libc constant table to decode, and gives the mount point
//! as well — which is the thing someone can actually act on.

use crate::engine::input::LaunchInput;
use crate::snapshot::{EngineError, Filesystem};
use std::collections::BTreeMap;
use std::path::Path;

pub fn detect(input: &LaunchInput) -> (Vec<Filesystem>, Vec<EngineError>) {
    let targets = targets(&input.env);
    if targets.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mountinfo = input.resolve("/proc/self/mountinfo");
    let Ok(text) = std::fs::read_to_string(&mountinfo) else {
        return (
            Vec::new(),
            vec![EngineError::new(
                "filesystems",
                format!("could not read {}", mountinfo.display()),
            )],
        );
    };

    (classify(&parse(&text), targets, Some(input)), Vec::new())
}

/// What is worth locating, prefix first: it is the one that genuinely needs
/// unix semantics, so it is the one to read first.
///
/// The Steam install is here so that **every place the report names has a row**.
/// Without it, a library on one drive and Steam itself on another produced two
/// distinct locations in the paths and one line in this section, which reads as
/// a missing filesystem rather than one nobody looked for.
fn targets(env: &BTreeMap<String, String>) -> Vec<(&'static str, String)> {
    [
        ("prefix", "STEAM_COMPAT_DATA_PATH"),
        ("game", "STEAM_COMPAT_INSTALL_PATH"),
        ("steam", "STEAM_COMPAT_CLIENT_INSTALL_PATH"),
    ]
    .iter()
    .filter_map(|(what, key)| env.get(*key).map(|p| (*what, p.clone())))
    .collect()
}

fn classify(
    mounts: &[Mount],
    targets: Vec<(&'static str, String)>,
    input: Option<&LaunchInput>,
) -> Vec<Filesystem> {
    targets
        .into_iter()
        .filter_map(|(what, path)| {
            let mount = owner(mounts, &path)?;
            let (mount_point, fstype) = (&mount.point, &mount.fstype);
            // Measured through the launch's view of the filesystem, so a
            // fixture measures its own tree or nothing at all.
            let (available_bytes, total_bytes) = match input {
                Some(i) => space(&i.resolve(&path)),
                None => (None, None),
            };
            Some(Filesystem {
                what: what.to_string(),
                path,
                mount_point: mount_point.clone(),
                fstype: fstype.clone(),
                concern: concern(fstype).map(str::to_string),
                available_bytes,
                total_bytes,
                source: Some(mount.source.clone()).filter(|s| !s.is_empty()),
            })
        })
        .collect()
}

/// Mount points and their filesystem types, in mountinfo order.
///
/// A mountinfo line is `id parent major:minor root MOUNTPOINT options
/// [optional fields] - FSTYPE source superoptions`. Everything before the
/// standalone `-` is variable-length, so the separator is what makes this
/// parseable at all. Paths escape space, tab, newline and backslash as octal,
/// which is also why splitting on `" - "` is safe: a literal one cannot occur
/// inside a path field.
fn parse(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (before, after) = line.split_once(" - ")?;
            let mount_point = before.split(' ').nth(4)?;
            let mut tail = after.split(' ');
            let fstype = tail.next()?;
            // The device the filesystem lives on, which `major:minor` cannot
            // give: btrfs reports an anonymous number there.
            let source = tail.next().unwrap_or_default();
            Some(Mount {
                point: unescape(mount_point),
                fstype: fstype.to_string(),
                source: unescape(source),
            })
        })
        .collect()
}

/// One line of the mount table, in the three parts anything here needs.
struct Mount {
    point: String,
    fstype: String,
    source: String,
}

/// The mount a path lives on: the longest mount point it sits under.
///
/// `Path::starts_with` compares whole components, so `/mnt/extra` does not
/// claim a path on `/mnt/games` — which a string prefix would. On a
/// tie the LAST match wins, because a second mount at the same point overlays
/// the first.
fn owner<'a>(mounts: &'a [Mount], target: &str) -> Option<&'a Mount> {
    mounts
        .iter()
        .filter(|m| Path::new(target).starts_with(&m.point))
        .max_by_key(|m| m.point.len())
}

fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let octal: String = chars.clone().take(3).collect();
        match u8::from_str_radix(&octal, 8) {
            Ok(byte) => {
                out.push(byte as char);
                chars.nth(2);
            }
            // Not an escape after all; keep the backslash verbatim rather than
            // silently eating it.
            Err(_) => out.push('\\'),
        }
    }
    out
}

/// Why this filesystem is worth mentioning, or `None` if it is unremarkable.
///
/// Only filesystems with a KNOWN failure mode get text. Everything else is
/// reported by name and left alone: this is not a place to have opinions
/// about btrfs versus ext4.
fn concern(fstype: &str) -> Option<&'static str> {
    Some(match fstype {
        "ntfs" | "ntfs3" => {
            "NTFS has no unix permissions and no symlinks, both of which a wine prefix uses. \
             Games often install fine here and then fail in ways that look like Proton's fault."
        }
        // ntfs-3g and friends report as fuseblk, so the type alone cannot say
        // which. Naming the likely one beats claiming certainty.
        "fuseblk" => {
            "A FUSE block filesystem, most often ntfs-3g. If it is NTFS, the permission and \
             symlink caveats apply, and metadata operations are slow enough to be felt."
        }
        "vfat" | "exfat" | "msdos" => {
            "FAT-family: no permissions, no symlinks, and (on FAT32) no file over 4 GB. \
             A wine prefix cannot work properly here."
        }
        "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs" => {
            "A network filesystem. File locking and latency break wine's registry and save \
             handling intermittently, which is the hardest kind of failure to pin down."
        }
        "9p" | "virtiofs" => {
            "A VM share. Metadata is slow and file locking is partial; prefixes are unhappy here."
        }
        _ => return None,
    })
}

/// How much room is left where this launch writes.
///
/// **Available, not free.** `statvfs` reports both: `f_bfree` counts blocks
/// nobody is using, `f_bavail` counts the ones this user may actually have.
/// The difference is the reserve the filesystem keeps for root — typically 5%,
/// which on a 2 TB drive is 100 GB of space a game cannot write a byte into.
/// Reporting the larger number would promise room for a shader cache that will
/// fail to write.
///
/// Silent when the path is not there. A prefix that has never been created has
/// no filesystem to measure, and a made-up number is worse than no row.
fn space(path: &std::path::Path) -> (Option<u64>, Option<u64>) {
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return (None, None);
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a NUL-terminated C string that outlives the call,
    // and `stat` is a valid, fully owned statvfs for the kernel to fill in.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return (None, None);
    }

    // `f_frsize` is the fragment size, which is what the block counts are in;
    // `f_bsize` is the preferred I/O size and is NOT the same number.
    let unit = stat.f_frsize as u64;
    (
        Some(stat.f_bavail as u64 * unit),
        Some(stat.f_blocks as u64 * unit),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // SYNTHETIC, and deliberately so. The mount table readable from a test
    // is the test machine's, and a "recording" of it would assert whatever
    // that machine happens to be — while the case this section exists for,
    // a library on NTFS, is one no fixture here has. So the shapes that
    // matter are written out: a btrfs subvolume root, a similar-looking
    // sibling mount, an escaped space, and optional fields present on some
    // lines and absent on others.
    const SAMPLE: &str = "\
1349 1348 0:28 /@root / rw,relatime master:1 - btrfs /dev/dm-3 rw,subvol=/@root
1356 1349 0:24 / /proc rw,nosuid,nodev,noexec,relatime master:5 - proc proc rw
1500 1349 8:17 / /mnt/extra rw,relatime - ext4 /dev/sdb1 rw
1501 1349 8:33 / /mnt/games rw,relatime - ntfs3 /dev/sdc1 rw,uid=1000
1502 1349 8:49 / /mnt/my\\040drive rw,relatime - exfat /dev/sdd1 rw
1503 1349 8:65 / /home/user/games rw,relatime - nfs4 server:/games rw";

    #[test]
    fn a_path_belongs_to_its_longest_mount_point() {
        let mounts = parse(SAMPLE);
        let m = owner(&mounts, "/mnt/games/steam/steamapps/common/Hades").unwrap();
        let (mp, fs) = (&m.point, &m.fstype);
        assert_eq!(mp, "/mnt/games");
        assert_eq!(fs, "ntfs3");
    }

    #[test]
    fn a_similar_prefix_does_not_steal_the_path() {
        // The regression a string `starts_with` would introduce: /mnt/extra
        // is a prefix of the /mnt/games STRING but not of its PATH.
        let mounts = parse(SAMPLE);
        let mp = &owner(&mounts, "/mnt/games/anything").unwrap().point;
        assert_ne!(mp, "/mnt/extra");
    }

    #[test]
    fn anything_unclaimed_falls_back_to_the_root_mount() {
        let mounts = parse(SAMPLE);
        let m = owner(&mounts, "/var/lib/whatever").unwrap();
        let (mp, fs) = (&m.point, &m.fstype);
        assert_eq!(mp, "/");
        assert_eq!(fs, "btrfs");
    }

    #[test]
    fn escaped_mount_points_are_decoded() {
        let mounts = parse(SAMPLE);
        let m = owner(&mounts, "/mnt/my drive/steamapps").unwrap();
        let (mp, fs) = (&m.point, &m.fstype);
        assert_eq!(mp, "/mnt/my drive");
        assert_eq!(fs, "exfat");
    }

    #[test]
    fn only_filesystems_with_a_known_failure_mode_get_a_concern() {
        for fs in ["ntfs3", "fuseblk", "exfat", "nfs4", "virtiofs"] {
            assert!(concern(fs).is_some(), "{fs} should be flagged");
        }
        for fs in ["btrfs", "ext4", "xfs", "zfs", "overlay", "tmpfs"] {
            assert!(concern(fs).is_none(), "{fs} is nobody's business but the user's");
        }
    }

    #[test]
    fn a_library_on_ntfs_is_named_and_flagged() {
        let env: BTreeMap<String, String> = [
            ("STEAM_COMPAT_DATA_PATH", "/mnt/games/steam/steamapps/compatdata/1145360"),
            ("STEAM_COMPAT_INSTALL_PATH", "/mnt/games/steam/steamapps/common/Hades"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let found = classify(&parse(SAMPLE), targets(&env), None);
        let what: Vec<&str> = found.iter().map(|f| f.what.as_str()).collect();
        assert_eq!(what, ["prefix", "game"], "the prefix is the one that matters most");
        assert_eq!(found[0].fstype, "ntfs3");
        assert!(found[0].concern.is_some());
    }

    #[test]
    fn every_place_the_report_names_gets_a_row() {
        // The gap this closes: a library on one drive and Steam itself on
        // another produced two locations in the paths and one line here, which
        // reads as a filesystem missing rather than one nobody looked for.
        let env: BTreeMap<String, String> = [
            ("STEAM_COMPAT_DATA_PATH", "/mnt/games/steam/steamapps/compatdata/1"),
            ("STEAM_COMPAT_INSTALL_PATH", "/mnt/games/steam/steamapps/common/Hades"),
            ("STEAM_COMPAT_CLIENT_INSTALL_PATH", "/home/user/games"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let found = classify(&parse(SAMPLE), targets(&env), None);
        let what: Vec<&str> = found.iter().map(|f| f.what.as_str()).collect();
        assert_eq!(what, ["prefix", "game", "steam"]);
        // And they really are different filesystems, which is the point.
        assert_eq!(found[0].fstype, "ntfs3");
        assert_eq!(found[2].fstype, "nfs4");
    }

    #[test]
    fn an_ordinary_filesystem_is_reported_without_comment() {
        let env: BTreeMap<String, String> =
            [("STEAM_COMPAT_DATA_PATH".to_string(), "/var/games/compatdata/440".to_string())]
                .into_iter()
                .collect();

        let found = classify(&parse(SAMPLE), targets(&env), None);
        assert_eq!(found[0].fstype, "btrfs");
        assert!(found[0].concern.is_none(), "btrfs needs no warning label");
    }

    #[test]
    fn no_mount_table_is_reported_rather_than_guessed() {
        // A missing mount table means we do not know, and §5.1 forbids
        // answering "ext4" to a question we cannot see the answer to.
        let input = LaunchInput::from_fixture("tests/fixtures/degraded").unwrap();
        let (found, errors) = detect(&input);
        assert!(found.is_empty());
        assert_eq!(errors.len(), 1);
    }
}

#[cfg(test)]
mod space_tests {
    use super::*;

    #[test]
    fn what_is_measured_matches_what_df_reports() {
        // Against the real root filesystem, because the arithmetic is the
        // part that goes wrong: `f_frsize` is the fragment size the block
        // counts are in, and `f_bsize` — the preferred I/O size sitting right
        // beside it — is a different number that looks just as plausible.
        let (available, total) = space(std::path::Path::new("/"));
        let (available, total) = (available.unwrap(), total.unwrap());

        let df = std::process::Command::new("df")
            .args(["-B1", "--output=avail,size", "/"])
            .output();
        let Ok(df) = df else { return };
        let text = String::from_utf8_lossy(&df.stdout);
        let Some(line) = text.lines().nth(1) else { return };
        let mut fields = line.split_whitespace().filter_map(|f| f.parse::<u64>().ok());
        let (Some(df_avail), Some(df_size)) = (fields.next(), fields.next()) else {
            return;
        };

        assert_eq!(total, df_size, "size disagrees with df");
        // Available moves between the two calls on a live filesystem; a
        // gigabyte of slack is far tighter than the 20x error a wrong unit
        // would produce.
        let slack = 1024 * 1024 * 1024;
        assert!(
            available.abs_diff(df_avail) < slack,
            "available {available} is not near df's {df_avail}"
        );
    }
}
