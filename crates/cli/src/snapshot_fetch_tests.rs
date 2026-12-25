use radixd_i18n::Lang;

use super::*;
use crate::snapshot_cmd::tests::{LEDGER, SHA, bash, host};
use crate::snapshot_shell::{LIST, UNPACK};
use crate::tests::{FAILS, FakeHost, catalog};

const URL: &str = "https://h.example/s/m.json";
const WORK: &str = "/srv/radixd/snapshot-download";
const FILE: &str = "/srv/radixd/snapshot-download/snapshot-mainnet-5.tar.zst";
const STATE: &str = "/srv/radixd/ledger/state_manager";

fn manifest(network: &str) -> String {
    format!(
        r#"{{"format":1,"network":"{network}","node_version":"v1.4.0.0","state_version":5,
        "state_tree_hash":"9f","created_unix":1,"archive":{{"name":"snapshot-{network}-5.tar.zst",
        "bytes":20,"sha256":"{SHA}"}},"unpacked_bytes":30,"signed":false}}"#
    )
}

fn curl(url: &str) -> String {
    format!("curl --proto =https,file --tlsv1.2 -fsSL --retry 3 -- {url}")
}

/// The node of `snapshot_cmd`'s tests, with a published manifest and its archive downloaded.
fn fetching() -> FakeHost {
    let h = host();
    let mut c = h.commands.borrow_mut();
    c.insert(curl(URL), manifest("mainnet"));
    c.insert(format!("sha256sum {FILE}"), format!("{SHA}  {FILE}\n"));
    c.insert(
        bash(LIST, &[FILE, "zstd"]),
        "./state_manager/CURRENT\n".into(),
    );
    c.insert(format!("stat -c %U:%G {LEDGER}"), "radixd:radixd\n".into());
    drop(c);
    h.modes.borrow_mut().insert(STATE.into(), 0o750);
    h
}

fn run(h: &FakeHost, words: &[&str]) -> Outcome {
    fetch("radix-cli", words, Vec::new(), &catalog(Lang::En), h)
}

#[test]
fn a_verified_snapshot_waits_for_yes() {
    let h = fetching();
    let out = run(&h, &[&format!("--from={URL}")]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("repeat with --yes"), "{out:?}");
    let ran = h.ran.borrow();
    assert!(
        !ran.iter()
            .any(|r| r.starts_with("systemctl st") || r.starts_with("mv"))
    );
    assert!(
        !ran.iter().any(|r| r.contains(" -o ")),
        "already downloaded"
    );
}

#[test]
fn with_yes_the_database_is_swapped_and_the_rest_kept() {
    let h = fetching();
    let out = run(&h, &[&format!("--from={URL}"), "--yes"]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("state_manager.before-snapshot-1000"));
    let ran = h.ran.borrow();
    let at = |c: &str| ran.iter().position(|r| r == c);
    let aside = format!("mv -T {STATE} {STATE}.before-snapshot-1000");
    assert!(at("systemctl stop radixd") < at(&aside));
    assert!(at(&aside) < at(&bash(UNPACK, &[FILE, "zstd", LEDGER])));
    assert!(at(&format!("chown -R radixd:radixd {STATE}")) < at("systemctl enable --now radixd"));
    assert!(
        !ran.iter()
            .any(|r| r.contains("address_book") || r.contains("safety_store"))
    );
}

#[test]
fn a_node_that_was_stopped_stays_stopped() {
    let h = fetching();
    h.commands
        .borrow_mut()
        .insert("systemctl is-active --quiet radixd".into(), FAILS.into());
    h.modes.borrow_mut().remove(STATE);
    let out = run(&h, &[&format!("--from={URL}"), "--yes"]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("stays stopped"), "{out:?}");
    assert!(
        !h.ran
            .borrow()
            .iter()
            .any(|r| r.starts_with("systemctl stop") || r.starts_with("mv"))
    );
}

