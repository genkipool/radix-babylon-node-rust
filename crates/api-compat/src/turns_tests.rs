#![allow(clippy::unwrap_used, reason = "test")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Client, Turns, free_turn, turn};
use crate::cost::Work;

/// A client's clock, and whether the client never had a turn.
#[derive(Clone, Default)]
struct Clock(Arc<Mutex<Duration>>, bool);

impl Clock {
    fn pays(&self, ms: u64) {
        *self.0.lock().unwrap() += Duration::from_millis(ms);
    }
}

impl Client for Clock {
    fn start(&self, now: Duration) -> Duration {
        now.max(*self.0.lock().unwrap())
    }

    fn begins(&self, start: Duration) {
        *self.0.lock().unwrap() = start;
    }

    fn is_new(&self) -> bool {
        self.1
    }
}

/// A client whose clock is at `ms` milliseconds.
fn ms(ms: u64) -> Box<Clock> {
    let clock = Clock::default();
    clock.pays(ms);
    Box::new(clock)
}

/// Lets every task go as far as it can.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_turn_goes_to_the_earliest_clock_and_then_to_whoever_came_first() {
    let turns = Arc::new(Turns::new(1, Work::Reads));
    let first = turn(Arc::clone(&turns), ms(0)).await;
    assert!(free_turn(&*turns).is_none());
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    for (name, clock) in [("much", 50), ("some", 5), ("none", 0), ("some, later", 5)] {
        let (turns, said) = (Arc::clone(&turns), said.clone());
        tokio::spawn(async move {
            let _turn = turn(turns, ms(clock)).await;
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
    let turns = Arc::new(Turns::new(1, Work::Reads));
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

/// In what order the turns of `line` are given, one at a time: who asks, and what each costs.
async fn order_of(turns: &Arc<Turns>, line: &[(&'static str, &Clock, u64)]) -> Vec<&'static str> {
    let held = turn(Arc::clone(turns), ms(0)).await;
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    for &(name, clock, cost) in line {
        let (turns, said, clock) = (Arc::clone(turns), said.clone(), clock.clone());
        tokio::spawn(async move {
            let _turn = turn(turns, Box::new(clock.clone())).await;
            clock.pays(cost);
            said.send(name).unwrap();
        });
        settle().await;
    }
    drop((held, said));
    let mut came = Vec::new();
    while let Some(name) = order.recv().await {
        came.push(name);
    }
    settle().await;
    assert!(turns.line().places.is_empty() && turns.line().waiting.is_empty());
    assert_eq!(turns.line().new, 0);
    came
}

/// The second and third of those who ask for three at once wait behind what their first cost,
/// though nothing had been spent when they came.
#[tokio::test]
async fn what_someone_uses_while_it_waits_counts_when_a_turn_is_given() {
    let turns = Arc::new(Turns::new(1, Work::Reads));
    let (much, little) = (Clock::default(), Clock::default());
    let much_asks = ("much", &much, 100);
    let little_asks = ("little", &little, 1);
    let line = [much_asks, much_asks, much_asks, little_asks, little_asks];
    let came = order_of(&turns, &line).await;
    assert_eq!(came, ["much", "little", "little", "much", "much"]);
    assert!(free_turn(&*turns).is_some());
}

/// Everyone in the line has used more since it came, and each goes back to a place behind the
/// next: the turn is of whoever has used least by then.
#[tokio::test]
async fn a_turn_is_given_also_when_all_who_wait_have_used_more_meanwhile() {
    let turns = Arc::new(Turns::new(1, Work::Reads));
    assert_eq!(format!("{turns:?}"), "Turns(Reads)");
    let held = turn(Arc::clone(&turns), ms(0)).await;
    let (said, mut order) = tokio::sync::mpsc::unbounded_channel();
    let (little, much) = (ms(0), ms(1));
    for (name, clock) in [("little", &little), ("much", &much)] {
        let (turns, said, clock) = (Arc::clone(&turns), said.clone(), clock.clone());
        tokio::spawn(async move {
            let _turn = turn(turns, clock).await;
            said.send(name).unwrap();
        });
        settle().await;
    }
    little.pays(10);
    much.pays(20);
    drop((held, said));
    assert_eq!(order.recv().await, Some("little"));
    assert_eq!(order.recv().await, Some("much"));
    assert_eq!(order.recv().await, None);
}

/// The line's clock is where the turns given are: a newcomer does not go before who was here
/// for all that was used before it came, nor saves anything up who has not asked for a while.
#[tokio::test]
async fn a_newcomer_starts_where_the_line_is() {
    let turns = Arc::new(Turns::new(1, Work::Reads));
    let (here, away) = (Clock::default(), Clock::default());
    for _ in 0..10 {
        drop(turn(Arc::clone(&turns), Box::new(here.clone())).await);
        here.pays(100);
    }
    let new = Clock::default();
    let line = [
        ("new", &new, 60),
        ("new", &new, 60),
        ("new", &new, 60),
        ("away", &away, 60),
        ("away", &away, 60),
        ("here", &here, 1),
    ];
    let came = order_of(&turns, &line).await;
    // The line is at 900, where the last turn given began; who was here, at 1,000.
    assert_eq!(came, ["new", "away", "new", "away", "here", "new"]);
}

/// Whoever waits is passed only by what starts before it: an endless flow of newcomers does not
/// keep it waiting.
#[tokio::test]
async fn an_endless_flow_of_newcomers_keeps_nobody_waiting() {
    let turns = Arc::new(Turns::new(1, Work::Reads));
    let mut held = turn(Arc::clone(&turns), ms(0)).await;
    let mut waiting = Box::pin(turn(Arc::clone(&turns), ms(10)));
    assert!(waits(&mut waiting).await);
    for passed in 0..100 {
        // Each has used a little more than the one before.
        let next = tokio::spawn(turn(Arc::clone(&turns), ms(passed)));
        settle().await;
        drop(held);
        if !waits(&mut waiting).await {
            // That one starts with it, and came later.
            assert_eq!(passed, 10);
            return;
        }
        held = next.await.unwrap();
    }
    panic!("it still waits");
}

/// Of a crowd that never had a turn, all at once, only the first goes before who is known and
/// comes after them; and those who gave up put nobody further back.
#[tokio::test]
async fn a_crowd_of_newcomers_does_not_go_before_who_is_known() {
    let turns = Arc::new(Turns::new(1, Work::Reads));
    let new = || Clock(Arc::default(), true);
    let held = turn(Arc::clone(&turns), ms(0)).await;
    let gone = [new(), new()].map(|gone| tokio::spawn(turn(Arc::clone(&turns), Box::new(gone))));
    settle().await;
    assert_eq!(turns.line().new, 2);
    for gone in gone {
        gone.abort();
    }
    settle().await;
    assert_eq!(turns.line().new, 0);
    drop(held);
    let (first, second, third, known) = (new(), new(), new(), Clock::default());
    let line = [
        ("first", &first, 20),
        ("second", &second, 20),
        ("third", &third, 20),
        ("known", &known, 0),
        ("known", &known, 0),
    ];
    let came = order_of(&turns, &line).await;
    assert_eq!(came, ["first", "known", "known", "second", "third"]);
}

/// Who starts before everyone, as this machine's own clients do, does not put the line back.
#[tokio::test]
async fn the_line_s_clock_never_goes_back() {
    struct Own;
    impl Client for Own {
        fn start(&self, _: Duration) -> Duration {
            Duration::ZERO
        }
        fn begins(&self, _: Duration) {}
        fn is_new(&self) -> bool {
            false
        }
    }
    let turns = Arc::new(Turns::new(1, Work::Reads));
    drop(turn(Arc::clone(&turns), ms(100)).await);
    drop(turn(Arc::clone(&turns), Box::new(Own)).await);
    assert_eq!(turns.line().now, Duration::from_millis(100));
}
