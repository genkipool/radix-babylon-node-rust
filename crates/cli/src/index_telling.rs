//! When `radixd run` says that its index stopped following the node and that it goes well again:
//! news at once, and never a line per retry.

use super::*;

/// How often the same sync error is told again while it lasts. The follower retries every
/// [`RETRY`]; a node that keeps refusing filled the log with 720 identical lines an hour
/// (`radixd run` on mainnet against a node build of radixd F1, 2026-12-17).
pub(super) const RETELL: Duration = Duration::from_secs(3600);

/// How many distinct sync errors [`Told`] remembers; past that, the one told longest ago is
/// forgotten (and told again at once if it comes back).
const TOLD_KEPT: usize = 8;

/// The sync errors told, and when: an error is told at once, and the same one again only after
/// [`RETELL`], also when errors alternate (two that alternate were told on every retry,
/// every 5 s, while only the last one was remembered).
#[derive(Default)]
pub(super) struct Told(Vec<(Failure, Instant)>);

impl Told {
    /// Whether `error`, met at `now`, is to be told; if so, it is remembered as told.
    pub(super) fn due(&mut self, error: &Failure, now: Instant) -> bool {
        let seen = self.0.iter().position(|(known, _)| known == error);
        if let Some(i) = seen
            && now.saturating_duration_since(self.0[i].1) < RETELL
        {
            return false;
        }
        match seen {
            Some(i) => self.0[i].1 = now,
            None => {
                if self.0.len() == TOLD_KEPT
                    && let Some(oldest) = (0..self.0.len()).min_by_key(|&i| self.0[i].1)
                {
                    self.0.swap_remove(oldest);
                }
                self.0.push((error.clone(), now));
            }
        }
        true
    }
}

/// How long the index keeps up with the node before that is told: a node that comes and goes
/// must not fill the log with recoveries.
const STEADY: Duration = Duration::from_secs(60);

/// What the operator has been told about the following: errors, and that it goes well again.
#[derive(Default)]
pub(super) struct Telling {
    told: Told,
    /// Since when the index has been keeping up without an error.
    since: Option<Instant>,
    /// Whether the last thing told is that it keeps up.
    in_step: bool,
}

impl Telling {
    /// The index has everything the node has at `now`; whether to tell it.
    pub(super) fn in_step(&mut self, now: Instant) -> bool {
        let since = *self.since.get_or_insert(now);
        if self.in_step || now.saturating_duration_since(since) < STEADY {
            return false;
        }
        self.in_step = true;
        // After a recovery told, the same error is news.
        self.told = Told::default();
        true
    }

    /// The following stopped at `now` on `error`; whether to tell it.
    pub(super) fn stopped(&mut self, error: &Failure, now: Instant) -> bool {
        self.since = None;
        let tell = self.told.due(error, now);
        self.in_step &= !tell;
        tell
    }
}

#[test]
fn keeping_up_is_told_once_it_lasts_and_again_only_after_an_error() {
    let t0 = Instant::now();
    let mut telling = Telling::default();
    assert!(!telling.in_step(t0));
    assert!(!telling.in_step(t0 + STEADY - RETRY));
    assert!(telling.in_step(t0 + STEADY));
    assert!(!telling.in_step(t0 + STEADY * 5));
    let t1 = t0 + STEADY * 6;
    assert!(telling.stopped(&no_answer("gone"), t1));
    // Coming and going: neither the recoveries nor the same error again.
    assert!(!telling.in_step(t1 + RETRY));
    assert!(!telling.stopped(&no_answer("gone"), t1 + STEADY / 2));
    assert!(!telling.in_step(t1 + STEADY));
    assert!(!telling.in_step(t1 + STEADY * 2 - RETRY));
    assert!(telling.in_step(t1 + STEADY * 2));
    // The same error after a recovery told is told at once, within the hour too.
    assert!(telling.stopped(&no_answer("gone"), t1 + STEADY * 3));
}

#[cfg(test)]
fn no_answer(text: &str) -> Failure {
    Failure::NoAnswer(text.to_owned())
}

#[test]
fn the_same_error_is_told_once_an_hour_and_a_new_one_at_once() {
    let t0 = Instant::now();
    let mut told = Told::default();
    assert!(told.due(&no_answer("hex"), t0));
    assert!(!told.due(&no_answer("hex"), t0 + RETRY));
    assert!(!told.due(&no_answer("hex"), t0 + RETELL - RETRY));
    assert!(told.due(&no_answer("hex"), t0 + RETELL));
    assert!(!told.due(&no_answer("hex"), t0 + RETELL + RETRY));
    // Another error is told at once; the first one, told less than an hour ago, is not.
    assert!(told.due(&no_answer("gap"), t0 + RETELL + RETRY));
    assert!(!told.due(&no_answer("hex"), t0 + RETELL + RETRY + RETRY));
}

#[test]
fn two_errors_that_alternate_are_each_told_once_an_hour() {
    let t0 = Instant::now();
    let mut told = Told::default();
    let mut times = 0;
    for i in 0..(RETELL.as_secs() / RETRY.as_secs()) {
        let now = t0 + RETRY * u32::try_from(i).unwrap_or(u32::MAX);
        let error = no_answer(if i % 2 == 0 { "hex" } else { "gap" });
        times += usize::from(told.due(&error, now));
    }
    assert_eq!(times, 2);
    assert!(told.due(&no_answer("hex"), t0 + RETELL));
    assert!(told.due(&no_answer("gap"), t0 + RETELL + RETRY));
}

#[test]
fn past_the_kept_errors_the_one_told_longest_ago_is_forgotten() {
    let t0 = Instant::now();
    let mut told = Told::default();
    let names: Vec<Failure> = (0..=TOLD_KEPT)
        .map(|i| no_answer(&format!("e{i}")))
        .collect();
    for (i, name) in names.iter().enumerate() {
        assert!(told.due(name, t0 + RETRY * u32::try_from(i).unwrap_or(u32::MAX)));
    }
    assert_eq!(told.0.len(), TOLD_KEPT);
    let later = t0 + RETRY * 20;
    // e0 was dropped for the last one, so it is told again; the others are still quiet.
    assert!(told.due(&names[0], later));
    assert!(!told.due(&names[TOLD_KEPT], later));
    assert!(!told.due(&names[2], later));
}
