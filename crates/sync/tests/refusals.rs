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
use radixd_sync::{Source, SyncError, follow_stream};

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
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(store.clone(), 16).unwrap();
    let source = Source {
        core_api: url,
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 20,
        ahead: 2,
        attempts: 1,
    };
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
fn a_page_that_is_not_the_stream_stops_the_sync() {
    let (result, cursor) = sync_against(node("200 OK", r#"{"transactions":"nope"}"#));
    assert!(matches!(result, Err(SyncError::Page(_))), "{result:?}");
    assert_eq!(cursor, None);
}
