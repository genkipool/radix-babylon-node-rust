//! Keeps the node database's write-ahead log where the stock Babylon build replays it.
//!
//! Earlier builds of the fork kept the log in `<ledger>/state_manager/wal`. The stock build only
//! replays logs in `<ledger>/state_manager`, so opening such a database with it (a rollback,
//! `update apply` to an official release, a snapshot restored on an official node) silently lost
//! the newest writes. Before the node starts, once it stops and before a snapshot is packed, radixd
//! moves those logs back. Every build accepts that layout: the stock one and the current fork replay the logs
//! there, and an earlier fork build moves them into its own folder again when it opens.

use std::io;
use std::path::Path;

use rustix::io::Errno;

/// Moves `<ledger>/state_manager/wal/<number>.log` into `<ledger>/state_manager`, then removes
/// the folder if it is empty. Returns how many logs moved. Nothing moves while a process has
/// the database open: a running node writes its log there, and would fail at its next log
/// without the folder (seen 2026-12-17: a second `radixd run` named a running node's
/// `.config`). A log present in both places is an error and nothing more is moved: which copy
/// to replay is the operator's call.
///
/// # Errors
/// [`io::ErrorKind::ResourceBusy`] while the database is open, a log in both places
/// ([`io::ErrorKind::AlreadyExists`]), or an old folder that does not read or a rename that fails.
pub fn stock_wal_layout(ledger: &Path) -> io::Result<usize> {
    let db = ledger.join("state_manager");
    let old = db.join("wal");
    let entries = match std::fs::read_dir(&old) {
        Ok(entries) => entries,
        Err(e) if [io::ErrorKind::NotFound, io::ErrorKind::NotADirectory].contains(&e.kind()) => {
            return Ok(0); // no old folder: nothing to move
        }
        Err(e) => return Err(e),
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
    closed(ledger)?;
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

/// That no process has the database of `ledger` open. A stopped service is no proof of it: a second
/// node may share the ledger, and a node may run by hand.
///
/// # Errors
/// [`io::ErrorKind::ResourceBusy`] while one has it, or why its `LOCK` could not be tried.
pub fn closed(ledger: &Path) -> io::Result<()> {
    if in_use(&ledger.join("state_manager"))? {
        return Err(io::Error::from(io::ErrorKind::ResourceBusy));
    }
    Ok(())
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
        Err(e) => refused_by_another(e),
    }
}

/// Whether a lock was refused because another process holds it (POSIX lets the system say so in
/// two ways); any other error is not an answer.
fn refused_by_another(error: Errno) -> io::Result<bool> {
    if [Errno::AGAIN, Errno::ACCESS].contains(&error) {
        return Ok(true);
    }
    Err(error.into())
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

/// Which of a caller's three messages says why [`stock_wal_layout`] stopped: another process has
/// the database open, a log is in both places, or the files could not be looked at or moved.
#[must_use]
pub fn refusal<'a>(error: &io::Error, [in_use, conflict, unread]: [&'a str; 3]) -> &'a str {
    match error.kind() {
        io::ErrorKind::ResourceBusy => in_use,
        io::ErrorKind::AlreadyExists => conflict,
        _ => unread,
    }
}

#[cfg(test)]
#[path = "wal_layout_tests.rs"]
pub(crate) mod tests;
