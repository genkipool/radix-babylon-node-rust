#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Payer, measured, paid_by, still_paid};

#[derive(Default)]
struct Paid(Mutex<Vec<Duration>>);

impl Payer for Paid {
    fn pay(&self, spent: Duration) {
        self.0.lock().unwrap().push(spent);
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