/// What was done to the database and the service from the stop on, with `steps` failing, each on
/// the given run, and what was said.
fn swap_with(steps: &[(&str, usize)]) -> (Vec<String>, Outcome) {
    let h = fetching();
    for (step, run) in steps {
        h.fails_at.borrow_mut().insert(((*step).to_owned(), *run));
    }
    let out = run(&h, &[&format!("--from={URL}"), "--yes"]);
    let ran = h.ran.borrow();
    let from = ran.iter().position(|r| r == STOP).unwrap();
    let kept = ["systemctl", "mv", "rm", "bash", "chown"];
    let done = ran[from..]
        .iter()
        .filter(|r| kept.iter().any(|k| r.starts_with(k)) && !r.contains("daemon-reload"))
        .cloned()
        .collect();
    (done, out)
}

const STOP: &str = "systemctl stop radixd";
const START: &str = "systemctl enable --now radixd";

/// The commands of a swap: aside, unpack, chown, remove, back, and away once it was in place.
fn steps() -> [String; 6] {
    [
        format!("mv -T {STATE} {STATE}.before-snapshot-1000"),
        bash(UNPACK, &[FILE, "zstd", LEDGER]),
        format!("chown -R radixd:radixd {STATE}"),
        format!("rm -rf {STATE}"),
        format!("mv -T {STATE}.before-snapshot-1000 {STATE}"),
        format!("mv -T {STATE} {STATE}.failed-snapshot-1000"),
    ]
}

#[test]
fn a_node_that_cannot_be_stopped_keeps_its_database() {
    let (done, out) = swap_with(&[(STOP, 1)]);
    assert_eq!(out.code, exit::CRITICAL);
    assert_eq!(done, [STOP]);
    assert!(out.stderr.contains("could not be stopped"), "{out:?}");
    assert!(out.stderr.contains("Nothing was changed"), "{out:?}");
    assert!(out.stderr.contains(STOP), "{out:?}");
}

#[test]
fn a_database_that_cannot_be_moved_aside_is_left_where_it_is() {
    let [aside, ..] = steps();
    let (done, out) = swap_with(&[(&aside, 1)]);
    assert_eq!(out.code, exit::CRITICAL);
    assert_eq!(done, [STOP, &aside, START]);
    assert!(out.stderr.contains("could not be moved aside"), "{out:?}");
    let (done, out) = swap_with(&[(&aside, 1), (START, 1)]);
    assert_eq!(done, [STOP, &aside, START]);
    assert!(out.stderr.contains("did not start again"), "{out:?}");
    assert!(out.stderr.contains(START), "{out:?}");
}

#[test]
fn a_snapshot_that_does_not_unpack_gives_the_old_database_back() {
    let [aside, unpack, chown, remove, back, _] = steps();
    let (done, out) = swap_with(&[(&unpack, 1)]);
    assert_eq!(out.code, exit::CRITICAL);
    assert_eq!(done, [STOP, &aside, &unpack, &remove, &back, START]);
    assert!(out.stderr.contains("Unpacking"), "{out:?}");
    assert!(out.stderr.contains("was put back"), "{out:?}");
    let (done, out) = swap_with(&[(&chown, 1)]);
    assert_eq!(done, [STOP, &aside, &unpack, &chown, &remove, &back, START]);
    assert!(out.stderr.contains("was put back"), "{out:?}");
}

#[test]
fn a_way_back_that_fails_never_starts_the_node_nor_says_it_worked() {
    let [aside, unpack, _, remove, back, away] = steps();
    let by_hand = |out: &Outcome| {
        assert_eq!(out.code, exit::CRITICAL);
        assert!(out.stderr.contains("By hand"), "{out:?}");
        assert!(out.stderr.contains("before-snapshot-1000"), "{out:?}");
        assert!(!out.stderr.contains("was put back"), "{out:?}");
        assert!(!out.stderr.contains("is back"), "{out:?}");
    };
    let (done, out) = swap_with(&[(&unpack, 1), (&remove, 1)]);
    assert_eq!(done, [STOP, &aside, &unpack, &remove]);
    by_hand(&out);
    let (done, out) = swap_with(&[(&unpack, 1), (&back, 1)]);
    assert_eq!(done, [STOP, &aside, &unpack, &remove, &back]);
    by_hand(&out);
    for (step, run, last) in [(STOP, 2, STOP), (&away, 1, &away), (&back, 1, &back)] {
        let (done, out) = swap_with(&[(START, 1), (step, run)]);
        assert_eq!(done.last().map(String::as_str), Some(last));
        by_hand(&out);
        assert!(out.stderr.contains(START), "{out:?}");
    }
}

