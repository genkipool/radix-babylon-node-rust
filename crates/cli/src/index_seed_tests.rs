//! `radixd run`'s seed in its own process, seen from the service: what the API answers
//! meanwhile, how a stop ends the child, and how each way the child can fail is reported.

use super::*;

/// Settings that seed the empty index at `root/index` with `seeder`, from a node database
/// directory that exists.
pub(super) fn seeding(root: &Path, seeder: Seeder) -> Settings {
    let node = root.join("node");
    std::fs::create_dir_all(&node).unwrap();
    let mut s = settings(
        root.join("index").to_str().unwrap(),
        "127.0.0.1:0",
        &broken_node(),
    );
    s.start = IndexStart::Seed;
    s.node_db = Some(node.to_str().unwrap().to_owned());
    s.seeder = seeder;
    s
}

pub(super) fn post(index: &IndexService, route: &str) -> (u16, String) {
    post_body(index, route, "{}")
}

fn post_body(index: &IndexService, route: &str, body: &str) -> (u16, String) {
    let url = format!("http://{}{route}", index.api_addr());
    let answer = ureq::post(&url)
        .config()
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .send(body)
        .unwrap();
    let status = answer.status().as_u16();
    (status, answer.into_body().read_to_string().unwrap())
}

#[test]
fn a_seed_in_its_own_process_is_followed_from_where_it_ended() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("seeds"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 3);
    assert!(
        matches!(
            events.as_slice(),
            [
                Event::Seeding { .. },
                Event::Seeded { version: 7, .. },
                Event::SyncError(_),
                ..
            ]
        ),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), Some(7));
    assert!(!root.path().join("index-seed").exists());
    // Served from the index now, not the waiting answer.
    let (status, body) = post(&index, "/status/network-configuration");
    assert_eq!(status, 200, "{body}");
}

/// `radixd run` starts the index before a new node makes its database: it waits, and says so once.
#[test]
fn an_index_that_starts_before_the_nodes_database_is_filled_once_there_is_one() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("late"))).unwrap();
    let mut events = events_until(&index, |e| !e.is_empty());
    std::thread::sleep(Duration::from_millis(700));
    events.extend(index.take_events());
    assert!(
        matches!(events.as_slice(), [Event::Waiting { .. }]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
    std::fs::write(root.path().join("node/CURRENT"), "").unwrap();
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::Seeded { version: 7, .. }, ..]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), Some(7));
}

#[test]
fn while_the_child_seeds_the_api_waits_and_a_stop_ends_the_child() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("hangs"))).unwrap();
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
    let (status, body) = post(&index, "/status/network-configuration");
    assert_eq!(status, 503, "{body}");
    assert!(body.contains("NotSyncedUpError"), "{body}");
    let asked = Instant::now();
    drop(index);
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "{:?}",
        asked.elapsed()
    );
    // The child is gone: nothing holds the index's lock any more.
    Store::open(&root.path().join("index"), false).unwrap();
}

#[test]
fn a_child_whose_parent_is_not_the_one_named_does_not_seed() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("orphan"))).unwrap();
    let reason = first_failure(&index);
    assert!(
        matches!(&reason, seed::Reason::Said(why) if why.starts_with("ParentGone(")),
        "{reason:?}"
    );
}

/// Why the first seed failed, which was never told to have begun.
fn first_failure(index: &IndexService) -> seed::Reason {
    let events = events_until(index, |e| !e.is_empty());
    match events.first() {
        Some(Event::SeedError { reason, .. }) => reason.clone(),
        _ => panic!("{events:?}"),
    }
}

#[test]
fn a_child_that_ends_without_a_word_is_reported_by_how_it_ended() {
    use std::os::unix::process::ExitStatusExt as _;
    for (mode, code, signal) in [("silent", Some(3), None), ("killed", None, Some(9))] {
        let root = tempfile::tempdir().unwrap();
        let index = start(&seeding(root.path(), stub_seeder(mode))).unwrap();
        let seed::Reason::Ended(status) = first_failure(&index) else {
            panic!("{mode}: told as if it had said something");
        };
        assert_eq!((status.code(), status.signal()), (code, signal), "{mode}");
    }
}

