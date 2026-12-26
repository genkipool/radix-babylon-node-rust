//! The pauses between the tries of something that may pass by itself.

use std::time::Duration;

/// Pauses that double up to a longest one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pauses {
    next: Duration,
    longest: Duration,
}

impl Pauses {
    /// From the first pause and the longest.
    pub(crate) const fn new((next, longest): (Duration, Duration)) -> Self {
        Self { next, longest }
    }

    /// The pause to make now; the one after it is twice as long.
    pub(crate) fn take(&mut self) -> Duration {
        let now = self.next;
        self.next = (now * 2).min(self.longest);
        now
    }
}

#[test]
fn pauses_double_up_to_the_longest() {
    let second = Duration::from_secs(1);
    let mut pauses = Pauses::new((second * 5, second * 60));
    let taken: Vec<u64> = (0..6).map(|_| pauses.take().as_secs()).collect();
    assert_eq!(taken, [5, 10, 20, 40, 60, 60]);
}
