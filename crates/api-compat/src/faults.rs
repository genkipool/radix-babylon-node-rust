//! The API's own failures (its answers with status 500, and the transactions the node did not
//! take in hand, which the client is not told: they are given again), kept for whoever runs it to tell the
//! operator: the client only gets a `trace_id`, and without this nothing on the node says what
//! that answer was about.
//! A `NotSyncedUpError` is a 500 too and is not kept: that the index is behind is told by the
//! follower's own lines, and every request would repeat it.
//!
//! Nothing is written here and nothing is kept per request: each kind of failure holds one
//! count and its first case since it was last told, so a storm of failures costs one short lock
//! each and at most one line per kind every [`RETELL`].

use std::fmt::Debug;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often one kind of failure is told again while it goes on.
pub const RETELL: Duration = Duration::from_secs(60);

/// The most characters kept of a cause.
const CAUSE_CHARS: usize = 300;

/// What failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    /// An answer, which had status 500.
    Answer,
    /// Giving a client's transaction to the node; the answer was not a failure.
    Submission,
    /// Taking a client's connection: nobody was answered.
    Connection,
    /// Holding every client's connection: one was closed, turned away or made to wait.
    Full,
}

/// One kind of failure: how many times since it was last told, and the first of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// What it is a failure of.
    pub about: About,
    /// What failed, as the client was told.
    pub what: &'static str,
    /// Why, in the failing part's own words, on one line; empty when nothing more is known.
    pub cause: String,
    /// The `trace_id` the client was given; empty when there was no such answer.
    pub trace_id: String,
    /// How many times it failed this way.
    pub count: u64,
    /// How long before it is told the first of them was.
    pub ago: Duration,
}

struct Kind {
    /// With `count` 0, nothing to tell.
    fault: Fault,
    /// When the first one not told yet was.
    first: Instant,
    told: Option<Instant>,
}

/// The failures not told yet, by kind. The kinds are the program's own sentences, so there are
/// never more than those.
pub(crate) struct Faults(Mutex<Vec<Kind>>);

impl Faults {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    /// Counts a failure; its cause is only written down when it is the first of its kind since
    /// the last telling.
    pub(crate) fn record(
        &self,
        (about, what): (About, &'static str),
        cause: Option<&dyn Debug>,
        trace_id: &str,
    ) {
        let mut kinds = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let known = kinds.iter().position(|k| k.fault.what == what);
        if let Some(i) = known
            && kinds[i].fault.count > 0
        {
            kinds[i].fault.count = kinds[i].fault.count.saturating_add(1);
            return;
        }
        // `Debug` escapes the line breaks of a text, so a cause cannot forge a log line.
        let cause = cause.map(|c| format!("{c:?}")).unwrap_or_default();
        let fault = Fault {
            about,
            what,
            cause: cause.chars().take(CAUSE_CHARS).collect(),
            trace_id: trace_id.to_owned(),
            count: 1,
            ago: Duration::ZERO,
        };
        let first = Instant::now();
        match known {
            Some(i) => (kinds[i].fault, kinds[i].first) = (fault, first),
            None => kinds.push(Kind {
                fault,
                first,
                told: None,
            }),
        }
    }

    /// The failures to tell at `now`: a new kind at once, a known one [`RETELL`] after the last.
    pub(crate) fn due(&self, now: Instant) -> Vec<Fault> {
        let mut kinds = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut due = Vec::new();
        for kind in kinds.iter_mut().filter(|k| k.fault.count > 0) {
            let quiet = |told| now.saturating_duration_since(told) < RETELL;
            if kind.told.is_some_and(quiet) {
                continue;
            }
            kind.fault.ago = now.saturating_duration_since(kind.first);
            due.push(kind.fault.clone());
            kind.fault.count = 0;
            kind.told = Some(now);
        }
        due
    }
}

/// This process's failures.
static FAULTS: Faults = Faults::new();

pub(crate) fn record(what: &'static str, cause: Option<&dyn Debug>, trace_id: &str) {
    FAULTS.record((About::Answer, what), cause, trace_id);
}

/// Counts a transaction the node neither took nor refused, and why.
pub(crate) fn record_submission(why: &str) {
    let what = "the node did not take the transaction";
    FAULTS.record((About::Submission, what), Some(&why), "");
}

/// Counts a connection the system did not hand over, and why.
pub(crate) fn record_connection(why: &std::io::Error) {
    let what = "the connection was not taken";
    FAULTS.record((About::Connection, what), Some(&why.to_string()), "");
}

/// Counts a connection that came when all there may be were open.
pub(crate) fn record_full() {
    FAULTS.record((About::Full, "full"), None, "");
}

/// The failures of this process's API to tell the operator at `now`; each is given once.
#[must_use]
pub fn due(now: Instant) -> Vec<Fault> {
    FAULTS.due(now)
}

#[cfg(test)]
#[path = "faults_tests.rs"]
mod tests;
