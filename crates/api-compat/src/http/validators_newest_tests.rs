use std::time::Duration;

use tokio::sync::oneshot;

use super::*;

async fn at(newest: &Newest, version: u64, text: &'static str) -> Option<Bytes> {
    let read = || async move { Ok(Bytes::from_static(text.as_bytes())) };
    newest.at(version, read).await
}

#[tokio::test]
async fn the_list_is_read_once_for_each_version_and_a_failure_is_not_kept() {
    let newest = Newest::default();
    let failed = newest.at(7, || async { Err(internal("no")) }).await;
    assert_eq!(failed, None);
    for (version, text, told) in [
        (7, "seven", "seven"),
        (7, "not read", "seven"),
        // Asked with a view taken before: what is newest is told.
        (6, "not read", "seven"),
        (8, "eight", "eight"),
        (8, "not read", "eight"),
    ] {
        let answer = at(&newest, version, text).await;
        assert_eq!(answer.as_deref(), Some(told.as_bytes()), "at {version}");
    }
}

/// Whoever asks while it is being read is told the same, and the read goes on without whoever
/// asked first.
#[tokio::test]
async fn the_list_being_read_is_told_to_all_who_wait_for_it() {
    let newest = Arc::new(Newest::default());
    let (go, gone) = oneshot::channel::<()>();
    let slow = || async move {
        let _ = gone.await;
        Ok(Bytes::from_static(b"slow"))
    };
    let first = tokio::time::timeout(Duration::from_millis(1), newest.at(7, slow)).await;
    assert!(first.is_err(), "it was told before it was read");
    let waiting: Vec<_> = (0..3)
        .map(|_| {
            let newest = Arc::clone(&newest);
            tokio::spawn(async move { at(&newest, 7, "not read").await })
        })
        .collect();
    tokio::task::yield_now().await;
    let _ = go.send(());
    for told in waiting {
        let told = told.await.ok().flatten();
        assert_eq!(told.as_deref(), Some(b"slow".as_slice()));
    }
}

/// The read is of nobody: the client whose request started it does not pay for it.
#[tokio::test]
async fn nobody_pays_for_what_all_are_told() {
    use crate::cost::{Payer as _, Work, measured, paid_by, tests::Paid};
    let paid = Arc::new(Paid::default());
    let newest = Newest::default();
    let read = || async {
        measured(Work::Reads, || {
            std::thread::sleep(Duration::from_millis(20))
        })();
        Ok(Bytes::from_static(b"told"))
    };
    let answer = paid_by(Arc::clone(&paid) as _, newest.at(7, read)).await;
    assert!(answer.is_some());
    assert_eq!(paid.lately(Work::Reads), Duration::ZERO);
}
