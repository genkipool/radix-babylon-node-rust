//! Two nodes on one machine sharing a ledger, one running at a time: a command given the
//! configuration of the stopped one must not touch what the running one uses.

use std::path::Path;

use radixd_i18n::Lang;

use crate::Outcome;
use crate::exit;
use crate::snapshot_cmd::tests::{SHA, bash, host};
use crate::snapshot_shell::LIST;
use crate::tests::{FAILS, FakeHost, catalog};

const VALIDATOR: &str = "/etc/radixd/validator.toml";

/// The machine of `snapshot_cmd`'s tests with a validator beside its full node, the ledger in
/// `ledger`, and only the full node's unit running.
fn machine(ledger: &str) -> FakeHost {
    let h = host();
    let toml = h.get(crate::DEFAULT_CONFIG);
    let mut f = h.files.borrow_mut();
    f.insert(VALIDATOR.into(), Ok(toml.replace("full", "validator")));
    f.insert("/n.config".into(), Ok(format!("db.location={ledger}\n")));
    drop(f);
    stop(&h, "radixd-validator");
    h
}

fn stop(h: &FakeHost, unit: &str) {
    h.commands
        .borrow_mut()
        .insert(format!("systemctl is-active --quiet {unit}"), FAILS.into());
}

/// Nothing was stopped, started, moved, packed or unpacked.
fn untouched(h: &FakeHost) {
    let ran = h.ran.borrow();
    let changes = [
        "mv ",
        "chown ",
        "rm -rf",
        "systemctl stop",
        "systemctl st",
        "systemctl re",
    ];
    let made = ran.iter().find(|r| {
        changes.iter().any(|c| r.starts_with(c)) || r.contains("tar --") || r.contains("tar -x")
    });
    assert_eq!(made, None, "{ran:?}");
}

/// A database that another process holds open, as a running node does, while `run` runs.
fn while_open(run: impl FnOnce(&str) -> (FakeHost, Outcome)) -> (FakeHost, Outcome) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state_manager");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("LOCK"), b"").unwrap();
    let mut holder = crate::wal_layout::tests::hold_lock(&db.join("LOCK"));
    let done = run(&dir.path().display().to_string());
    holder.kill().unwrap();
    holder.wait().unwrap();
    done
}

fn fetch(ledger: &str, h: &FakeHost, config: &str) -> Outcome {
    let parent = Path::new(ledger).parent().unwrap().display().to_string();
    let file = format!("{parent}/snapshot-download/s.tar.zst");
    let mut c = h.commands.borrow_mut();
    c.insert(format!("sha256sum {file}"), format!("{SHA}  {file}\n"));
    c.insert(
        bash(LIST, &[&file, "zstd"]),
        "./state_manager/CURRENT\n".into(),
    );
    c.insert(format!("stat -c %U:%G {ledger}"), "radixd:radixd\n".into());
    drop(c);
    h.modes
        .borrow_mut()
        .insert(format!("{ledger}/state_manager"), 0o750);
    let (from, sha) = (
        "--from=https://h.example/s.tar.zst",
        format!("--sha256={SHA}"),
    );
    let words = [from, &sha, "--yes", config];
    crate::snapshot_fetch::fetch("radix-cli", &words, Vec::new(), &catalog(Lang::En), h)
}

fn create(h: &FakeHost, config: &str) -> Outcome {
    let words = ["/out", "--yes", config];
    crate::snapshot_cmd::snapshot_create("radix-cli", &words, Vec::new(), &catalog(Lang::En), h)
}

#[test]
fn a_snapshot_is_not_put_under_the_other_running_node() {
    let (h, out) = while_open(|ledger| {
        let h = machine(ledger);
        let out = fetch(ledger, &h, VALIDATOR);
        (h, out)
    });
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("LOCK"), "{out:?}");
    untouched(&h);
}

/// Both stopped: what is told to start is the node asked for, not the first one.
#[test]
fn a_snapshot_for_the_stopped_second_node_says_how_to_start_that_one() {
    let root = tempfile::tempdir().unwrap();
    let ledger = root.path().join("ledger").display().to_string();
    std::fs::create_dir_all(format!("{ledger}/state_manager")).unwrap();
    for (config, start) in [
        (VALIDATOR, "radix-cli systemd start --type=validator)"),
        (crate::DEFAULT_CONFIG, "radix-cli systemd start)"),
    ] {
        let h = machine(&ledger);
        stop(&h, "radixd");
        let out = fetch(&ledger, &h, config);
        assert_eq!(out.code, exit::OK, "{out:?}");
        assert!(out.stdout.contains(start), "{out:?}");
    }
}

