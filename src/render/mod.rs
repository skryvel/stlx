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
pub fn storage_rows(filesystems: &[Filesystem]) -> Vec<(String, String, Option<String>)> {
    let mut rows: Vec<(String, String, Option<String>)> = Vec::new();

    for fs in filesystems {
        let where_ = format!("{} on {}", fs.fstype, fs.mount_point);
        match rows.iter_mut().find(|(_, w, c)| *w == where_ && *c == fs.concern) {
            // Order of first appearance, so the prefix stays first — it is the
            // one whose filesystem actually decides whether wine works.
            Some((what, _, _)) => {
                what.push_str(", ");
                what.push_str(&fs.what);
            }
            None => rows.push((fs.what.clone(), where_, fs.concern.clone())),
        }
    }

    rows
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
        assert_eq!(rows[0].0, "prefix, game");
        assert_eq!(rows[0].1, "btrfs on /mnt/games");
    }

    #[test]
    fn two_filesystems_stay_two_rows() {
        // The case the section exists for: a game and its prefix on different
        // drives. Merging these would hide exactly the thing worth seeing.
        let rows = storage_rows(&[fs("prefix", "/mnt/fast"), fs("game", "/mnt/slow")]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "prefix");
        assert_eq!(rows[1].0, "game");
    }

    #[test]
    fn a_concern_is_not_merged_away() {
        let mut ntfs = fs("game", "/mnt/games");
        ntfs.fstype = "ntfs3".to_string();
        ntfs.concern = Some("NTFS has no unix permissions".to_string());

        let rows = storage_rows(&[fs("prefix", "/mnt/games"), ntfs]);
        assert_eq!(rows.len(), 2, "different filesystems, however they are labelled");
        assert!(rows[1].2.is_some());
    }
}
