//! An index the node has pruned past: emptied and filled again by itself when it came from a seed
//! and can come from one again, told to the operator otherwise.

use super::seed_tests::{post, seeding};
use super::*;

/// The version the index under test stands at, with a row a refilled one must not have.
const OLD: u64 = 3;

/// Settings over an index that stands at [`OLD`], seeded there or filled from genesis, whose
/// node has pruned what comes next.
fn left_behind(root: &Path, seeded: bool) -> Settings {
    let mut s = seeding(root, stub_seeder("at-seven"));
    s.core_api = node_answering("410 Gone", "{}");
    let store = Store::open(Path::new(&s.dir), true).unwrap();
    let mut batch = if seeded {
        seeded_at(OLD)
    } else {
        radixd_index_store::Batch::new(OLD, OLD)
    };
    batch.put(radixd_index_store::Table::NfOrder, vec![1; 40], vec![1]);
    store.commit(&batch).unwrap();
    s
}

/// The version asked for: the stream is verified from the last epoch start the index knows, and
/// these know none.
const ASKED: u64 = 1;

fn pruned(s: &Settings) -> Event {
    Event::SyncError(Failure::Pruned {
        version: ASKED,
        dir: s.dir.clone(),
    })
}

#[test]
fn a_seeded_index_the_node_has_pruned_past_is_emptied_and_filled_again_by_itself() {
    let root = tempfile::tempdir().unwrap();
    let s = left_behind(root.path(), true);
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 4);
    let [
        Event::Refilling { version, .. },
        Event::Seeding { .. },
        Event::Seeded { version: 7, .. },
        last,
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(*version, ASKED);
    // Pruned past again without ever having kept up: told, and not filled over and over.
    let (version, dir) = (ASKED, s.dir.clone());
    assert_eq!(*last, Event::SyncError(Failure::Overtaken { version, dir }));
    std::thread::sleep(RETRY + Duration::from_secs(1));
    assert_eq!(index.take_events(), []);
    // The new index is the one read and served, without the old one's rows.
    assert_eq!(index.indexed_version(), Some(7));
    let store = index.store().unwrap();
    let table = radixd_index_store::Table::NfOrder;
    assert_eq!(store.scan_prefix(table, b"").unwrap(), []);
    let (status, body) = post(&index, "/status/network-configuration");
    assert_eq!(status, 200, "{body}");
}

#[test]
fn while_it_is_filled_again_the_api_waits() {
    let root = tempfile::tempdir().unwrap();
    let mut s = left_behind(root.path(), true);
    s.seeder = stub_seeder("hangs");
    let index = start(&s).unwrap();
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(
            events.as_slice(),
            [Event::Refilling { .. }, Event::Seeding { .. }]
        ),
        "{events:?}"
    );
    assert_eq!(index.indexed_version(), None);
    let (status, body) = post(&index, "/status/network-configuration");
    assert_eq!(status, 503, "{body}");
}

/// Its history cannot be had again from this node: deleting it is the operator's to decide.
#[test]
fn an_index_filled_from_genesis_or_not_to_be_seeded_is_never_emptied_by_itself() {
    for (seeded, start_as, has_db) in [
        (false, IndexStart::Seed, true),
        (true, IndexStart::Genesis, true),
        (true, IndexStart::Seed, false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut s = left_behind(root.path(), seeded);
        s.start = start_as;
        s.node_db = s.node_db.filter(|_| has_db);
        let index = start(&s).unwrap();
        let events = events_until(&index, |e| !e.is_empty());
        assert_eq!(events, [pruned(&s)]);
        assert_eq!(index.indexed_version(), Some(OLD));
    }
}

/// A reader still at work holds the index: it is waited for, and a stop does not wait.
#[test]
fn an_index_still_being_read_is_not_emptied_under_its_reader() {
    let root = tempfile::tempdir().unwrap();
    let s = left_behind(root.path(), true);
    let index = start(&s).unwrap();
    let reader = index.store();
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::Refilling { .. }]),
        "{events:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(index.take_events(), []);
    let store = reader.unwrap();
    assert_eq!(store.cursor(), Ok(Some(OLD)));
    drop(store);
    let events = events_until(&index, |e| e.len() >= 2);
    assert!(
        matches!(events.as_slice(), [Event::Seeding { .. }, ..]),
        "{events:?}"
    );
}

#[test]
fn a_stop_does_not_wait_for_the_reader() {
    let root = tempfile::tempdir().unwrap();
    let s = left_behind(root.path(), true);
    let index = start(&s).unwrap();
    let reader = index.store();
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::Refilling { .. }]),
        "{events:?}"
    );
    let asked = Instant::now();
    index.stop();
    assert!(asked.elapsed() < Duration::from_secs(5));
    drop(reader);
}