/// Fallen, with systemd about to start it again: that would open the database being replaced.
#[test]
fn a_node_between_two_starts_is_stopped_before_its_database_is_replaced() {
    let root = tempfile::tempdir().unwrap();
    let ledger = root.path().join("ledger").display().to_string();
    std::fs::create_dir_all(format!("{ledger}/state_manager")).unwrap();
    let h = machine(&ledger);
    stop(&h, "radixd");
    let show = "systemctl show -p ActiveState --value radixd";
    let mut commands = h.commands.borrow_mut();
    commands.insert(show.to_owned(), "activating\n".to_owned());
    drop(commands);
    let _ = fetch(&ledger, &h, crate::DEFAULT_CONFIG);
    let ran = h.ran.borrow();
    let at = |what: &str| ran.iter().position(|r| r.starts_with(what)).unwrap();
    assert!(at("systemctl stop radixd") < at("mv -T"), "{ran:?}");
}

/// The service stopped, but something else (a node started by hand) still has the database: it is
/// left alone, and the service runs again.
#[test]
fn a_database_open_after_the_stop_is_not_replaced() {
    let (h, out) = while_open(|ledger| {
        let h = machine(ledger);
        let out = fetch(ledger, &h, crate::DEFAULT_CONFIG);
        (h, out)
    });
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    let ran = h.ran.borrow();
    assert!(!ran.iter().any(|r| r.starts_with("mv ")), "{ran:?}");
    assert!(ran.contains(&"systemctl enable --now radixd".to_owned()));
}

#[test]
fn a_stopped_node_is_not_packed_from_the_answers_of_the_other() {
    let h = machine("/srv/radixd/ledger");
    let out = create(&h, VALIDATOR);
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains(VALIDATOR), "{out:?}");
    untouched(&h);
}

/// Without an old `wal` folder too.
#[test]
fn a_database_open_after_the_stop_is_not_packed() {
    let (h, out) = while_open(|ledger| {
        let h = machine(ledger);
        let out = create(&h, crate::DEFAULT_CONFIG);
        (h, out)
    });
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("LOCK is held"), "{out:?}");
    let ran = h.ran.borrow();
    assert!(!ran.iter().any(|r| r.contains("tar --sort")), "{ran:?}");
    assert!(ran.contains(&"systemctl enable --now radixd".to_owned()));
}

fn update(h: &FakeHost) -> Outcome {
    let library = "JAVA_OPTS=\"-Djava.library.path=/d\"\n";
    h.files
        .borrow_mut()
        .insert("/env".into(), Ok(library.into()));
    let words = ["v1.4.0.0", "--yes", VALIDATOR];
    crate::update_cmd::update_apply("radix-cli", &words, Vec::new(), &catalog(Lang::En), h)
}

/// Restarting the stopped node would stop the running one, and could start a validator.
#[test]
fn an_update_does_not_start_the_stopped_node_over_the_running_one() {
    let h = machine("/srv/radixd/ledger");
    let out = update(&h);
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    assert!(out.stderr.contains("radixd.service"), "{out:?}");
    untouched(&h);
    assert_eq!(h.written.borrow().len(), 0);
    // With neither running, the update goes on: nothing else is stopped by it.
    let h = machine("/srv/radixd/ledger");
    for unit in ["radixd", "radixd-full"] {
        stop(&h, unit);
    }
    assert!(!update(&h).stderr.contains("radixd.service"));
}

/// The other node, started by hand while the archive is being written: what was packed is not one
/// state of the database, so there is no archive.
#[test]
fn a_database_opened_while_it_is_packed_gives_no_archive() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("state_manager");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("LOCK"), b"").unwrap();
    let mut holder = None;
    let packed = crate::snapshot_cmd::pack_closed(dir.path(), || {
        holder = Some(crate::wal_layout::tests::hold_lock(&db.join("LOCK")));
        Some(())
    });
    let mut holder = holder.unwrap();
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert_eq!(packed.unwrap_err().kind(), std::io::ErrorKind::ResourceBusy);
    let closed = crate::snapshot_cmd::pack_closed(dir.path(), || Some(7)).unwrap();
    assert_eq!(closed, Some(7));
}
