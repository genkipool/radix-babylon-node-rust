//! A page the node sends that the pipeline refuses (here a real mainnet genesis page with one
//! identifier byte changed) ends the sync with that error, also while following the tip, where
//! the downloader keeps reporting the top into a channel nobody reads any more.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions: a failure is the test failing"
)]

mod common;

use radixd_index_store::Rows;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{Node, empty_index, genesis, source};
use radixd_sync::{SyncError, follow_stream, follow_tip};

/// Mainnet's genesis page (versions 1 to 9) with byte 15 of version 1's identifiers changed,
/// so its transaction hash no longer verifies.
fn tampered_genesis() -> String {
    let mut page: serde_json::Value = serde_json::from_str(&genesis()).unwrap();
    let field = &mut page["transactions"][0]["identifiers_sbor_base64"];
    let mut chars: Vec<char> = field.as_str().unwrap().chars().collect();
    // Base64 character 20 carries bits of bytes 15 and 16.
    chars[20] = if chars[20] == 'A' { 'B' } else { 'A' };
    *field = serde_json::Value::String(chars.into_iter().collect());
    page.to_string()
}

fn is_pipeline_error(result: &Result<radixd_sync::Progress, SyncError>) -> bool {
    matches!(result, Err(SyncError::Pipeline(_)))
}

#[test]
fn a_refused_page_ends_the_sync_with_its_error() {
    let (_dir, store, mut pipeline) = empty_index();
    let node = Node::with_genesis(tampered_genesis());
    let result = follow_stream(&mut pipeline, &source(&node.url), 9, |_| {});
    assert!(is_pipeline_error(&result), "{result:?}");
    assert_eq!(store.cursor().unwrap(), None);
}

#[test]
fn a_refused_page_while_following_the_tip_ends_it_without_a_stop() {
    let (_dir, store, mut pipeline) = empty_index();
    let source = source(&Node::with_genesis(tampered_genesis()).url);
    let stop = Arc::new(AtomicBool::new(false));
    let (told, outcome) = std::sync::mpsc::channel();
    {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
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
