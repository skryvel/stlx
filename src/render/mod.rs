pub mod diff;
#[cfg(feature = "gui")]
pub mod edit;
#[cfg(feature = "gui")]
pub mod gui;
pub mod text;

use crate::snapshot::Filesystem;

/// "3 days ago", from two unix timestamps.
///
/// Integer arithmetic rather than a date crate: the report never needs a
/// calendar date, only "is this recent", and adding `chrono` for that would
/// be a dependency per §2's "prefer designs whose code size does not grow".
pub fn ago(then: u64, now: u64) -> String {
    if then == 0 {
        return "never".to_string();
    }
    let secs = now.saturating_sub(then);
    // Boundaries at the natural unit, not at 1.5x: rounding up meant exactly
    // one hour read as "60 minutes ago".
    let (n, unit) = match secs {
        0..=89 => return "just now".to_string(),
        90..=3_599 => (secs / 60, "minute"),
        3_600..=86_399 => (secs / 3_600, "hour"),
        86_400..=2_591_999 => (secs / 86_400, "day"),
        _ => (secs / 2_592_000, "month"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// Storage rows, with entries that share a filesystem merged into one.
///
/// The prefix and the game are almost always on the same drive, and printing
/// `btrfs on /mnt/games` twice says nothing the first line did not — while
/// making a reader check whether the two are actually different. Merging keeps
/// the fact that matters (which of them is where) and drops the repetition, so
/// two rows now mean two filesystems.
pub fn storage_rows(filesystems: &[Filesystem]) -> Vec<StorageRow> {
    let mut rows: Vec<StorageRow> = Vec::new();

    for fs in filesystems {
        match rows
            .iter_mut()
            .find(|r| r.fstype == fs.fstype && r.mount_point == fs.mount_point && r.concern == fs.concern)
        {
            // Order of first appearance, so the prefix stays first — it is the
            // one whose filesystem actually decides whether wine works.
            Some(row) => {
                row.what.push_str(", ");
                row.what.push_str(&fs.what);
            }
            None => rows.push(StorageRow {
                what: fs.what.clone(),
                fstype: fs.fstype.clone(),
                mount_point: fs.mount_point.clone(),
                concern: fs.concern.clone(),
                available_bytes: fs.available_bytes,
                total_bytes: fs.total_bytes,
            }),
        }
    }

    rows
}

/// A storage line, with the mount kept as its own field.
///
/// Not a pre-formatted string: the renderer needs `"btrfs on /mnt/games"` to
/// show, and the mount ALONE to act on. Formatting the two together and
/// splitting them apart again is the same re-derivation this refactor exists
/// to remove, just in miniature.
pub struct StorageRow {
    pub what: String,
    pub fstype: String,
    pub mount_point: String,
    pub concern: Option<String>,
    pub available_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

impl StorageRow {
    pub fn where_(&self) -> String {
        let mut out = format!("{} on {}", self.fstype, self.mount_point);
        if let Some(free) = self.available_bytes {
            out.push_str(&format!("  —  {} free", size(free)));
            if let Some(total) = self.total_bytes.filter(|t| *t > 0) {
                out.push_str(&format!(" of {}", size(total)));
            }
        }
        out
    }

    /// Whether this is little enough room to break the launch.
    ///
    /// **A fixed floor, not a percentage.** What needs the space is fixed too:
    /// a Proton prefix is about a gigabyte before a game writes anything, and
    /// a shader cache grows into several. Five percent of a 4 TB drive is
    /// plenty and five percent of a 128 GB Deck is not, so the percentage
    /// would warn on the wrong machine.
    pub fn cramped(&self) -> Option<String> {
        const FLOOR: u64 = 2 * 1024 * 1024 * 1024;
        let free = self.available_bytes?;
        (free < FLOOR).then(|| {
            format!(
                "{} left. A new prefix is about a gigabyte before the game writes anything, \
                 and shader caches grow into several — a launch that runs out mid-write \
                 leaves a half-built prefix rather than an error.",
                size(free)
            )
        })
    }
}

/// Bytes, in the units a person uses.
///
/// Powers of 1024 with the shorter names, which is what every Linux tool a
/// reader will compare this against prints.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod space_tests {
    use super::*;

    fn row(available: Option<u64>, total: Option<u64>) -> StorageRow {
        StorageRow {
            what: "prefix".to_string(),
            fstype: "btrfs".to_string(),
            mount_point: "/".to_string(),
            concern: None,
            available_bytes: available,
            total_bytes: total,
        }
    }

    #[test]
    fn sizes_read_the_way_every_other_tool_prints_them() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1024), "1.0 KB");
        assert_eq!(size(1024 * 1024 * 3 / 2), "1.5 MB");
        assert_eq!(size(42 * 1024 * 1024 * 1024), "42 GB");
        assert_eq!(size(2 * 1024_u64.pow(4)), "2.0 TB");
    }

    #[test]
    fn a_floor_rather_than_a_percentage() {
        // Five percent of a 4 TB drive is plenty; five percent of a Deck is
        // not. What needs the room — a prefix, a shader cache — is a fixed
        // size, so the test is too.
        let deck = row(Some(6 * 1024 * 1024 * 1024), Some(118 * 1024 * 1024 * 1024));
        assert_eq!(deck.cramped(), None, "6 GB is room to work in");

        let tight = row(Some(900 * 1024 * 1024), Some(4 * 1024_u64.pow(4)));
        let warning = tight.cramped().expect("under a gigabyte is not");
        assert!(warning.contains("900 MB"), "say how much is left: {warning}");
    }

    #[test]
    fn nothing_measured_says_nothing() {
        // A prefix that has never been created has no filesystem to measure,
        // and a made-up number is worse than no row.
        assert_eq!(row(None, None).cramped(), None);
        assert!(!row(None, None).where_().contains("free"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_the_way_a_person_would_say_them() {
        assert_eq!(ago(1_000, 1_000), "just now");
        assert_eq!(ago(1_000, 1_060), "just now");
        assert_eq!(ago(0, 5_000), "never", "an unset timestamp is not 55 years ago");
        assert_eq!(ago(1_000, 1_000 + 60 * 5), "5 minutes ago");
        assert_eq!(ago(1_000, 1_000 + 3600 * 3), "3 hours ago");
        assert_eq!(ago(1_000, 1_000 + 86_400 * 2), "2 days ago");
        assert_eq!(ago(1_000, 1_000 + 86_400 * 60), "2 months ago");
    }

    #[test]
    fn one_of_something_is_singular() {
        assert_eq!(ago(1_000, 1_000 + 3600), "1 hour ago");
        assert_eq!(ago(1_000, 1_000 + 86_400), "1 day ago");
    }

    #[test]
    fn a_clock_that_went_backwards_does_not_panic() {
        // Snapshots can outlive a clock correction, and `now - then`
        // underflowing would abort a command that only wanted to list things.
        assert_eq!(ago(5_000, 1_000), "just now");
    }

    fn fs(what: &str, mount: &str) -> Filesystem {
        Filesystem {
            what: what.to_string(),
            path: format!("{mount}/x"),
            mount_point: mount.to_string(),
            fstype: "btrfs".to_string(),
            concern: None,
            available_bytes: None,
            total_bytes: None,
            source: None,
        }
    }

    #[test]
    fn one_filesystem_is_one_row() {
        let rows = storage_rows(&[fs("prefix", "/mnt/games"), fs("game", "/mnt/games")]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].what, "prefix, game");
        assert_eq!(rows[0].where_(), "btrfs on /mnt/games");
    }

    #[test]
    fn two_filesystems_stay_two_rows() {
        // The case the section exists for: a game and its prefix on different
        // drives. Merging these would hide exactly the thing worth seeing.
        let rows = storage_rows(&[fs("prefix", "/mnt/fast"), fs("game", "/mnt/slow")]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].what, "prefix");
        assert_eq!(rows[1].what, "game");
    }

    #[test]
    fn a_concern_is_not_merged_away() {
        let mut ntfs = fs("game", "/mnt/games");
        ntfs.fstype = "ntfs3".to_string();
        ntfs.concern = Some("NTFS has no unix permissions".to_string());

        let rows = storage_rows(&[fs("prefix", "/mnt/games"), ntfs]);
        assert_eq!(rows.len(), 2, "different filesystems, however they are labelled");
        assert!(rows[1].concern.is_some());
    }
}
