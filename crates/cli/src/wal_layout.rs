//! Keeps the node database's write-ahead log where the stock Babylon build replays it.
//!
//! Earlier builds of the fork kept the log in `<ledger>/state_manager/wal`. The stock build only
//! replays logs in `<ledger>/state_manager`, so opening such a database with it (a rollback,
//! `update apply` to an official release, a snapshot restored on an official node) silently lost
//! the newest writes. Before the node starts and before a snapshot is packed, radixd moves those
//! logs back. Every build accepts that layout: the stock one and the current fork replay the logs
//! there, and an earlier fork build moves them into its own folder again when it opens.

use std::io;
use std::path::Path;

/// Moves `<ledger>/state_manager/wal/<number>.log` into `<ledger>/state_manager`, then removes
/// the folder if it is empty. Only while nothing has the database open. Returns how many logs
/// moved. A log present in both places is an error and nothing more is moved: which copy to
/// replay is the operator's call.
///
/// # Errors
/// A log in both places, or a rename that fails.
pub fn stock_wal_layout(ledger: &Path) -> io::Result<usize> {
    let db = ledger.join("state_manager");
    let old = db.join("wal");
    let Ok(entries) = std::fs::read_dir(&old) else {
        return Ok(0); // no old folder: nothing to move
    };
    let mut moved = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !is_wal_name(&name.to_string_lossy()) {
            continue;
        }
        let target = db.join(&name);
        if target.exists() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        std::fs::rename(entry.path(), target)?;
        moved += 1;
    }
    // Only an empty folder goes; anything else in it is left for the operator.
    let _ = std::fs::remove_dir(&old);
    Ok(moved)
}

/// The node's ledger folder (`db.location`) from the text of its `.config`.
#[must_use]
pub fn ledger_of(node_config: &str) -> Option<String> {
    crate::node_config::read_properties(node_config).db_location
}

/// `<digits>.log`, `RocksDB`'s name for a write-ahead log (its info logs are `LOG`, `LOG.old.*`).
fn is_wal_name(name: &str) -> bool {
    name.strip_suffix(".log")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::{is_wal_name, ledger_of, stock_wal_layout};

    #[test]
    fn names() {
        assert_eq!(ledger_of("db.location=/srv/l\n").as_deref(), Some("/srv/l"));
        assert_eq!(ledger_of("network.id=1\n"), None);
        assert!(is_wal_name("000123.log"));
        assert!(!is_wal_name(".log") && !is_wal_name("LOG") && !is_wal_name("a1.log"));
        assert!(!is_wal_name("000123.sst"));
    }

    #[test]
    fn moves_logs_back_and_removes_the_empty_folder() {
        let dir = tempfile::tempdir().unwrap();
        let wal = dir.path().join("state_manager/wal");
        std::fs::create_dir_all(&wal).unwrap();
        std::fs::write(wal.join("000007.log"), b"w").unwrap();
        assert_eq!(stock_wal_layout(dir.path()).unwrap(), 1);
        let db = dir.path().join("state_manager");
        assert_eq!(std::fs::read(db.join("000007.log")).unwrap(), b"w");
        assert!(!wal.exists());
        // Idempotent, and a database without the folder needs nothing.
        assert_eq!(stock_wal_layout(dir.path()).unwrap(), 0);
        assert_eq!(stock_wal_layout(&dir.path().join("none")).unwrap(), 0);
    }

    #[test]
    fn other_files_keep_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let wal = dir.path().join("state_manager/wal");
        std::fs::create_dir_all(&wal).unwrap();
        std::fs::write(wal.join("notes"), b"x").unwrap();
        assert_eq!(stock_wal_layout(dir.path()).unwrap(), 0);
        assert!(wal.join("notes").exists());
    }

    #[test]
    fn a_log_in_both_places_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let wal = dir.path().join("state_manager/wal");
        std::fs::create_dir_all(&wal).unwrap();
        std::fs::write(wal.join("000001.log"), b"a").unwrap();
        std::fs::write(dir.path().join("state_manager/000001.log"), b"b").unwrap();
        let err = stock_wal_layout(dir.path()).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(wal.join("000001.log")).unwrap(), b"a");
    }
}
