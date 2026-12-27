#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Busy, LONGEST_WAIT, Payer, lately, measured, paid_by, read_turn, still_paid};
use crate::turns::Turns;

pub(crate) struct Paid(pub(crate) Mutex<Vec<Duration>>, Arc<Turns>);

impl Default for Paid {
    fn default() -> Self {
        Self(Mutex::default(), Arc::new(Turns::new(1)))
    }
}

impl Payer for Paid {
    fn pay(&self, spent: Duration) {
        self.0.lock().unwrap().push(spent);
    }

    fn lately(&self) -> Duration {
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
        let read = tokio::task::spawn_blocking(measured(work)).await.unwrap();
        // A task of its own keeps the payer only when told to.
        let task = async { tokio::task::spawn_blocking(measured(work)).await.unwrap() };
        read + tokio::spawn(still_paid(task)).await.unwrap() + tokio::spawn(task2()).await.unwrap()
    });
    assert_eq!(answer.await, 21);
    let paid = paid.0.lock().unwrap();
    assert_eq!(paid.len(), 2);
    assert!(paid.iter().all(|spent| *spent >= WORK), "{paid:?}");
}

async fn task2() -> u8 {
    tokio::task::spawn_blocking(measured(work)).await.unwrap()
}

#[tokio::test]
async fn work_that_panics_is_charged_and_the_wait_for_its_thread_is_not() {
    let paid = Arc::new(Paid::default());
    paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        let waited = measured(|| ());
        tokio::time::sleep(WORK).await;
        waited();
        let stopped = tokio::task::spawn_blocking(measured(|| -> u8 {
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
    assert_eq!(measured(work)(), 7);
    assert_eq!(still_paid(async { 3 }).await, 3);
}

#[tokio::test]
async fn without_a_payer_nothing_was_paid_and_reads_wait_for_no_turn() {
    assert_eq!(lately(), Duration::ZERO);
    assert!(read_turn().await.unwrap().is_none());
}

#[tokio::test]
async fn a_read_that_waits_too_long_for_its_turn_is_refused() {
    let paid = Arc::new(Paid::default());
    paid.pay(WORK);
    paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        assert_eq!(lately(), WORK);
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
