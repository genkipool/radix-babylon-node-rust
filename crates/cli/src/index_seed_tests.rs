//! `radixd run`'s seed in its own process, seen from the service: what the API answers
//! meanwhile, how a stop ends the child, and how each way the child can fail is reported.

use super::*;

/// Settings that seed the empty index at `root/index` with `seeder`, from a node database
/// directory that exists.
fn seeding(root: &Path, seeder: Seeder) -> Settings {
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

fn post(index: &IndexService, route: &str) -> (u16, String) {
    let url = format!("http://{}{route}", index.api_addr());
    let answer = ureq::post(&url)
        .config()
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .send("{}")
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
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, Event::SeedError { reason, .. }] if reason.starts_with("ParentGone(")),
        "{events:?}"
    );
}

#[test]
fn a_child_that_fails_without_a_word_is_reported_by_its_exit_status() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("silent"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, Event::SeedError { reason, .. }] if reason.contains('3')),
        "{events:?}"
    );
}

#[test]
fn a_seeder_that_does_not_start_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let missing = Seeder {
        program: root.path().join("no-such-program").into_os_string(),
        args: Vec::new(),
    };
    let index = start(&seeding(root.path(), missing)).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(
            events.as_slice(),
            [Event::Seeding { .. }, Event::SeedError { .. }]
        ),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn an_index_that_does_not_open_after_the_seed_is_reported_not_followed() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder("breaks"))).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(
            events.as_slice(),
            [Event::Seeding { .. }, Event::ReopenError(_)]
        ),
        "{events:?}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(index.take_events(), []);
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn the_seed_command_wants_its_four_words() {
    assert_eq!(
        seed::seed_here(&[]),
        Err("expected 4 arguments, got 0".to_owned())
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

#[test]
fn a_real_seed_from_a_folder_that_is_no_node_database_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let index = start(&seeding(root.path(), stub_seeder(""))).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, Event::SeedError { reason, .. }] if reason.contains("node/CURRENT")),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
}

#[test]
fn a_real_seed_from_an_empty_node_database_is_reported() {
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
    let index = start(&settings).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, Event::SeedError { reason, .. }] if reason == "EmptyNode"),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
}
