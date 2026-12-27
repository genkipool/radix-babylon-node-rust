//! A node that refuses or sends a bad page stops the sync with nothing written.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

mod common;

use radixd_index_store::Rows;
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{Node, empty_index, genesis, source};
use radixd_sync::{NodeTop, Source, SyncError, follow_stream, follow_tip};

/// The answer of a node with nothing on its ledger yet.
const EMPTY: &str = r#"{"from_state_version":1,"max_ledger_state_version":0,"transactions":[]}"#;
const PRUNED: &str = r#"{"code":410,"message":"pruned"}"#;

/// What [`follow_stream`] answers against `core_api`, with the source changed by `adjust`, and
/// the index's cursor after it.
fn sync_with(
    core_api: &str,
    adjust: impl FnOnce(&mut Source),
) -> (Result<radixd_sync::Progress, SyncError>, Option<u64>) {
    let (_dir, store, mut pipeline) = empty_index();
    let mut source = source(core_api);
    adjust(&mut source);
    let result = follow_stream(&mut pipeline, &source, 100, |_| {});
    (result, store.cursor().unwrap())
}

/// An official node: told as what it is, not as a failed request, and not asked again.
#[test]
fn a_node_that_does_not_serve_its_ledger_stops_the_sync() {
    let node = Node::always("404 Not Found", r#"{"code":404,"message":"Not found!"}"#);
    let (result, cursor) = sync_with(&node.url, |s| s.attempts = 3);
    assert!(matches!(result, Err(SyncError::NotServed)), "{result:?}");
    assert_eq!(cursor, None);
    assert_eq!(node.asked(), 1, "nothing is asked after a refusal");
}

#[test]
fn a_pruned_node_stops_the_sync() {
    let node = Node::always("410 Gone", PRUNED);
    let (result, cursor) = sync_with(&node.url, |s| s.attempts = 3);
    assert!(
        matches!(result, Err(SyncError::Pruned { from: 1 })),
        "{result:?}"
    );
    assert_eq!(cursor, None);
    assert_eq!(node.asked(), 1, "nothing is asked after a refusal");
}

#[test]
fn a_page_over_the_byte_limit_stops_the_sync() {
    let node = Node::always("200 OK", r#"{"transactions":[]}"#);
    let (result, cursor) = sync_with(&node.url, |s| s.max_page_bytes = 4);
    assert!(matches!(result, Err(SyncError::Http(_))), "{result:?}");
    assert_eq!(cursor, None);
}

#[test]
fn a_request_the_node_would_refuse_is_not_sent() {
    // Nothing listens there: the refusal comes before any request.
    let (result, cursor) = sync_with("http://127.0.0.1:9", |s| s.limit = 0);
    assert!(matches!(result, Err(SyncError::Request(_))), "{result:?}");
    assert_eq!(cursor, None);
}

#[test]
fn a_page_that_is_not_the_stream_stops_the_sync() {
    let node = Node::always("200 OK", r#"{"transactions":"nope"}"#);
    let (result, cursor) = sync_with(&node.url, |_| {});
    assert!(matches!(result, Err(SyncError::Page(_))), "{result:?}");
    assert_eq!(cursor, None);
}

#[test]
fn following_the_tip_polls_the_same_top_and_reports_it_once_committed() {
    // Nothing on the ledger yet: every page is empty at top 0; the System API says the
    // network is at 7. The follower must keep asking until told to stop, report the node's top
    // and target each time it finds nothing new, and write nothing.
    let core = Node::always("200 OK", EMPTY);
    let system = Node::always(
        "200 OK",
        r#"{"sync_status":{"current_state_version":0,"target_state_version":7}}"#,
    );
    let (_dir, store, mut pipeline) = empty_index();
    let source = Source {
        system_api: Some(system.url.clone()),
        ..source(&core.url)
    };
    let seen = Mutex::new(Vec::new());
    let keep_going = || seen.lock().unwrap().len() < 3;
    let on_top = |top: NodeTop| seen.lock().unwrap().push(top);
    let progress = follow_tip(
        &mut pipeline,
        &source,
        Duration::from_millis(10),
        &keep_going,
        &on_top,
        |_| {},
    )
    .unwrap();
    assert_eq!(progress.pages, 0);
    let seen = seen.into_inner().unwrap();
    assert!(seen.len() >= 3, "{seen:?}");
    assert!(
        seen.iter().all(|t| *t
            == NodeTop {
                top: 0,
                target: Some(7)
            }),
        "{seen:?}"
    );
    assert_eq!(store.cursor().unwrap(), None);
}

#[test]
fn following_the_tip_stops_on_a_refusal() {
    let core = Node::always("410 Gone", PRUNED);
    let (_dir, _store, mut pipeline) = empty_index();
    let source = source(&core.url);
    let result = follow_tip(
        &mut pipeline,
        &source,
        Duration::from_millis(10),
        &|| true,
        &|_| panic!("nothing was committed"),
        |_| {},
    );
    assert!(
        matches!(result, Err(SyncError::Pruned { from: 1 })),
        "{result:?}"
    );
}

#[test]
fn a_stop_ends_the_waits_between_attempts() {
    // A node that is down: every attempt fails and waits 1, 2, 4… s before the next.
    let down = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let (_dir, _store, mut pipeline) = empty_index();
    let source = Source {
        attempts: 5,
        ..source(&down)
    };
    let began = Instant::now();
    let keep_going = || began.elapsed() < Duration::from_millis(300);
    let result = follow_tip(
        &mut pipeline,
        &source,
        Duration::from_millis(10),
        &keep_going,
        &|_| panic!("nothing was committed"),
        |_| {},
    );
    // Stopping is not an error, even in the middle of the attempts.
    assert_eq!(result.unwrap().pages, 0);
    // Without the stop the five attempts would take 15 s.
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn a_sync_already_at_its_end_asks_nothing_and_tells_where_it_stands() {
    let (_dir, store, mut pipeline) = empty_index();
    let node = Node::with_genesis(genesis());
    let source = source(&node.url);
    let first = follow_stream(&mut pipeline, &source, 9, |_| {}).unwrap();
    assert_eq!((first.pages, first.last_version), (1, 9));
    assert_eq!((first.verified, first.written), (9, 9));
    assert_eq!((store.cursor().unwrap(), node.asked()), (Some(9), 1));
    let again = follow_stream(&mut pipeline, &source, 9, |_| {}).unwrap();
    assert_eq!((again.pages, again.last_version), (0, 9));
    assert_eq!(node.asked(), 1);
}

/// The target reported of a node whose System API answers `status`.
fn target_reported(status: &'static str) -> Option<u64> {
    let core = Node::always("200 OK", EMPTY);
    let system = Node::always("200 OK", status);
    let (_dir, _store, mut pipeline) = empty_index();
    let source = Source {
        system_api: Some(system.url.clone()),
        ..source(&core.url)
    };
    let seen = Mutex::new(None);
    let keep_going = || seen.lock().unwrap().is_none();
    let on_top = |top: NodeTop| *seen.lock().unwrap() = Some(top.target);
    let poll = Duration::from_millis(5);
    follow_tip(&mut pipeline, &source, poll, &keep_going, &on_top, |_| {}).unwrap();
    seen.into_inner().unwrap().unwrap()
}

#[test]
fn a_node_that_has_just_started_does_not_know_its_target() {
    let answers = [
        r#"{"sync_status":{"target_state_version":0}}"#,
        r#"{"sync_status":{"target_state_version":1}}"#,
    ];
    assert_eq!(answers.map(target_reported), [None, Some(1)]);
}

#[test]
fn the_network_s_top_is_asked_at_most_once_a_second() {
    let core = Node::always("200 OK", EMPTY);
    let system = Node::always("200 OK", r#"{"sync_status":{"target_state_version":7}}"#);
    let (_dir, _store, mut pipeline) = empty_index();
    let source = Source {
        system_api: Some(system.url.clone()),
        ..source(&core.url)
    };
    let began = Instant::now();
    let tops = Mutex::new(0);
    let keep_going = || *tops.lock().unwrap() < 30 || system.asked() < 2;
    let poll = Duration::from_millis(5);
    let on_top = |_| *tops.lock().unwrap() += 1;
    follow_tip(&mut pipeline, &source, poll, &keep_going, &on_top, |_| {}).unwrap();
    let seconds = began.elapsed().as_secs() as usize;
    assert!(seconds >= 1, "asked again within the second");
    assert!(
        system.asked() <= seconds + 1,
        "{} in {seconds} s",
        system.asked()
    );
}