#[test]
fn a_node_that_does_not_start_on_the_snapshot_goes_back_to_the_old_database() {
    let [aside, unpack, chown, _, back, away] = steps();
    let whole = [
        STOP, &aside, &unpack, &chown, START, STOP, &away, &back, START,
    ];
    let (done, out) = swap_with(&[(START, 1)]);
    assert_eq!(done, whole);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(
        out.stderr.contains("the previous database is back"),
        "{out:?}"
    );
    assert!(out.stderr.contains("failed-snapshot-1000"), "{out:?}");
    let (done, out) = swap_with(&[(START, 1), (START, 2)]);
    assert_eq!(done, whole);
    assert!(out.stderr.contains("did not start again"), "{out:?}");
}

#[test]
fn a_node_without_a_database_goes_back_to_none() {
    let [_, unpack, _, remove, ..] = steps();
    let h = fetching();
    h.modes.borrow_mut().remove(STATE);
    h.fails_at.borrow_mut().insert((unpack, 1));
    let out = run(&h, &[&format!("--from={URL}"), "--yes"]);
    assert_eq!(out.code, exit::CRITICAL);
    let ran = h.ran.borrow();
    assert!(ran.contains(&remove));
    assert!(!ran.iter().any(|r| r.starts_with("mv")), "{ran:?}");
}

#[test]
fn a_download_is_checked_and_a_bad_one_removed() {
    let h = fetching();
    h.commands
        .borrow_mut()
        .insert(format!("sha256sum {FILE}"), "00  x\n".into());
    let out = run(&h, &[&format!("--from={URL}")]);
    assert!(out.stderr.contains("not the expected"), "{out:?}");
    let ran = h.ran.borrow();
    let get = format!(
        "curl -o {FILE} --proto =https,file --tlsv1.2 -fsSL --retry 3 -- https://h.example/s/snapshot-mainnet-5.tar.zst"
    );
    assert!(ran.contains(&format!("mkdir -p {WORK}")));
    assert!(ran.contains(&get), "{ran:?}");
    assert_eq!(ran.last(), Some(&format!("rm -f {FILE}")));
}

#[test]
fn refusals_change_nothing() {
    let h = fetching();
    h.commands
        .borrow_mut()
        .insert(curl("https://h.example/other.json"), manifest("stokenet"));
    for (words, says) in [
        (vec!["--yes"], "Usage"),
        (vec!["--from=http://h.example/m.json"], "Usage"),
        (vec!["--from=https://h.example/m.json", "--odd"], "Usage"),
        (vec!["--from=https://h.example/m.json", "a", "b"], "Usage"),
        (vec!["--from=https://h.example/other.json"], "for stokenet"),
        (
            vec!["--from=https://h.example/none.json"],
            "not a snapshot manifest",
        ),
        (vec!["--from=https://h.example/a.tar.zst"], "--sha256"),
        (
            vec!["--from=https://h.example/a.zip", &format!("--sha256={SHA}")],
            "not an archive",
        ),
        (
            vec!["--from=https://h.example/m.json", "/etc/x.toml"],
            "not run by",
        ),
    ] {
        let out = run(&h, &words);
        assert!(out.stderr.contains(says), "{words:?}: {out:?}");
    }
    h.free.borrow_mut().insert(LEDGER.into(), 10);
    assert!(
        run(&h, &[&format!("--from={URL}")])
            .stderr
            .contains("no room")
    );
    assert!(
        !h.ran
            .borrow()
            .iter()
            .any(|r| r.starts_with("systemctl") || r.starts_with("mv"))
    );
}

