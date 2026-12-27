#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{AHEAD, Busy, LONGEST_WAIT, Payer, measured, paid_by, read_turn, still_paid, turn_at};
use crate::cost::Work;
use crate::turns::Turns;

pub(crate) struct Paid(pub(crate) Mutex<Vec<Duration>>, Arc<Turns>, Mutex<Duration>);

impl Default for Paid {
    fn default() -> Self {
        Self(
            Mutex::default(),
            Arc::new(Turns::new(1, Work::Reads)),
            Mutex::default(),
        )
    }
}

impl Payer for Paid {
    fn pay(&self, _: Work, spent: Duration) {
        self.0.lock().unwrap().push(spent);
        *self.2.lock().unwrap() += spent;
    }

    fn clock(&self, _: Work) -> Duration {
        *self.2.lock().unwrap()
    }

    fn begins(&self, _: Work, start: Duration) {
        let mut clock = self.2.lock().unwrap();
        *clock = start.max(*clock);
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

// Paused from the start: what the first turn waited, on a busy machine, is not left to the second.
#[tokio::test(start_paused = true)]
async fn a_read_that_waits_too_long_for_its_turn_is_refused() {
    let paid = Arc::new(Paid::default());
    paid.pay(Work::Reads, WORK);
    paid_by(Arc::clone(&paid) as Arc<dyn Payer>, async {
        let held = read_turn().await.unwrap();
        assert!(held.is_some());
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

/// In what order `requests` get the one turn there is: what each is called, what its client had
/// paid before, and what the turn is expected to take.
async fn order_of(requests: &[(&'static str, Duration, Duration)]) -> Vec<&'static str> {
    let one = Arc::new(Turns::new(1, Work::Previews));
    let held = turn_at(Arc::clone(&one), Duration::ZERO).await.unwrap();
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    for &(name, before, expected) in requests {
        let (one, said) = (Arc::clone(&one), said.clone());
        let payer = Arc::new(Paid::default());
        payer.pay(Work::Previews, before);
        tokio::spawn(paid_by(payer as Arc<dyn Payer>, async move {
            let _turn = turn_at(one, expected).await.unwrap();
            said.send(name).unwrap();
        }));
        tokio::task::yield_now().await;
    }
    drop((held, said));
    let mut names = Vec::new();
    while let Some(name) = order.recv().await {
        names.push(name);
    }
    names
}

/// Of clients that have paid nothing, the request that will take the node less goes first,
/// though it came last.
#[tokio::test]
async fn a_short_preview_does_not_wait_for_the_long_ones_of_newcomers() {
    let preview = |name, bytes| {
        let expected = Work::Previews.expected(bytes);
        (name, Duration::ZERO, expected)
    };
    let asked = [
        preview("longest", 15_000),
        preview("long", 14_000),
        preview("short", 600),
    ];
    assert_eq!(order_of(&asked).await, ["short", "long", "longest"]);
}

/// A client a little ahead of the line's clock is behind nobody for it; one further ahead is.
#[tokio::test]
async fn whoever_asks_for_one_thing_after_another_does_not_wait_at_each() {
    let zero = Duration::ZERO;
    let asked = [
        ("ahead", AHEAD * 2, zero),
        ("newcomer", zero, zero),
        ("was here", AHEAD, zero),
        ("another", zero, zero),
    ];
    let order = order_of(&asked).await;
    assert_eq!(order, ["newcomer", "was here", "another", "ahead"]);
}

/// Clients that have paid nothing are newcomers, and one turn of each does not go before who has.
#[tokio::test]
async fn a_crowd_that_has_paid_nothing_waits_for_who_has() {
    let zero = Duration::ZERO;
    let asked = [
        ("new", zero, zero),
        ("new", zero, zero),
        ("new", zero, zero),
        ("known", AHEAD, zero),
    ];
    assert_eq!(order_of(&asked).await, ["new", "known", "new", "new"]);
}

/// Whoever is given a turn is from then on where the line is: it saved nothing up by not asking.
#[tokio::test]
async fn a_turn_puts_its_client_s_clock_where_the_line_is() {
    let one = Arc::new(Turns::new(1, Work::Previews));
    let (here, new) = (Arc::new(Paid::default()), Arc::new(Paid::default()));
    here.pay(Work::Previews, AHEAD * 10);
    for of in [&here, &new] {
        let asks = turn_at(Arc::clone(&one), Duration::ZERO);
        let turn = paid_by(Arc::clone(of) as Arc<dyn Payer>, asks).await;
        assert!(turn.is_ok());
    }
    assert_eq!(here.clock(Work::Previews), AHEAD * 10);
    assert_eq!(new.clock(Work::Previews), AHEAD * 9);
}

/// This machine's own clients, whom nobody charges, go before everyone who waits.
#[tokio::test]
async fn whoever_has_no_payer_goes_first() {
    let one = Arc::new(Turns::new(1, Work::Previews));
    let payer = Arc::new(Paid::default());
    payer.pay(Work::Previews, AHEAD * 10);
    let asks = turn_at(Arc::clone(&one), Duration::ZERO);
    let held = paid_by(Arc::clone(&payer) as Arc<dyn Payer>, asks).await;
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    let (line, tells) = (Arc::clone(&one), said.clone());
    tokio::spawn(paid_by(
        Arc::new(Paid::default()) as Arc<dyn Payer>,
        async move {
            let _turn = turn_at(line, Duration::ZERO).await.unwrap();
            tells.send("new").unwrap();
        },
    ));
    tokio::task::yield_now().await;
    tokio::spawn(async move {
        let _turn = turn_at(one, Duration::ZERO).await.unwrap();
        said.send("own").unwrap();
    });
    tokio::task::yield_now().await;
    drop(held);
    assert_eq!(order.recv().await.unwrap(), "own");
    assert_eq!(order.recv().await.unwrap(), "new");
}
