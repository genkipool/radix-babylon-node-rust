//! `radixd run` puts write-ahead logs an earlier fork build left in `state_manager/wal` back where
//! every node build replays them before it starts the node, and refuses to start on a conflict.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure there is the test failing"
)]

use std::io::Read as _;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

mod common;

/// Runs radixd for a moment over a fake node whose ledger is `<dir>/ledger`; its stderr, and
/// whether the fake node was started.
fn run_briefly(dir: &Path) -> (String, bool) {
    run_briefly_as(dir, "")
}

/// The same with a node that first does `work`.
fn run_briefly_as(dir: &Path, work: &str) -> (String, bool) {
    let started = dir.join("started");
    let mut child = start(dir, work);
    // Whether it starts is what is asked: a slow disk gets time, a refusal is waited out.
    let asked = Instant::now();
    while !started.exists() && asked.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    (stop(&mut child), started.exists())
}

/// Starts radixd over a fake node that does `work`, then leaves the file `started`.
fn start(dir: &Path, work: &str) -> Child {
    let node = format!("{work}touch {}\nsleep 5", dir.join("started").display());
    common::fake_core(dir, &node);
    let node_config = format!("db.location={}/ledger\n", dir.display());
    std::fs::write(dir.join("node.config"), node_config).unwrap();
    let config = dir.join("radixd.toml");
    let text = format!(
        "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n[java]\n\
         dist_dir = \"{d}\"\nconfig_file = \"{d}/node.config\"\n\
         health_url = \"http://127.0.0.1:9/system/health\"\nstop_grace_seconds = 1\n\
         [admin]\nsocket = \"{d}/admin.sock\"\naudit_log = \"{d}/audit.jsonl\"\n",
        d = dir.display()
    );
    std::fs::write(&config, text).unwrap();
    common::run(&config, Stdio::piped())
}

/// Stops radixd; its stderr.
fn stop(child: &mut Child) -> String {
    let pid = rustix::process::Pid::from_child(child);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let _ = child.wait().unwrap();
    let mut err = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    err
}

#[test]
fn logs_in_the_old_folder_are_moved_back_before_the_node_starts() {
    let dir = tempfile::tempdir().unwrap();
    let wal = dir.path().join("ledger/state_manager/wal");
    std::fs::create_dir_all(&wal).unwrap();
    std::fs::write(wal.join("000009.log"), b"unflushed").unwrap();
    let (err, started) = run_briefly(dir.path());
    assert!(started, "{err}");
    assert!(err.contains("Moved 1 write-ahead log"), "{err}");
    let moved = dir.path().join("ledger/state_manager/000009.log");
    assert_eq!(std::fs::read(moved).unwrap(), b"unflushed");
    assert!(!wal.exists());
}

#[test]
fn a_log_in_both_places_keeps_the_node_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let wal = dir.path().join("ledger/state_manager/wal");
    std::fs::create_dir_all(&wal).unwrap();
    std::fs::write(wal.join("000009.log"), b"a").unwrap();
    std::fs::write(dir.path().join("ledger/state_manager/000009.log"), b"b").unwrap();
    let (err, started) = run_briefly(dir.path());
    assert!(!started, "{err}");
    assert!(err.contains("was not started"), "{err}");
    assert_eq!(std::fs::read(wal.join("000009.log")).unwrap(), b"a");
}

/// Another process (here, this test) holds the database open: its logs stay where it writes
/// them and the node is not started over it.
#[test]
fn a_database_another_process_has_open_keeps_its_logs_and_the_node_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger/state_manager");
    std::fs::create_dir_all(db.join("wal")).unwrap();
    std::fs::write(db.join("wal/000009.log"), b"live").unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(db.join("LOCK"))
        .unwrap();
    rustix::fs::fcntl_lock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let (err, started) = run_briefly(dir.path());
    assert!(!started, "{err}");
    assert!(err.contains("LOCK is held"), "{err}");
    assert_eq!(std::fs::read(db.join("wal/000009.log")).unwrap(), b"live");
}

/// An earlier fork build writes its log in the old folder while it runs. Once it stops, any build
/// may open the database next, also without radixd: the logs are left where all replay them.
#[test]
fn logs_the_node_wrote_in_the_old_folder_are_moved_back_once_it_stops() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger/state_manager");
    std::fs::create_dir_all(&db).unwrap();
    let node = format!(
        "mkdir -p {d}/wal\nprintf last > {d}/wal/000011.log\n",
        d = db.display()
    );
    let (err, started) = run_briefly_as(dir.path(), &node);
    assert!(started, "{err}");
    assert_eq!(std::fs::read(db.join("000011.log")).unwrap(), b"last");
    assert!(!db.join("wal").exists(), "{err}");
}

/// A node stopped for good leaves nobody to move its logs later: that they are still where only
/// that build looks is said, when it is held and when radixd itself ends.
#[test]
fn logs_that_cannot_be_moved_back_are_told_when_the_node_stays_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger/state_manager");
    std::fs::create_dir_all(&db).unwrap();
    let node = format!(
        "mkdir -p {d}/wal\nprintf last > {d}/wal/000011.log\nprintf old > {d}/000011.log\n",
        d = db.display()
    );
    let mut child = start(dir.path(), &node);
    common::wait_until("the node", || dir.path().join("started").exists());
    let config = dir.path().join("radixd.toml");
    let ask = |words: &[&str]| {
        let out = common::radixd().args(words).arg(&config).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    ask(&["node", "stop"]);
    common::wait_until("the hold", || {
        ask(&["status", "--json"]).contains("\"held\"")
    });
    std::thread::sleep(Duration::from_millis(1200));
    let err = stop(&mut child);
    let told = "could not be put back in";
    assert_eq!(err.matches(told).count(), 2, "{err}");
    assert!(err.contains("is in both folders"), "{err}");
    assert_eq!(std::fs::read(db.join("wal/000011.log")).unwrap(), b"last");
}

/// What is in the logs' folder cannot be told, for a reason that is only the system's.
#[test]
fn a_logs_folder_that_cannot_be_read_is_told_with_the_system_s_reason() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger/state_manager");
    std::fs::create_dir_all(&db).unwrap();
    let node = format!("ln -s wal {}/wal\n", db.display());
    let (err, started) = run_briefly_as(dir.path(), &node);
    assert!(started, "{err}");
    let told = err.lines().find(|l| l.contains("could not be put back in"));
    assert!(told.unwrap_or_default().contains("symbolic links"), "{err}");
}
