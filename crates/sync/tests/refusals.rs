//! A node that refuses or sends a bad page stops the sync with nothing written.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;

use radixd_index_store::Store;
use radixd_indexer::Pipeline;
use radixd_sync::{NodeTop, Source, SyncError, follow_stream, follow_tip};

/// Answers every request with `status` and `body`, on a fresh local port.
fn node(status: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut request = vec![0; length];
            reader.read_exact(&mut request).unwrap();
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    url
}

fn sync_against(url: String) -> (Result<radixd_sync::Progress, SyncError>, Option<u64>) {
    sync_with(url, |_| {})
}

/// [`sync_against`] with the source changed by `adjust`.
fn sync_with(
    url: String,
    adjust: impl FnOnce(&mut Source),
) -> (Result<radixd_sync::Progress, SyncError>, Option<u64>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    let mut source = Source {
        core_api: url,
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 20,
        ahead: 2,
        system_api: None,
        attempts: 1,
    };
    adjust(&mut source);
    let result = follow_stream(&mut pipeline, &source, 100, |_| {});
    (result, store.cursor().unwrap())
}

#[test]
fn a_pruned_node_stops_the_sync() {
    let (result, cursor) = sync_against(node("410 Gone", r#"{"code":410,"message":"pruned"}"#));
    assert!(
        matches!(result, Err(SyncError::Http(ref e)) if e.contains("410")),
        "{result:?}"
    );
    assert_eq!(cursor, None);
}

#[test]
fn a_page_over_the_byte_limit_stops_the_sync() {
    let url = node("200 OK", r#"{"transactions":[]}"#);
    let (result, cursor) = sync_with(url, |s| s.max_page_bytes = 4);
    assert!(matches!(result, Err(SyncError::Http(_))), "{result:?}");
    assert_eq!(cursor, None);
}

#[test]
fn a_request_the_node_would_refuse_is_not_sent() {
    // Nothing listens there: the refusal comes before any request.
    let (result, cursor) = sync_with("http://127.0.0.1:9".into(), |s| s.limit = 0);
    assert!(matches!(result, Err(SyncError::Request(_))), "{result:?}");
    assert_eq!(cursor, None);
}

#[test]
fn a_page_that_is_not_the_stream_stops_the_sync() {
    let (result, cursor) = sync_against(node("200 OK", r#"{"transactions":"nope"}"#));
    assert!(matches!(result, Err(SyncError::Page(_))), "{result:?}");
    assert_eq!(cursor, None);
}

#[test]
fn following_the_tip_polls_the_same_top_and_reports_it_once_committed() {
    // Nothing on the ledger yet: every page is empty at top 0; the System API says the
    // network is at 7. The follower must keep asking until told to stop, report the node's top
    // and target each time it finds nothing new, and write nothing.
    let core = node(
        "200 OK",
        r#"{"from_state_version":1,"max_ledger_state_version":0,"transactions":[]}"#,
    );
    let system = node(
        "200 OK",
        r#"{"sync_status":{"current_state_version":0,"target_state_version":7}}"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    let source = Source {
        core_api: core,
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 20,
        ahead: 2,
        system_api: Some(system),
        attempts: 1,
    };
    let seen = std::sync::Mutex::new(Vec::new());
    let keep_going = || seen.lock().unwrap().len() < 3;
    let on_top = |top: NodeTop| seen.lock().unwrap().push(top);
    let progress = follow_tip(
        &mut pipeline,
        &source,
        std::time::Duration::from_millis(10),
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
    let core = node("410 Gone", r#"{"code":410,"message":"pruned"}"#);
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    let source = Source {
        core_api: core,
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 20,
        ahead: 2,
        system_api: None,
        attempts: 1,
    };
    let result = follow_tip(
        &mut pipeline,
        &source,
        std::time::Duration::from_millis(10),
        &|| true,
        &|_| panic!("nothing was committed"),
        |_| {},
    );
    assert!(
        matches!(result, Err(SyncError::Http(ref e)) if e.contains("410")),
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
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store, 16).unwrap();
    let source = Source {
        core_api: down,
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 20,
        ahead: 2,
        system_api: None,
        attempts: 5,
    };
    let began = std::time::Instant::now();
    let keep_going = || began.elapsed() < std::time::Duration::from_millis(300);
    let result = follow_tip(
        &mut pipeline,
        &source,
        std::time::Duration::from_millis(10),
        &keep_going,
        &|_| panic!("nothing was committed"),
        |_| {},
    );
    // Stopping is not an error, even in the middle of the attempts.
    assert_eq!(result.unwrap().pages, 0);
    // Without the stop the five attempts would take 15 s.
    assert!(
        began.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
}
