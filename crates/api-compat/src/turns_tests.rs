#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::Arc;
use std::time::Duration;

use super::{Turns, free_turn, turn};

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Lets every task go as far as it can.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_turn_goes_to_whoever_used_least_lately_and_then_to_whoever_came_first() {
    let turns = Arc::new(Turns::new(1));
    let first = turn(Arc::clone(&turns), ms(900)).await;
    assert!(free_turn(&*turns).is_none());
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    for (name, lately) in [("much", 50), ("some", 5), ("none", 0), ("some, later", 5)] {
        let (turns, said) = (Arc::clone(&turns), said.clone());
        tokio::spawn(async move {
            let _turn = turn(turns, ms(lately)).await;
            said.send(name).unwrap();
        });
        settle().await;
    }
    assert!(order.try_recv().is_err());
    drop(first);
    let mut came = Vec::new();
    for _ in 0..4 {
        came.push(order.recv().await.unwrap());
    }
    assert_eq!(came, ["none", "some", "some, later", "much"]);
    settle().await;
    assert!(free_turn(&*turns).is_some());
}

#[tokio::test]
async fn whoever_gives_up_leaves_the_line_and_loses_no_turn() {
    let turns = Arc::new(Turns::new(1));
    let held = turn(Arc::clone(&turns), ms(0)).await;
    let wait = || tokio::spawn(turn(Arc::clone(&turns), ms(0)));
    let gone = wait();
    settle().await;
    gone.abort();
    settle().await;
    assert!(turns.line().waiting.is_empty());
    // Given a turn, and gone before taking it.
    let mut late = Box::pin(turn(Arc::clone(&turns), ms(0)));
    assert!(waits(&mut late).await);
    drop(held);
    drop(late);
    assert!(free_turn(&*turns).is_some());
}

/// Whether `future`, looked at once, goes on waiting.
async fn waits<F: Future + Unpin>(future: &mut F) -> bool {
    std::future::poll_fn(|cx| {
        let pending = std::pin::Pin::new(&mut *future).poll(cx).is_pending();
        std::task::Poll::Ready(pending)
    })
    .await
}
