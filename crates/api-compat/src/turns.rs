//! Turns at something of which there is little (threads that read the index, questions to the
//! node), shared out evenly among those who ask, however long the line of each is (start-time fair
//! queueing). Each has a clock that goes on by what its turns cost, and the line has its own: the
//! start of the latest turn given. A turn starts where its client's clock is, or at the line's if
//! that is later, and the earliest start goes first. So who comes now, or had not asked for a
//! while, waits for one turn of each of the others at most, and saves up nothing by not asking;
//! and nobody waits for ever, since the clocks of those who go before go on.
//!
//! Many who never had a turn may come at once, and one turn of each is a long wait: they start one
//! after another, [`APART`], and whoever is known goes in between.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::cost::Work;

/// How far apart those who never had a turn start, when several of them wait: little enough for a
/// crowd of them to be served within a second, and more than a single one notices.
const APART: Duration = Duration::from_micros(100);

/// A place in the line: the earliest goes before, then the order of arrival.
type Place = (Duration, u64);

/// Whoever asks for a turn.
pub(crate) trait Client: Send {
    /// Where its turn would start, if it came when the line's clock was at `now`.
    fn start(&self, now: Duration) -> Duration;
    /// It is given a turn that starts at `start`.
    fn begins(&self, start: Duration);
    /// Whether it never had a turn.
    fn is_new(&self) -> bool {
        false
    }
    /// What the turn is expected to take: of two that start together, the shorter goes first.
    fn expected(&self) -> Duration {
        Duration::ZERO
    }
}

/// Someone in the line.
struct Waiter {
    client: Box<dyn Client>,
    /// The line's clock when it came, or later for who is `new` and came behind others who are. The
    /// clock of now would put it back each time it is looked at.
    came: Duration,
    new: bool,
    first: oneshot::Sender<()>,
}

impl Waiter {
    fn due(&self) -> Duration {
        let start = self.client.start(self.came);
        start.saturating_add(self.client.expected())
    }
}

struct Line {
    free: usize,
    /// The start of the latest turn given.
    now: Duration,
    arrivals: u64,
    /// How many of those who wait are new.
    new: u32,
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

    /// Gives `client`, who came when the clock was at `came`, a turn.
    fn give(&mut self, client: &dyn Client, came: Duration) {
        let start = client.start(came);
        self.now = self.now.max(start);
        client.begins(start);
    }

    fn put(&mut self, arrival: u64, waiter: Waiter) {
        let place = (waiter.due(), arrival);
        self.places.insert(arrival, place);
        self.waiting.insert(place, waiter);
    }

    /// Whether `arrival` was still waiting.
    fn leave(&mut self, arrival: u64) -> bool {
        let place = self.places.remove(&arrival);
        let waiter = place.and_then(|place| self.waiting.remove(&place));
        waiter.is_some_and(|waiter| {
            self.new -= u32::from(waiter.new);
            true
        })
    }

    /// `waiter`, whose turn it is, once out of the line.
    fn out(&mut self, arrival: u64, waiter: Waiter) -> Waiter {
        self.places.remove(&arrival);
        self.new -= u32::from(waiter.new);
        waiter
    }

    /// The first in the line, taken out of it. Whoever has used more since it was put in its
    /// place goes back to where it belongs now; each does so once at most.
    fn first(&mut self) -> Option<Waiter> {
        for _ in 0..self.waiting.len() {
            let ((before, arrival), waiter) = self.waiting.pop_first()?;
            let now = waiter.due();
            let next = self.waiting.first_key_value().map(|(place, _)| *place);
            if now <= before || next.is_none_or(|next| (now, arrival) < next) {
                return Some(self.out(arrival, waiter));
            }
            self.put(arrival, waiter);
        }
        let ((_, arrival), waiter) = self.waiting.pop_first()?;
        Some(self.out(arrival, waiter))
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
                now: Duration::ZERO,
                arrivals: 0,
                new: 0,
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
    fn enter(&self, client: Box<dyn Client>) -> Option<(u64, oneshot::Receiver<()>)> {
        let mut line = self.line();
        let came = line.now;
        if line.take() {
            line.give(&*client, came);
            return None;
        }
        let (first, told) = oneshot::channel();
        line.arrivals += 1;
        let arrival = line.arrivals;
        let new = client.is_new();
        let behind = if new {
            APART * line.new
        } else {
            Duration::ZERO
        };
        line.new += u32::from(new);
        let waiter = Waiter {
            client,
            came: came.saturating_add(behind),
            new,
            first,
        };
        line.put(arrival, waiter);
        Some((arrival, told))
    }

    /// Gives a turn that ended to the first in the line.
    fn pass_on(&self) {
        let mut line = self.line();
        match line.first() {
            Some(waiter) => {
                line.give(&*waiter.client, waiter.came);
                // Whoever waits is there while its place is (see `Waiting`).
                let _ = waiter.first.send(());
            }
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

/// A turn at `turns` for `client`, once it is its.
pub(crate) async fn turn<T: Deref<Target = Turns>>(turns: T, client: Box<dyn Client>) -> Turn<T> {
    let Some((arrival, came)) = turns.enter(client) else {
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