/// What failed may pass: the rows of the seed cut short go, and the next one gets in.
#[test]
fn a_seed_that_fails_halfway_is_deleted_and_tried_again_by_itself() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("halfway"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 5);
    let [
        Event::Seeding { .. },
        Event::SeedError { reason, .. },
        Event::ClearedLeftovers,
        Event::Seeding { .. },
        Event::Seeded { version: 7, .. },
        ..,
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(*reason, seed::Reason::Said("disk full".into()));
    let store = index.store().unwrap();
    let table = radixd_index_store::Table::NfOrder;
    assert_eq!(store.scan_prefix(table, b"").unwrap(), []);
}

#[test]
fn a_seed_that_is_done_and_left_nothing_is_a_failure() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("nothing"))).unwrap();
    assert_eq!(first_failure(&index), seed::Reason::Said("NoCursor".into()));
}

#[test]
fn a_seeder_that_does_not_start_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let missing = Seeder {
        program: root.path().join("no-such-program").into_os_string(),
        args: Vec::new(),
    };
    let index = start(&seeding(root.path(), missing)).unwrap();
    assert!(matches!(first_failure(&index), seed::Reason::Said(_)));
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn an_index_that_does_not_open_after_the_seed_is_reported_and_tried_again() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("breaks"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 3);
    assert!(
        matches!(
            events.as_slice(),
            [
                Event::Seeding { .. },
                Event::ReopenError { .. },
                Event::ReopenError { .. },
                ..
            ]
        ),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn the_seed_command_wants_its_four_words() {
    assert_eq!(
        seed::seed_here(&[]),
        Err(seed::NotSeeded::Failed(
            "expected 4 arguments, got 0".to_owned()
        ))
    );
}

#[test]
fn the_seed_command_is_told_apart_and_a_failed_seed_exits_with_failure() {
    let words = |w: &[&str]| w.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
    assert!(seed::seed_child(words(&["radixd", "run"])).is_none());
    assert!(seed::seed_child(words(&["radixd"])).is_none());
    // Wrong arguments: the child says why and fails.
    let code = seed::seed_child(words(&["radixd", "index-seed", "only-one"]));
    assert_eq!(
        format!("{code:?}"),
        format!("{:?}", Some(std::process::ExitCode::FAILURE))
    );
}

/// Looks at the index of `settings`, under `root`, for a while: that it waits is all it says, once.
fn assert_waits(root: &Path, settings: &Settings) {
    let index = start(settings).unwrap();
    let mut events = events_until(&index, |e| !e.is_empty());
    std::thread::sleep(Duration::from_secs(1));
    events.extend(index.take_events());
    assert!(
        matches!(events.as_slice(), [Event::Waiting { .. }]),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
    after_a_try(root);
}

#[test]
fn a_real_seed_waits_for_a_node_that_has_no_database_yet() {
    let root = tempfile::tempdir().unwrap();
    assert_waits(root.path(), &seeding(root.path(), stub_seeder("")));
}

#[test]
fn a_real_seed_waits_for_a_node_whose_database_is_empty() {
    let root = tempfile::tempdir().unwrap();
    let settings = seeding(root.path(), stub_seeder(""));
    // The node's families, all empty: the database opens, the seed finds no ledger.
    let mut options = rocksdb::Options::default();
    options.create_if_missing(true);
    options.create_missing_column_families(true);
    let families = [
        radixd_state_seed::node_db::SUBSTATES,
        radixd_state_seed::node_db::ANCESTRY,
        radixd_state_seed::node_db::IDENTIFIERS,
        radixd_state_seed::node_db::RECEIPTS,
        radixd_state_seed::node_db::TREE,
        radixd_state_seed::node_db::RAW_TRANSACTIONS,
        radixd_state_seed::node_db::SUBINTENTS,
    ];
    drop(rocksdb::DB::open_cf(&options, root.path().join("node"), families).unwrap());
    assert_waits(root.path(), &settings);
}

/// A client that gets a status 500 has a `trace_id` in hand: the log names that same one, with
/// what failed and what the node had said.
#[test]
fn a_500_of_the_api_leaves_its_trace_id_and_its_cause_for_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let node = node_answering("503 Service Unavailable", r#"{"message":"starting up"}"#);
    let s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &node);
    let index = start(&s).unwrap();
    let preview = r#"{"manifest":"DROP_ALL_PROOFS;","start_epoch_inclusive":5,
        "end_epoch_exclusive":9,"nonce":7,"tip_percentage":0,"signer_public_keys":[],
        "flags":{"use_free_credit":true}}"#;
    let (status, body) = post_body(&index, "/transaction/preview", preview);
    assert_eq!(status, 500, "{body}");
    let answer: serde_json::Value = serde_json::from_str(&body).unwrap();
    let faults = radixd_api_compat::faults::due(Instant::now());
    let fault = (faults.iter())
        .find(|f| f.what.contains("preview"))
        .unwrap_or_else(|| panic!("{faults:?}"));
    assert_eq!(answer["trace_id"], fault.trace_id.as_str());
    assert!(
        fault.cause.contains("503") && fault.cause.contains("starting up"),
        "{fault:?}"
    );
}

