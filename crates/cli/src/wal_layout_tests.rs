use std::path::Path;

use rustix::io::Errno;

use super::{is_wal_name, ledger_of, refusal, refused_by_another, stock_wal_layout};

#[test]
fn names() {
    assert_eq!(ledger_of("db.location=/srv/l\n").as_deref(), Some("/srv/l"));
    assert_eq!(ledger_of("network.id=1\n"), None);
    assert!(is_wal_name("000123.log"));
    assert!(!is_wal_name(".log") && !is_wal_name("LOG") && !is_wal_name("a1.log"));
    assert!(!is_wal_name("000123.sst"));
}

#[test]
fn each_refusal_has_its_own_message() {
    use std::io::ErrorKind::{AlreadyExists, PermissionDenied, ResourceBusy};
    let ids = ["in use", "conflict", "unread"];
    for (kind, id) in [ResourceBusy, AlreadyExists, PermissionDenied]
        .iter()
        .zip(ids)
    {
        assert_eq!(refusal(&(*kind).into(), ids), id);
    }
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
    // Under an emulator (`TEST_RUNNER`, see scripts/build/radixd.sh) it starts through it too.
    let runner = std::env::var("TEST_RUNNER").unwrap_or_default();
    let exe = std::env::current_exe().unwrap();
    let mut words = runner.split_whitespace().map(std::ffi::OsStr::new);
    let mut holder = std::process::Command::new(words.next().unwrap_or(exe.as_os_str()));
    if !runner.is_empty() {
        holder.args(words).arg(&exe);
    }
    let mut holder = holder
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

/// A lock that could not be tried says nothing about who has the database.
#[test]
fn only_a_refused_lock_means_another_process_has_it() {
    assert!(refused_by_another(Errno::AGAIN).unwrap());
    assert!(refused_by_another(Errno::ACCESS).unwrap());
    assert!(refused_by_another(Errno::NOLCK).is_err());
}

/// Only a folder that is not there means that there is nothing to move.
#[test]
fn an_old_folder_that_does_not_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state_manager");
    std::fs::create_dir(&db).unwrap();
    assert_eq!(stock_wal_layout(dir.path()).unwrap(), 0);
    // A link to itself: not even root reads it.
    std::os::unix::fs::symlink("wal", db.join("wal")).unwrap();
    let error = stock_wal_layout(dir.path()).unwrap_err();
    assert_eq!(refusal(&error, ["in use", "both", "unread"]), "unread");
}
