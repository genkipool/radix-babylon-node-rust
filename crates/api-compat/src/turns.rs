//! Turns at something of which there is little (threads that read the index, questions to the
//! node), given to whoever has used least lately and not to whoever came first: a client that asks
//! now and then goes before a crowd that asks without end, however long its line is. What each has
//! used is looked at as a turn is given, not as it came: of several requests sent together, those
//! after the first pay for it.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::cost::Work;

/// A place in the line: what goes before counts as less, then the order of arrival.
type Place = (Duration, u64);

/// What puts someone in its place: what its client has used lately, and what this will take.
pub(crate) type Weight = Box<dyn Fn() -> Duration + Send>;

/// Someone in the line.
struct Waiter {
    weight: Weight,
    first: oneshot::Sender<()>,
}

struct Line {
    free: usize,
    arrivals: u64,
    waiting: BTreeMap<Place, Waiter>,
    /// The place of each arrival that waits.
    places: BTreeMap<u64, Place>,
}

impl Line {
    /// Takes a free turn, if there is one: then nobody waits.
    const fn take(&mut self) -> bool {
        let Some(left) = self.free.checked_sub(1) else {
            return false;
        };
        self.free = left;
        true
    }

    fn put(&mut self, arrival: u64, waiter: Waiter) {
        let place = ((waiter.weight)(), arrival);
        self.places.insert(arrival, place);
        self.waiting.insert(place, waiter);
    }

    /// Whether `arrival` was still waiting.
    fn leave(&mut self, arrival: u64) -> bool {
        let place = self.places.remove(&arrival);
        place.is_some_and(|place| self.waiting.remove(&place).is_some())
    }

    /// The first in the line, taken out of it. Whoever has used more since it was put in its
    /// place goes back to where it belongs now; each does so once at most.
    fn first(&mut self) -> Option<Waiter> {
        for _ in 0..self.waiting.len() {
            let ((before, arrival), waiter) = self.waiting.pop_first()?;
            let now = (waiter.weight)();
            let next = self.waiting.first_key_value().map(|(place, _)| *place);
            if now <= before || next.is_none_or(|next| (now, arrival) < next) {
                self.places.remove(&arrival);
                return Some(waiter);
            }
            self.put(arrival, waiter);
        }
        let ((_, arrival), waiter) = self.waiting.pop_first()?;
        self.places.remove(&arrival);
        Some(waiter)
    }
}

/// So many turns at once at one kind of work, and the line of who waits for one.
pub(crate) struct Turns {
    work: Work,
    line: Mutex<Line>,
}

impl std::fmt::Debug for Turns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Turns").field(&self.work).finish()
    }
}

impl Turns {
    pub(crate) const fn new(at_once: usize, work: Work) -> Self {
        Self {
            work,
            line: Mutex::new(Line {
                free: at_once,
                arrivals: 0,
                waiting: BTreeMap::new(),
                places: BTreeMap::new(),
            }),
        }
    }

    /// What is done in these turns.
    pub(crate) const fn work(&self) -> Work {
        self.work
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a free turn (`None`), or a place in the line: which arrival it is, and what tells
    /// when its turn comes.
    fn enter(&self, weight: Weight) -> Option<(u64, oneshot::Receiver<()>)> {
        let mut line = self.line();
        if line.take() {
            return None;
        }
        let (first, came) = oneshot::channel();
        line.arrivals += 1;
        let arrival = line.arrivals;
        line.put(arrival, Waiter { weight, first });
        Some((arrival, came))
    }

    /// Gives a turn that ended to the first in the line.
    fn pass_on(&self) {
        let mut line = self.line();
        match line.first() {
            // Whoever waits is there while its place is (see `Waiting`).
            Some(waiter) => drop(waiter.first.send(())),
            None => line.free += 1,
        }
    }
}

/// A turn at `T`'s, until it is dropped.
#[derive(Debug)]
pub(crate) struct Turn<T: Deref<Target = Turns>>(T);

impl<T: Deref<Target = Turns>> Drop for Turn<T> {
    fn drop(&mut self) {
        self.0.pass_on();
    }
}

/// Someone in the line. Given up, it leaves the line, or passes on the turn it was just given.
struct Waiting<'t> {
    turns: &'t Turns,
    arrival: u64,
    came: bool,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.came {
            return;
        }
        let waited = self.turns.line().leave(self.arrival);
        if !waited {
            self.turns.pass_on();
        }
    }
}

/// A turn at `turns`, once there is one for who weighs `weight`: who weighs least goes first.
pub(crate) async fn turn<T: Deref<Target = Turns>>(turns: T, weight: Weight) -> Turn<T> {
    let Some((arrival, came)) = turns.enter(weight) else {
        return Turn(turns);
    };
    let mut waiting = Waiting {
        turns: &turns,
        arrival,
        came: false,
    };
    waiting.came = came.await.is_ok();
    drop(waiting);
    Turn(turns)
}

/// A turn at `turns` if there is one free now.
pub(crate) fn free_turn<T: Deref<Target = Turns>>(turns: T) -> Option<Turn<T>> {
    let free = turns.line().take();
    free.then(|| Turn(turns))
}

#[cfg(test)]
#[path = "turns_tests.rs"]
mod tests;
