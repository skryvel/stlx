pub mod diff;
#[cfg(feature = "gui")]
pub mod edit;
#[cfg(feature = "gui")]
pub mod gui;
pub mod text;

use crate::snapshot::Filesystem;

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
}

impl StorageRow {
    pub fn where_(&self) -> String {
        format!("{} on {}", self.fstype, self.mount_point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fs(what: &str, mount: &str) -> Filesystem {
        Filesystem {
            what: what.to_string(),
            path: format!("{mount}/x"),
            mount_point: mount.to_string(),
            fstype: "btrfs".to_string(),
            concern: None,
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