#[test]
fn a_seed_that_goes_on_is_told_with_its_time_and_what_it_has_written() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.sst"), vec![0_u8; 3 << 20]).unwrap();
    std::fs::write(dir.path().join("b.sst"), vec![0_u8; 1 << 20]).unwrap();
    let told = seed::still(Duration::from_secs(1259), dir.path());
    assert_eq!(
        told,
        Event::StillSeeding {
            minutes: 20,
            mib: 4
        }
    );
    let gone = seed::still(Duration::from_secs(60), Path::new("/nowhere/at/all"));
    assert_eq!(gone, Event::StillSeeding { minutes: 1, mib: 0 });
}

#[test]
fn a_seed_that_takes_long_is_told_again_and_again_until_it_is_stopped() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("index");
    drop(Store::open(&dir, true).unwrap());
    let from = Seed {
        node_db: root.path().display().to_string(),
        secondary: root.path().join("scratch").display().to_string(),
    };
    let (stop, events) = (AtomicBool::new(false), Mutex::new(Vec::new()));
    let still = || {
        let events = events.lock().unwrap();
        let told = |e: &&Event| matches!(e, Event::StillSeeding { .. });
        events.iter().filter(told).count()
    };
    let seeder = stub_seeder("hangs");
    let every = (dir.to_str().unwrap(), Duration::from_millis(150));
    std::thread::scope(|scope| {
        let seed = scope.spawn(|| seed::fill(every, &from, &seeder, &stop, &events));
        let until = Instant::now() + Duration::from_secs(20);
        while still() < 2 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::Relaxed);
        assert_eq!(seed.join().unwrap(), seed::Filled::Stopped);
    });
    assert!(still() >= 2, "{events:?}");
}

#[test]
fn an_index_that_keeps_up_tells_the_api_the_top_and_the_operator_once() {
    let (tip, events) = (NodeTip::new(), Mutex::new(Vec::new()));
    let mut telling = telling::Telling::default();
    let top = radixd_sync::NodeTop {
        top: 9,
        target: Some(9),
    };
    let start = Instant::now();
    for seconds in [0, 3600, 3601] {
        let now = start + Duration::from_secs(seconds);
        life::keeps_up(top, now, &tip, &mut telling, &events);
    }
    let events = events.into_inner().unwrap();
    assert_eq!(events, [Event::InStep { version: 9 }]);
}

#[test]
fn an_index_that_is_behind_tells_how_it_advances_now_and_then() {
    let events = Mutex::new(Vec::new());
    let mut telling = telling::Telling::default();
    let start = Instant::now();
    for (seconds, version) in [(0, 1000), (599, 60_000), (600, 61_000), (601, 61_100)] {
        let now = start + Duration::from_secs(seconds);
        life::catches_up(version, now, &mut telling, &events);
    }
    let (version, rate) = (61_000, 100);
    let told = Event::CatchingUp { version, rate };
    assert_eq!(events.into_inner().unwrap(), [told]);
}

/// The first page of mainnet's ledger, from a node that then has no other to give.
#[test]
fn the_pages_of_the_node_are_taken_as_they_come() {
    let dir = tempfile::tempdir().unwrap();
    let page = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let node = node_answering("200 OK", &String::from_utf8(page).unwrap());
    let mut s = settings(dir.path().to_str().unwrap(), "127.0.0.1:0", &node);
    s.network = Network::Mainnet;
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| !e.is_empty());
    assert_eq!(index.indexed_version(), Some(9), "{events:?}");
}

/// A node with nothing on its ledger yet: followed, with nothing to say and nothing written.
#[test]
fn a_node_with_an_empty_ledger_is_followed_without_a_word() {
    let dir = tempfile::tempdir().unwrap();
    let node = node_answering(
        "200 OK",
        r#"{"from_state_version":1,"max_ledger_state_version":0,"transactions":[]}"#,
    );
    let index = start(&settings(
        dir.path().to_str().unwrap(),
        "127.0.0.1:0",
        &node,
    ))
    .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(index.take_events(), []);
    assert_eq!(index.indexed_version(), None);
}
