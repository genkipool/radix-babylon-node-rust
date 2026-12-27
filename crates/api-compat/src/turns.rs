//! Turns at something of which there is little (threads that read the index, questions to the
//! node), given to whoever has used least lately and not to whoever came first: a client that asks
//! now and then goes before a crowd that asks without end, however long its line is.

use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;

/// A place in the line: what its client has used lately, then the order of arrival.
type Place = (Duration, u64);

#[derive(Debug)]
struct Line {
    free: usize,
    arrivals: u64,
    waiting: BTreeMap<Place, oneshot::Sender<()>>,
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
}

/// So many turns at once, and the line of who waits for one.
#[derive(Debug)]
pub(crate) struct Turns(Mutex<Line>);

impl Turns {
    pub(crate) const fn new(at_once: usize) -> Self {
        Self(Mutex::new(Line {
            free: at_once,
            arrivals: 0,
            waiting: BTreeMap::new(),
        }))
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a free turn (`None`), or a place in the line and what tells when its turn comes.
    fn enter(&self, lately: Duration) -> Option<(Place, oneshot::Receiver<()>)> {
        let mut line = self.line();
        if line.take() {
            return None;
        }
        let (first, came) = oneshot::channel();
        line.arrivals += 1;
        let place = (lately, line.arrivals);
        line.waiting.insert(place, first);
        Some((place, came))
    }

    /// Gives a turn that ended to the first in the line.
    fn pass_on(&self) {
        let mut line = self.line();
        match line.waiting.pop_first() {
            // Whoever waits is there while its place is (see `Waiting`).
            Some((_, first)) => drop(first.send(())),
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
    place: Place,
    came: bool,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if !self.came && self.turns.line().waiting.remove(&self.place).is_none() {
            self.turns.pass_on();
        }
    }
}

/// A turn at `turns` for a client that has used `lately`, once there is one for it.
pub(crate) async fn turn<T: Deref<Target = Turns>>(turns: T, lately: Duration) -> Turn<T> {
    let Some((place, came)) = turns.enter(lately) else {
        return Turn(turns);
    };
    let mut waiting = Waiting {
        turns: &turns,
        place,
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
