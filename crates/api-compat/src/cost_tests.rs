#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Busy, LONGEST_WAIT, Payer, measured, paid_by, read_turn, still_paid, turn_at};
use crate::cost::Work;
use crate::turns::Turns;

pub(crate) struct Paid(pub(crate) Mutex<Vec<Duration>>, Arc<Turns>);

impl Default for Paid {
    fn default() -> Self {
        Self(Mutex::default(), Arc::new(Turns::new(1, Work::Reads)))
    }
}

impl Payer for Paid {
    fn pay(&self, _: Work, spent: Duration) {
        self.0.lock().unwrap().push(spent);
    }

    fn lately(&self, _: Work) -> Duration {
        self.0.lock().unwrap().iter().sum()
    }

    fn reads(&self) -> Arc<Turns> {
        Arc::clone(&self.1)
    }
}

const WORK: Duration = Duration::from_millis(20);

fn work() -> u8 {
    std::thread::sleep(WORK);
    7
}

#[tokio::test]
async fn work_on_other_threads_is_charged_to_the_request_s_payer() {
    let paid = Arc::new(Paid::default());
    let answer = paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        let read = tokio::task::spawn_blocking(measured(Work::Reads, work))
            .await
            .unwrap();
        // A task of its own keeps the payer only when told to.
        let task = async {
            tokio::task::spawn_blocking(measured(Work::Reads, work))
                .await
                .unwrap()
        };
        read + tokio::spawn(still_paid(task)).await.unwrap() + tokio::spawn(task2()).await.unwrap()
    });
    assert_eq!(answer.await, 21);
    let paid = paid.0.lock().unwrap();
    assert_eq!(paid.len(), 2);
    assert!(paid.iter().all(|spent| *spent >= WORK), "{paid:?}");
}

async fn task2() -> u8 {
    tokio::task::spawn_blocking(measured(Work::Reads, work))
        .await
        .unwrap()
}

#[tokio::test]
async fn work_that_panics_is_charged_and_the_wait_for_its_thread_is_not() {
    let paid = Arc::new(Paid::default());
    paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        let waited = measured(Work::Reads, || ());
        tokio::time::sleep(WORK).await;
        waited();
        let stopped = tokio::task::spawn_blocking(measured(Work::Reads, || -> u8 {
            std::thread::sleep(WORK);
            panic!("stopped")
        }));
        assert!(stopped.await.is_err());
    })
    .await;
    let paid = paid.0.lock().unwrap();
    assert_eq!(paid.len(), 2);
    assert!(paid[0] < WORK && paid[1] >= WORK, "{paid:?}");
}

#[tokio::test]
async fn without_a_payer_work_is_only_done() {
    assert_eq!(measured(Work::Reads, work)(), 7);
    assert_eq!(still_paid(async { 3 }).await, 3);
}

#[tokio::test]
async fn without_a_payer_reads_wait_for_no_turn_and_others_as_long_as_anyone() {
    tokio::time::pause();
    assert!(read_turn().await.unwrap().is_none());
    let one = Turns::new(1, Work::Previews);
    let held = turn_at(&one, Duration::ZERO).await.unwrap();
    for _ in 0..2 {
        let from = tokio::time::Instant::now();
        assert_eq!(turn_at(&one, Duration::ZERO).await.unwrap_err(), Busy);
        assert!(from.elapsed() >= LONGEST_WAIT);
    }
    drop(held);
    assert!(turn_at(&one, Duration::ZERO).await.is_ok());
}

#[tokio::test]
async fn a_read_that_waits_too_long_for_its_turn_is_refused() {
    let paid = Arc::new(Paid::default());
    paid.pay(Work::Reads, WORK);
    paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        let held = read_turn().await.unwrap();
        assert!(held.is_some());
        tokio::time::pause();
        let from = tokio::time::Instant::now();
        assert_eq!(read_turn().await.unwrap_err(), Busy);
        assert!(from.elapsed() >= LONGEST_WAIT);
        drop(held);
        assert!(read_turn().await.unwrap().is_some());
    })
    .await;
}

/// A page asks for one turn after another: what counts is all it has waited, and past that it
/// still takes the turns that are free.
#[tokio::test(start_paused = true)]
async fn all_a_request_waits_for_its_turns_is_counted_together() {
    let paid = Arc::new(Paid::default());
    paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        let one = Arc::new(Turns::new(1, Work::Transactions));
        let from = tokio::time::Instant::now();
        let part = LONGEST_WAIT * 2 / 5;
        for _ in 0..2 {
            let held = turn_at(Arc::clone(&one), Duration::ZERO).await.unwrap();
            tokio::spawn(async move {
                tokio::time::sleep(part).await;
                drop(held);
            });
            drop(turn_at(Arc::clone(&one), Duration::ZERO).await.unwrap());
        }
        let held = turn_at(Arc::clone(&one), Duration::ZERO).await.unwrap();
        assert_eq!(
            turn_at(Arc::clone(&one), Duration::ZERO).await.unwrap_err(),
            Busy
        );
        let waited = from.elapsed();
        assert!(
            waited >= LONGEST_WAIT && waited < LONGEST_WAIT + part,
            "{waited:?}"
        );
        // A task of its own has its own time.
        let own = Arc::clone(&one);
        let from = tokio::time::Instant::now();
        let task = tokio::spawn(still_paid(async move {
            turn_at(own, Duration::ZERO).await.is_err()
        }));
        assert!(task.await.unwrap());
        assert!(from.elapsed() >= LONGEST_WAIT);
        drop(held);
        assert!(turn_at(Arc::clone(&one), Duration::ZERO).await.is_ok());
    })
    .await;
}

/// Two that have paid nothing: the one that will take the node less goes first, though it came
/// last.
#[tokio::test]
async fn a_short_preview_does_not_wait_for_the_long_ones_of_newcomers() {
    let one = Arc::new(Turns::new(1, Work::Previews));
    let held = turn_at(Arc::clone(&one), Duration::ZERO).await.unwrap();
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    for bytes in [15_000, 14_000, 600] {
        let (one, said) = (Arc::clone(&one), said.clone());
        let payer = Arc::new(Paid::default()) as Arc<dyn Payer>;
        tokio::spawn(paid_by(payer, async move {
            let _turn = turn_at(one, Work::Previews.expected(bytes)).await.unwrap();
            said.send(bytes).unwrap();
        }));
        tokio::task::yield_now().await;
    }
    drop(held);
    for bytes in [600, 14_000, 15_000] {
        assert_eq!(order.recv().await.unwrap(), bytes);
    }
}
