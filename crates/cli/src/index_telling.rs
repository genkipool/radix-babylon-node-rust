//! When `radixd run` says that its index stopped following the node and that it goes well again:
//! news at once, and never a line per retry.

use super::*;

/// How often the same sync error is told again while it lasts. The follower retries every
/// [`RETRY`]; a node that keeps refusing filled the log with 720 identical lines an hour
/// (`radixd run` on mainnet against a node build of radixd F1, 2026-12-17).
pub(super) const RETELL: Duration =
    Duration::from_millis(radix_babylon_node_rust::service_rules::RETELL_MS);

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

/// How often an index that is behind is told how far it has come.
const BEHIND: Duration = Duration::from_secs(600);

/// How long a node that has not answered yet may take before that is told: `radixd run` starts
/// the index before the node, whose API opens some time after it starts.
const FIRST_ANSWER: Duration = Duration::from_secs(120);

/// What the operator has been told about the following: errors, and that it goes well again.
#[derive(Default)]
pub(super) struct Telling {
    told: Told,
    /// Since when the index has been keeping up without an error.
    since: Option<Instant>,
    /// Whether the last thing told is that it keeps up.
    in_step: bool,
    /// Whether the node has answered at all, and when it was first found not to.
    answered: bool,
    unanswered: Option<Instant>,
    /// When and at which version the index was when it fell behind, or that was last told.
    behind: Option<(Instant, u64)>,
}

impl Telling {
    /// The index has everything the node has at `now`; whether to tell it.
    pub(super) fn in_step(&mut self, now: Instant) -> bool {
        self.answered = true;
        self.behind = None;
        let since = *self.since.get_or_insert(now);
        if self.in_step || now.saturating_duration_since(since) < STEADY {
            return false;
        }
        self.in_step = true;
        // After a recovery told, the same error is news.
        self.told = Told::default();
        true
    }

    /// The index took a page up to `version` at `now`, and the node may have more; the versions a
    /// second it advances, when it is time to tell them.
    pub(super) fn behind(&mut self, version: u64, now: Instant) -> Option<u64> {
        self.answered = true;
        let (since, from) = *self.behind.get_or_insert((now, version));
        let gone = now.saturating_duration_since(since);
        if gone < BEHIND {
            return None;
        }
        self.behind = Some((now, version));
        self.since = None;
        self.in_step = false;
        Some(version.saturating_sub(from) / gone.as_secs())
    }

    /// The following stopped at `now` on `error`; whether to tell it.
    pub(super) fn stopped(&mut self, error: &Failure, now: Instant) -> bool {
        self.since = None;
        self.behind = None;
        if !matches!(error, Failure::NoAnswer(_)) {
            self.answered = true;
        } else if !self.answered {
            let first = *self.unanswered.get_or_insert(now);
            if now.saturating_duration_since(first) < FIRST_ANSWER {
                return false;
            }
        }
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

#[test]
fn an_index_that_stays_behind_is_told_with_its_rate_and_so_is_its_recovery() {
    let t0 = Instant::now();
    let mut telling = Telling::default();
    assert!(!telling.in_step(t0));
    assert!(telling.in_step(t0 + STEADY));
    // Pages that come and are taken, with the index on top between them, are no delay.
    let t1 = t0 + STEADY * 2;
    assert_eq!(telling.behind(100, t1), None);
    assert!(!telling.in_step(t1 + RETRY));
    assert_eq!(telling.behind(1_000, t1 + BEHIND), None);
    assert_eq!(telling.behind(2_000, t1 + BEHIND * 2 - RETRY), None);
    assert_eq!(telling.behind(601_000, t1 + BEHIND * 2), Some(1_000));
    // The next one counts from there.
    assert_eq!(telling.behind(601_500, t1 + BEHIND * 2 + RETRY), None);
    assert_eq!(telling.behind(661_000, t1 + BEHIND * 3), Some(100));
    // That it keeps up again is news, once it lasts.
    let t2 = t1 + BEHIND * 3 + RETRY;
    assert!(!telling.in_step(t2));
    assert!(telling.in_step(t2 + STEADY));
    // An error is told by itself: the time it lasts is not counted as advancing.
    assert_eq!(telling.behind(700_000, t2 + STEADY * 2), None);
    assert!(telling.stopped(&no_answer("gone"), t2 + STEADY * 3));
    assert_eq!(telling.behind(700_001, t2 + BEHIND * 2), None);
}

#[test]
fn a_node_that_has_not_answered_yet_is_given_time_and_one_that_had_is_not() {
    let t0 = Instant::now();
    let mut new = Telling::default();
    assert!(!new.stopped(&no_answer("refused"), t0));
    assert!(!new.stopped(&no_answer("refused"), t0 + FIRST_ANSWER - RETRY));
    assert!(new.stopped(&no_answer("refused"), t0 + FIRST_ANSWER));
    // Any answer counts: a page, the top, or one that is no good.
    let answers: [fn(&mut Telling, Instant); 3] = [
        |t, now| assert_eq!(t.behind(1, now), None),
        |t, now| assert!(!t.in_step(now)),
        |t, now| assert!(t.stopped(&Failure::OldNode, now)),
    ];
    for answer in answers {
        let mut known = Telling::default();
        answer(&mut known, t0);
        assert!(known.stopped(&no_answer("refused"), t0 + RETRY));
    }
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
