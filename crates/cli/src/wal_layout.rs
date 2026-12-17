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
/// the folder if it is empty. Returns how many logs moved. Nothing moves while a process has
/// the database open: a running node writes its log there, and would fail at its next log
/// without the folder (seen 2026-12-17: a second `radixd run` named a running node's
/// `.config`). A log present in both places is an error and nothing more is moved: which copy
/// to replay is the operator's call.
///
/// # Errors
/// [`io::ErrorKind::ResourceBusy`] while the database is open, a log in both places
/// ([`io::ErrorKind::AlreadyExists`]), or a rename that fails.
pub fn stock_wal_layout(ledger: &Path) -> io::Result<usize> {
    let db = ledger.join("state_manager");
    let old = db.join("wal");
    let Ok(entries) = std::fs::read_dir(&old) else {
        return Ok(0); // no old folder: nothing to move
    };
    let logs: Vec<_> = entries
        .flatten()
        .map(|e| e.file_name())
        .filter(|name| is_wal_name(&name.to_string_lossy()))
        .collect();
    if logs.is_empty() {
        let _ = std::fs::remove_dir(&old);
        return Ok(0);
    }
    if in_use(&db)? {
        return Err(io::Error::from(io::ErrorKind::ResourceBusy));
    }
    let mut moved = 0;
    for name in logs {
        let target = db.join(&name);
        if target.exists() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        std::fs::rename(old.join(&name), target)?;
        moved += 1;
    }
    // Only an empty folder goes; anything else in it is left for the operator.
    let _ = std::fs::remove_dir(&old);
    Ok(moved)
}

/// Whether a process has the database at `db` open: `RocksDB` holds a `fcntl` write lock on its
/// `LOCK` file for as long as it does (a secondary or read-only view takes none, and moving
/// logs under one is harmless: it reads them by name when it catches up).
fn in_use(db: &Path) -> io::Result<bool> {
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(db.join("LOCK"))
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    match rustix::fs::fcntl_lock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
        // Released when `file` closes; this process holds no other descriptor of it.
        Ok(()) => Ok(false),
        Err(e) if e == rustix::io::Errno::AGAIN || e == rustix::io::Errno::ACCESS => Ok(true),
        Err(e) => Err(e.into()),
    }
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

/// Which of a caller's two messages says why [`stock_wal_layout`] moved nothing: `in_use`
/// while another process has the database open, `conflict` otherwise.
#[must_use]
pub fn refusal<'a>(error: &io::Error, in_use: &'a str, conflict: &'a str) -> &'a str {
    if error.kind() == io::ErrorKind::ResourceBusy {
        in_use
    } else {
        conflict
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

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

    /// What [`lock_holder`] locks, when this test binary is started as one.
    const HOLD: &str = "RADIXD_TEST_HOLD_LOCK";

    /// Not a test of its own: in a child started by [`hold_lock`], holds a `fcntl` write lock
    /// on the file named by [`HOLD`], as `RocksDB` does on `LOCK`, until killed.
    #[test]
    fn lock_holder() {
        use std::io::Write as _;
        let Some(path) = std::env::var_os(HOLD) else {
            return;
        };
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        rustix::fs::fcntl_lock(&file, rustix::fs::FlockOperation::LockExclusive).unwrap();
        let _ = writeln!(std::io::stdout(), "locked");
        std::thread::sleep(std::time::Duration::from_secs(60));
        std::process::exit(0);
    }

    /// Another process holding `RocksDB`'s kind of lock on `file` (`fcntl` locks belong to a
    /// process, so the holder cannot be this one) until killed.
    pub(crate) fn hold_lock(file: &Path) -> std::process::Child {
        use std::io::BufRead as _;
        let mut holder = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "wal_layout::tests::lock_holder", "--nocapture"])
            .env(HOLD, file)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = String::new();
        let mut out = std::io::BufReader::new(holder.stdout.take().unwrap());
        while !said.contains("locked") && out.read_line(&mut said).unwrap() > 0 {}
        assert!(said.contains("locked"), "{said}");
        holder
    }

    /// A database another process holds open keeps its logs where they are; once it is
    /// closed, they move.
    #[test]
    fn nothing_moves_while_the_database_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state_manager");
        let wal = db.join("wal");
        std::fs::create_dir_all(&wal).unwrap();
        std::fs::write(wal.join("000009.log"), b"w").unwrap();
        std::fs::write(db.join("LOCK"), b"").unwrap();
        let mut holder = hold_lock(&db.join("LOCK"));
        let err = stock_wal_layout(dir.path()).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::ResourceBusy);
        assert!(wal.join("000009.log").exists());
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert_eq!(stock_wal_layout(dir.path()).unwrap(), 1);
        assert!(db.join("000009.log").exists() && !wal.exists());
    }

    #[test]
    fn a_lock_file_that_does_not_open_stops_the_move() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state_manager");
        std::fs::create_dir_all(db.join("wal")).unwrap();
        std::fs::write(db.join("wal/000009.log"), b"w").unwrap();
        // A folder where the lock file should be cannot be opened for writing.
        std::fs::create_dir(db.join("LOCK")).unwrap();
        assert!(stock_wal_layout(dir.path()).is_err());
        assert!(db.join("wal/000009.log").exists());
    }
}