#[test]
fn an_archive_with_its_sha256_is_fetched_as_is() {
    let h = fetching();
    let file = format!("{WORK}/official.tar.lz4");
    let mut c = h.commands.borrow_mut();
    c.insert(format!("sha256sum {file}"), format!("{SHA}  x\n"));
    c.insert(bash(LIST, &[&file, "lz4"]), "state_manager/x\n".into());
    drop(c);
    let from = "--from=file:///mnt/official.tar.lz4";
    let out = run(&h, &[from, &format!("--sha256={SHA}")]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    h.commands
        .borrow_mut()
        .insert(format!("sha256sum {file}"), FAILS.into());
    h.commands.borrow_mut().insert(
        format!("curl -o {file} --proto =https,file --tlsv1.2 -fsSL --retry 3 -- file:///mnt/official.tar.lz4"),
        FAILS.into(),
    );
    let out = run(&h, &[from, &format!("--sha256={SHA}")]);
    assert!(out.stderr.contains("Downloading"), "{out:?}");
}

#[test]
fn the_download_folder_sits_beside_the_ledger() {
    assert_eq!(work_dir(LEDGER), WORK);
    assert_eq!(work_dir("/ledger"), "/var/lib/radixd/snapshot-download");
}

#[test]
fn a_flag_given_twice_or_a_second_file_is_refused() {
    let from = "--from=https://a/s.json";
    assert_eq!(
        words_of(&[from, "--yes", "/f"]),
        Some(("https://a/s.json", None, true, "/f"))
    );
    assert_eq!(
        words_of(&[from]),
        Some(("https://a/s.json", None, false, crate::DEFAULT_CONFIG))
    );
    for words in [
        &[from, "--from=https://b/s.json"][..],
        &[from, "--sha256=aa", "--sha256=bb"],
        &[from, "/f", "/g"],
        &[from, "--no"],
        &["--from=http://a/s.json"],
        &["--yes"],
    ] {
        assert_eq!(words_of(words), None, "{words:?}");
    }
}

/// An archive in a folder the node's user can change may be another one after its check: that
/// user unpacks it, so nothing in it is ever written with root's rights.
#[test]
fn what_the_node_s_user_could_change_is_unpacked_by_that_user() {
    let h = fetching();
    let changes = crate::node_user::CHANGES;
    let mut c = h.commands.borrow_mut();
    c.insert(
        "systemctl show -p User --value radixd".into(),
        "radixd\n".into(),
    );
    c.insert(
        format!("runuser -u radixd -- sh -c {changes} sh {WORK} /srv/radixd"),
        "/srv/radixd\n".into(),
    );
    drop(c);
    let out = run(&h, &[&format!("--from={URL}"), "--yes"]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    let ran = h.ran.borrow();
    let unpacked = bash(UNPACK, &[FILE, "zstd", LEDGER]);
    let as_user = format!("runuser -u radixd -- {unpacked}");
    assert!(ran.contains(&as_user), "{ran:?}");
    assert!(!ran.contains(&unpacked), "{ran:?}");
    assert!(!ran.iter().any(|r| r.starts_with("chown")), "{ran:?}");
}

/// A download folder that an older radix-cli made as root: said, with its correction, instead of a
/// download that fails.
#[test]
fn a_download_folder_the_node_s_user_cannot_write_in_is_told() {
    let h = fetching();
    let changes = crate::node_user::CHANGES;
    let ask = format!("runuser -u radixd -- sh -c {changes} sh {WORK}");
    let mut c = h.commands.borrow_mut();
    c.insert(format!("sha256sum {FILE}"), FAILS.into());
    c.insert(
        "systemctl show -p User --value radixd".into(),
        "radixd\n".into(),
    );
    c.insert(format!("{ask} /srv/radixd"), "/srv/radixd\n".into());
    c.insert(format!("runuser -u radixd -- test -w {WORK}"), FAILS.into());
    drop(c);
    let out = run(&h, &[&format!("--from={URL}")]);
    assert_eq!(out.code, exit::CRITICAL, "{out:?}");
    let correction = format!("chown -R radixd {WORK}");
    assert!(out.stderr.contains(&correction), "{out:?}");
    assert!(!h.ran.borrow().iter().any(|r| r.contains("curl -o")));
}

/// The archive (20 bytes) and what it unpacks to (30) fit in exactly 50.
#[test]
fn just_enough_room_is_enough() {
    for (free, refused) in [(49, true), (50, false)] {
        let h = fetching();
        h.free.borrow_mut().insert(LEDGER.into(), free);
        let out = run(&h, &[&format!("--from={URL}")]);
        assert_eq!(out.stderr.contains("no room"), refused, "{free}: {out:?}");
    }
}
