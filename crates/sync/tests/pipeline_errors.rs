//! A page the node sends that the pipeline refuses (here a real mainnet genesis page with one
//! identifier byte changed) ends the sync with that error, also while following the tip, where
//! the downloader keeps reporting the top into a channel nobody reads any more.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use radixd_index_store::Store;
use radixd_indexer::Pipeline;
use radixd_sync::{Source, SyncError, follow_stream, follow_tip};

/// Mainnet's genesis page (versions 1 to 9) with byte 15 of version 1's identifiers changed,
/// so its transaction hash no longer verifies.
fn tampered_genesis() -> String {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let mut page: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let field = &mut page["transactions"][0]["identifiers_sbor_base64"];
    let mut chars: Vec<char> = field.as_str().unwrap().chars().collect();
    // Base64 character 20 carries bits of bytes 15 and 16.
    chars[20] = if chars[20] == 'A' { 'B' } else { 'A' };
    *field = serde_json::Value::String(chars.into_iter().collect());
    page.to_string()
}

/// A node whose ledger is the tampered genesis: the page from version 1, then nothing new.
fn node() -> String {
    let genesis = tampered_genesis();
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
            let asked: serde_json::Value = serde_json::from_slice(&request).unwrap();
            let body = if asked["from_state_version"] == 1 {
                genesis.clone()
            } else {
                r#"{"from_state_version":10,"max_ledger_state_version":9,"transactions":[]}"#
                    .to_owned()
            };
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    url
}

fn source() -> Source {
    Source {
        core_api: node(),
        network: "mainnet".into(),
        limit: 1000,
        max_page_bytes: 1 << 25,
        ahead: 2,
        system_api: None,
        attempts: 1,
    }
}

fn is_pipeline_error(result: &Result<radixd_sync::Progress, SyncError>) -> bool {
    matches!(result, Err(SyncError::Pipeline(_)))
}

#[test]
fn a_refused_page_ends_the_sync_with_its_error() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let mut pipeline = Pipeline::resume(Arc::clone(&store), 16).unwrap();
    let result = follow_stream(&mut pipeline, &source(), 9, |_| {});
    assert!(is_pipeline_error(&result), "{result:?}");
    assert_eq!(store.cursor().unwrap(), None);
}

#[test]
fn a_refused_page_while_following_the_tip_ends_it_without_a_stop() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(dir.path(), false).unwrap());
    let source = source();
    let stop = Arc::new(AtomicBool::new(false));
    let (told, outcome) = std::sync::mpsc::channel();
    {
        let stop = Arc::clone(&stop);
        let store = Arc::clone(&store);
        std::thread::spawn(move || {
            let mut pipeline = Pipeline::resume(store, 16).unwrap();
            let keep_going = || !stop.load(Ordering::Relaxed);
            // Polls fast so the downloader fills the channel with tops long before the end.
            let result = follow_tip(
                &mut pipeline,
                &source,
                Duration::from_millis(5),
                &keep_going,
                &|_| {},
                |_| {},
            );
            told.send(result).unwrap();
        });
    }
    let result = outcome.recv_timeout(Duration::from_secs(60));
    stop.store(true, Ordering::Relaxed);
    let result = result.expect("follow_tip must return after a pipeline error");
    assert!(is_pipeline_error(&result), "{result:?}");
    assert_eq!(store.cursor().unwrap(), None);
}
