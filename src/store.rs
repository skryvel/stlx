//! Snapshot persistence.
//!
//! The tool has no state of its own — the last snapshot IS the state, so this
//! module is the whole storage layer (spec §5.1). Nothing here is a database:
//! it is an append-only log of observations, pruned to a fixed depth.

use crate::snapshot::{SCHEMA_VERSION, Snapshot};
use std::path::{Path, PathBuf};

/// `<state_root>/stlx/snapshots/<key>/`
///
/// Keyed on the snapshot's `key`, not its appid: outside Steam every launch
/// had appid 0 and they all shared one directory.
pub fn snapshot_dir(state_root: &Path, key: &str) -> PathBuf {
    state_root.join("stlx").join("snapshots").join(key)
}

/// The Flatpak Steam sandbox's state root, where a `snap` running inside the
/// sandbox will have written (spec §8). Read paths must search it too, or a
/// snapshot gets written somewhere `last` never looks.
pub fn flatpak_state_root(home: &Path) -> PathBuf {
    home.join(".var/app/com.valvesoftware.Steam/.local/state")
}

/// Write a snapshot, then prune this root to the newest `keep`.
///
/// Pruning touches ONLY this root: a `snap` inside the Flatpak sandbox must
/// never delete host-side history it cannot properly see.
pub fn write(state_root: &Path, snap: &Snapshot, keep: usize) -> std::io::Result<PathBuf> {
    let dir = snapshot_dir(state_root, &snap.key);
    std::fs::create_dir_all(&dir)?;

    let path = unique_path(&dir, snap.recorded_at_unix);
    let json = serde_json::to_string_pretty(snap).map_err(std::io::Error::other)?;
    std::fs::write(&path, json)?;

    prune(&dir, keep);
    Ok(path)
}

/// Newest valid snapshot for `appid` across all `roots`.
///
/// Roots are searched in order and an earlier root wins an identical
/// timestamp, so callers pass the host root before the Flatpak one.
pub fn load_latest(roots: &[PathBuf], key: &str) -> Option<Snapshot> {
    let mut best: Option<Snapshot> = None;

    for root in roots {
        let dir = snapshot_dir(root, key);
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };

        for entry in entries.filter_map(|e| e.ok()) {
            let Some(snap) = read_valid(&entry.path()) else { continue };
            // Strictly greater: ties keep the snapshot from the earlier root.
            if best.as_ref().is_none_or(|b| snap.recorded_at_unix > b.recorded_at_unix) {
                best = Some(snap);
            }
        }
    }

    best
}

/// Whether anything is filed under `key` that we simply cannot read.
///
/// The difference between "you have never run this" and "you ran this, but an
/// older stlx wrote it" — advice that is wrong in one of the two cases. Old
/// snapshots being discarded is deliberate (spec §5.1), telling someone their
/// game has never launched when it has is not.
pub fn has_unreadable(roots: &[PathBuf], key: &str) -> bool {
    roots.iter().any(|root| {
        std::fs::read_dir(snapshot_dir(root, key))
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .any(|e| read_valid(&e.path()).is_none())
    })
}

/// Every valid snapshot for `appid` across all `roots`, oldest first.
///
/// Roots are merged into one sequence, because under Flatpak Steam a game's
/// history can legitimately be split across both (spec §8).
pub fn load_all(roots: &[PathBuf], key: &str) -> Vec<Snapshot> {
    let mut all: Vec<Snapshot> = Vec::new();

    for root in roots {
        let Ok(entries) = std::fs::read_dir(snapshot_dir(root, key)) else { continue };
        all.extend(entries.filter_map(|e| e.ok()).filter_map(|e| read_valid(&e.path())));
    }

    all.sort_by_key(|s| s.recorded_at_unix);
    all
}

/// The newest snapshot of every game seen, across all `roots`.
///
/// For questions about the machine rather than about one launch: the union of
/// what Steam has told us over time. Only the newest per game, because this
/// answers "where are things now", and older launches would just repeat it.
pub fn load_every(roots: &[PathBuf]) -> Vec<Snapshot> {
    let mut keys: Vec<String> = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root.join("stlx").join("snapshots")) else { continue };
        keys.extend(entries.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()));
    }
    keys.sort();
    keys.dedup();

    keys.iter().filter_map(|k| load_latest(roots, k)).collect()
}

/// Parse a snapshot, rejecting anything whose schema we do not speak.
///
/// Old snapshots are DISCARDED, never migrated — they are derived and
/// disposable, so schema evolution is a delete (spec §5.1).
fn read_valid(path: &Path) -> Option<Snapshot> {
    let raw = std::fs::read_to_string(path).ok()?;
    let snap: Snapshot = serde_json::from_str(&raw).ok()?;
    (snap.schema == SCHEMA_VERSION).then_some(snap)
}

