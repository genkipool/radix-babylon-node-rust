//! Whether an empty index is filled, by what the node answers when asked for its ledger: an
//! official node does not serve it, and an index filled from one would never follow it.

use super::seed_tests::seeding;
use super::*;

/// The index of a node that answers `status`, or of none if there is no status.
fn index_of(root: &Path, status: Option<&str>) -> IndexService {
    let mut s = seeding(root, stub_seeder("seeds"));
    s.core_api = status.map_or_else(
        || "http://127.0.0.1:1".to_owned(),
        |status| node_answering(status, "{}"),
    );
    start(&s).unwrap()
}

#[test]
fn an_index_is_not_filled_from_a_node_that_would_not_feed_it_and_that_is_said_once() {
    let root = tempfile::tempdir().unwrap();
    let index = index_of(root.path(), Some("404 Not Found"));
    let events = events_until(&index, |e| !e.is_empty());
    assert!(
        matches!(events.as_slice(), [Event::NotFed { .. }]),
        "{events:?}"
    );
    // Asked several times more by now.
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(index.take_events(), []);
    assert_eq!(index.indexed_version(), None);
}

/// Refusing the empty question is what a node that serves the ledger does; a silent one is waited
/// for, not for ever.
#[test]
fn an_index_is_filled_if_the_node_serves_its_ledger_or_does_not_say() {
    for status in [Some("422 Unprocessable Entity"), Some("200 OK"), None] {
        let root = tempfile::tempdir().unwrap();
        let index = index_of(root.path(), status);
        let events = events_until(&index, |e| e.len() >= 2);
        assert!(
            matches!(
                events.as_slice(),
                [Event::Seeding { .. }, Event::Seeded { version: 7, .. }, ..]
            ),
            "{status:?}: {events:?}"
        );
    }
}

/// The node starts later than radixd does, and turns out to be an official one.
#[test]
fn a_node_that_is_starting_is_waited_for() {
    let node = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut s = seeding(root.path(), stub_seeder("seeds"));
    s.core_api = format!("http://{}", node.local_addr().unwrap());
    let index = start(&s).unwrap();
    // The first question gets no answer.
    drop(node.accept().unwrap());
    answer_all(node, "404 Not Found", "{}");
    let events = events_until(&index, |e| !e.is_empty());
    assert_eq!(events, [Event::NotFed { node: s.core_api }]);
}

/// A stop while the node says nothing ends the wait: nothing is filled on the way out.
#[test]
fn a_stop_while_the_node_is_waited_for_fills_nothing() {
    let node = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = tempfile::tempdir().unwrap();
    // Told as an error as soon as it is tried, however soon the stop ends it.
    let seeder = Seeder {
        program: root.path().join("none").into_os_string(),
        args: Vec::new(),
    };
    let mut s = seeding(root.path(), seeder);
    s.core_api = format!("http://{}", node.local_addr().unwrap());
    let index = start(&s).unwrap();
    drop(node.accept().unwrap());
    let events = Arc::clone(&index.events);
    index.stop();
    assert_eq!(*events.lock().unwrap(), []);
}