/// `<ts>.json`, or `<ts>-1.json`, `<ts>-2.json` … on collision.
///
/// `recorded_at_unix` is epoch SECONDS, so two launches within one second
/// would otherwise silently overwrite each other.
fn unique_path(dir: &Path, ts: u64) -> PathBuf {
    let first = dir.join(format!("{ts}.json"));
    if !first.exists() {
        return first;
    }
    for n in 1u32.. {
        let candidate = dir.join(format!("{ts}-{n}.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("u32 exhausted generating a snapshot filename")
}

/// Delete all but the newest `keep`. Best-effort: a failure to prune is never
/// worth surfacing, let alone failing a launch over.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };

    let mut files: Vec<(u64, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| (timestamp_of(&p), p))
        .collect();

    if files.len() <= keep {
        return;
    }

    // Sort oldest first, tie-broken by name so collision suffixes are stable.
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    for (_, path) in files.iter().take(files.len() - keep) {
        let _ = std::fs::remove_file(path);
    }
}

/// Leading digits of the filename stem. Parsing beats a lexicographic sort,
/// which breaks as soon as timestamps differ in digit count.
fn timestamp_of(path: &Path) -> u64 {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.split('-').next().unwrap_or(s))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Snapshot;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// A unique scratch directory per test. Tests run in parallel threads, so
    /// the name must not collide.
    fn tmpdir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir()
            .join(format!("stlx-store-{}-{}-{}", std::process::id(), label, n));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn snap_at(appid: u64, ts: u64) -> Snapshot {
        let mut s = Snapshot::empty(appid);
        s.recorded_at_unix = ts;
        s
    }

    #[test]
    fn an_older_snapshot_is_not_the_same_as_no_snapshot() {
        // Discarding it is right — a stale observation is replaced by taking
        // another, never migrated. Telling someone their game has never
        // launched when it has is not: it sends them to check launch options
        // for a problem that is not there.
        let root = tmpdir("stale");
        let dir = snapshot_dir(&root, "813780");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("1000.json"), r#"{"schema":1,"appid":813780}"#).unwrap();

        let roots = vec![root.clone()];
        assert!(load_latest(&roots, "813780").is_none(), "not readable, so not offered");
        assert!(has_unreadable(&roots, "813780"), "but it is there, and that is the answer");
        assert!(!has_unreadable(&roots, "440"), "a game with nothing filed has nothing stale");
    }

    #[test]
    fn write_creates_the_file() {
        let root = tmpdir("write");
        let path = write(&root, &snap_at(440, 1_000), 10).unwrap();
        assert!(path.exists());
        assert!(path.to_string_lossy().contains("440"));
    }

    #[test]
    fn rotation_keeps_exactly_n() {
        let root = tmpdir("rotate");
        // Distinct timestamps: Snapshot::empty leaves recorded_at_unix at 0,
        // so without setting it every write would target the same name.
        for ts in 1_000..1_011 {
            write(&root, &snap_at(440, ts), 10).unwrap();
        }
        assert_eq!(count_snapshots(&root, "440"), 10);
        // The oldest is the one that went.
        assert!(load_latest(std::slice::from_ref(&root), "440").is_some());
        assert_eq!(load_latest(&[root], "440").unwrap().recorded_at_unix, 1_010);
    }

    #[test]
    fn rotation_prunes_only_the_written_root() {
        let host = tmpdir("prune-host");
        let flatpak = tmpdir("prune-flatpak");
        for ts in 1_000..1_005 {
            write(&host, &snap_at(440, ts), 2).unwrap();
        }
        write(&flatpak, &snap_at(440, 900), 2).unwrap();
        // Writing to host must never touch the other root's history.
        for ts in 2_000..2_005 {
            write(&host, &snap_at(440, ts), 2).unwrap();
        }
        assert_eq!(count_snapshots(&flatpak, "440"), 1);
        assert_eq!(count_snapshots(&host, "440"), 2);
    }

    #[test]
    fn load_latest_returns_newest_across_two_roots() {
        let host = tmpdir("newest-host");
        let flatpak = tmpdir("newest-flatpak");
        write(&host, &snap_at(440, 1_000), 10).unwrap();
        write(&flatpak, &snap_at(440, 2_000), 10).unwrap();
        let got = load_latest(&[host, flatpak], "440").unwrap();
        assert_eq!(got.recorded_at_unix, 2_000);
    }

    #[test]
    fn finds_a_snapshot_present_only_under_the_flatpak_root() {
        let host = tmpdir("only-host");
        let flatpak = tmpdir("only-flatpak");
        write(&flatpak, &snap_at(440, 1_234), 10).unwrap();
        let got = load_latest(&[host, flatpak], "440").unwrap();
        assert_eq!(got.recorded_at_unix, 1_234);
    }

    #[test]
    fn the_host_root_wins_an_identical_timestamp() {
        let host = tmpdir("tie-host");
        let flatpak = tmpdir("tie-flatpak");
        let mut a = snap_at(440, 5_000);
        a.game_name = Some("host".into());
        let mut b = snap_at(440, 5_000);
        b.game_name = Some("flatpak".into());
        write(&host, &a, 10).unwrap();
        write(&flatpak, &b, 10).unwrap();
        let got = load_latest(&[host, flatpak], "440").unwrap();
        assert_eq!(got.game_name.as_deref(), Some("host"));
    }

    #[test]
    fn a_foreign_schema_is_skipped_not_an_error() {
        let root = tmpdir("schema");
        write(&root, &snap_at(440, 1_000), 10).unwrap();
        let dir = snapshot_dir(&root, "440");
        std::fs::write(dir.join("2000.json"), r#"{"schema":0,"appid":440}"#).unwrap();
        // The unreadable future/past snapshot is ignored, not fatal.
        let got = load_latest(&[root], "440").unwrap();
        assert_eq!(got.recorded_at_unix, 1_000);
    }

    #[test]
    fn colliding_timestamps_do_not_overwrite() {
        let root = tmpdir("collide");
        write(&root, &snap_at(440, 7_000), 10).unwrap();
        write(&root, &snap_at(440, 7_000), 10).unwrap();
        assert_eq!(count_snapshots(&root, "440"), 2);
    }

    fn count_snapshots(root: &std::path::Path, key: &str) -> usize {
        std::fs::read_dir(snapshot_dir(root, key))
            .map(|d| d.filter_map(|e| e.ok()).count())
            .unwrap_or(0)
    }
}
