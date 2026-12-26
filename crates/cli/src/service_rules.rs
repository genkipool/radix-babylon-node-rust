//! The decisions of `radixd run`'s loop that are not the supervisor's policy: when a health probe
//! is due, when to tell the operator about a restart, which sentence explains an error. Pure, so
//! they are tested here; the loop only does the I/O.

use std::io::ErrorKind;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;

use radixd_supervisor::Health;

/// How often the node's health is probed while it runs, in milliseconds.
pub const PROBE_EVERY_MS: u64 = 10_000;

/// Whether a probe is due at `at`: the node runs and the next probe's time has come.
#[must_use]
pub const fn probe_due(running: bool, at: u64, next_probe: u64) -> bool {
    running && at >= next_probe
}

/// When the probe after one made at `at` is due.
#[must_use]
pub const fn next_probe_after(at: u64) -> u64 {
    at.saturating_add(PROBE_EVERY_MS)
}

/// The seconds to tell the operator a restarted node waits before it starts again: only after
/// a restart, while no node runs and the start is still ahead.
#[must_use]
pub const fn restart_wait_seconds(
    restarts: u64,
    running: bool,
    at: u64,
    start_at: u64,
) -> Option<u64> {
    if restarts > 0 && !running && at < start_at {
        Some((start_at - at).div_ceil(1000))
    } else {
        None
    }
}

/// Whole seconds since the loop began, from its millisecond clock.
#[must_use]
pub const fn uptime_seconds(at_ms: u64) -> u64 {
    at_ms / 1000
}

/// The stop grace in milliseconds, from the configuration's seconds.
#[must_use]
pub const fn grace_ms(seconds: u32) -> u64 {
    seconds as u64 * 1000
}

/// What a health probe brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probed {
    /// The node's own answer.
    Health(Health),
    /// An answer with an HTTP error: something listens there, and it may not be the node.
    Status(u16),
    /// No answer, or not a whole one, and why.
    Nothing(String),
}

impl Probed {
    /// The health it stands for: a node that says nothing of its health is not reached.
    #[must_use]
    pub const fn health(&self) -> Health {
        match self {
            Self::Health(health) => *health,
            Self::Status(_) | Self::Nothing(_) => Health::Unreachable,
        }
    }

    /// Whether it tells the same as `other`: one failed connection is like another, whatever
    /// the system calls each.
    #[must_use]
    pub fn like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Nothing(_), Self::Nothing(_)) => true,
            _ => self == other,
        }
    }
}

/// The catalog id of what a changed health is told as. No answer is normal from a node that has
/// not answered since it started (`answered` is false), and not from one that had.
#[must_use]
pub const fn health_message(answered: bool, now: &Probed) -> &'static str {
    let health = match now {
        Probed::Status(_) => return "run-health-refused",
        Probed::Nothing(_) => Health::Unreachable,
        Probed::Health(health) => *health,
    };
    match health {
        Health::Up => "run-health-up",
        Health::Syncing => "run-health-syncing",
        Health::OutOfSync => "run-health-out-of-sync",
        Health::BootingPreGenesis => "run-health-pre-genesis",
        Health::Unknown => "run-health-unknown",
        Health::Unreachable if !answered => "run-health-starting",
        Health::Unreachable => "run-health-unreachable",
    }
}

/// How long a node may run without ever telling its health before that is told once more.
pub const SILENT_MS: u64 = 600_000;

/// How often a node that cannot be started for the same reason is told again.
pub const RETELL_MS: u64 = 3_600_000;

/// Whether a failed start, told as `text` at `at`, is news: the wait between two tries is a
/// minute at most, and each would write the same lines. `last` is the one told last, and when.
#[must_use]
pub fn failure_is_news(last: Option<&(String, u64)>, text: &str, at: u64) -> bool {
    last.is_none_or(|(told, when)| told != text || at.saturating_sub(*when) >= RETELL_MS)
}

/// The catalog id of the reason the node's program could not be started.
#[must_use]
pub const fn start_failure_reason(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NotFound => "run-reason-missing",
        ErrorKind::PermissionDenied => "run-reason-permission",
        _ => "run-reason-other",
    }
}

/// How the node's process ended: the catalog id of the words for it and the number they name.
/// `forced` when it was radixd that killed it; any other SIGKILL is most often the system's,
/// out of memory.
#[must_use]
pub fn ending(status: ExitStatus, forced: bool) -> (&'static str, u64) {
    let number = |n: i32| u64::from(n.unsigned_abs());
    match (status.code(), status.signal()) {
        (Some(code), _) => ("run-end-code", number(code)),
        (None, Some(9)) if !forced => ("run-end-killed", 9),
        (None, signal) => ("run-end-signal", number(signal.unwrap_or(0))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_probe_is_due_only_for_a_running_node_once_its_time_has_come() {
        assert!(probe_due(true, 10_000, 10_000));
        assert!(probe_due(true, 10_001, 10_000));
        assert!(!probe_due(true, 9_999, 10_000));
        assert!(!probe_due(false, 20_000, 10_000));
        assert_eq!(next_probe_after(5), 10_005);
        assert_eq!(next_probe_after(u64::MAX), u64::MAX);
    }

    #[test]
    fn a_restart_wait_is_told_only_after_a_restart_while_the_start_is_ahead() {
        assert_eq!(restart_wait_seconds(1, false, 1_000, 3_500), Some(3));
        assert_eq!(restart_wait_seconds(1, false, 1_000, 2_000), Some(1));
        assert_eq!(restart_wait_seconds(0, false, 1_000, 3_500), None);
        assert_eq!(restart_wait_seconds(1, true, 1_000, 3_500), None);
        assert_eq!(restart_wait_seconds(1, false, 3_500, 3_500), None);
        assert_eq!(restart_wait_seconds(1, false, 4_000, 3_500), None);
    }

    #[test]
    fn only_a_new_health_is_news() {
        let nothing = |why: &str| Probed::Nothing(why.to_owned());
        let up = Probed::Health(Health::Up);
        assert!(up.like(&up) && !up.like(&Probed::Health(Health::Syncing)));
        assert!(nothing("refused").like(&nothing("timeout")));
        assert!(!nothing("refused").like(&up) && !up.like(&nothing("refused")));
        assert!(Probed::Status(404).like(&Probed::Status(404)));
        assert!(!Probed::Status(404).like(&Probed::Status(500)));
        assert!(!Probed::Status(404).like(&nothing("refused")));
    }

    #[test]
    fn what_is_not_the_node_s_answer_does_not_reach_it() {
        assert_eq!(Probed::Health(Health::Syncing).health(), Health::Syncing);
        assert_eq!(Probed::Status(500).health(), Health::Unreachable);
        assert_eq!(Probed::Nothing(String::new()).health(), Health::Unreachable);
    }

    #[test]
    fn no_answer_is_only_alarming_from_a_node_that_had_answered() {
        let none = Probed::Nothing(String::new());
        assert_eq!(health_message(false, &none), "run-health-starting");
        assert_eq!(health_message(true, &none), "run-health-unreachable");
        for answered in [true, false] {
            let refused = health_message(answered, &Probed::Status(404));
            assert_eq!(refused, "run-health-refused");
        }
        for (now, id) in [
            (Health::Up, "run-health-up"),
            (Health::Syncing, "run-health-syncing"),
            (Health::OutOfSync, "run-health-out-of-sync"),
            (Health::BootingPreGenesis, "run-health-pre-genesis"),
            (Health::Unknown, "run-health-unknown"),
        ] {
            assert_eq!(health_message(true, &Probed::Health(now)), id);
            assert_eq!(health_message(false, &Probed::Health(now)), id);
        }
    }

    #[test]
    fn the_same_failed_start_is_news_once_an_hour_and_another_at_once() {
        let last = ("missing".to_owned(), 5_000);
        assert!(failure_is_news(None, "missing", 0));
        assert!(!failure_is_news(Some(&last), "missing", 65_000));
        assert!(!failure_is_news(Some(&last), "missing", 4_999 + RETELL_MS));
        assert!(failure_is_news(Some(&last), "missing", 5_000 + RETELL_MS));
        assert!(failure_is_news(Some(&last), "no permission", 6_000));
    }

    #[test]
    fn times_are_converted_in_whole_units() {
        assert_eq!(uptime_seconds(2_999), 2);
        assert_eq!(uptime_seconds(3_000), 3);
        assert_eq!(grace_ms(60), 60_000);
        assert_eq!(grace_ms(u32::MAX), u64::from(u32::MAX) * 1000);
    }

    #[test]
    fn an_ending_is_a_code_a_signal_or_somebody_elses_kill() {
        let of = |raw, forced| ending(ExitStatus::from_raw(raw), forced);
        assert_eq!(of(0, false), ("run-end-code", 0));
        assert_eq!(of(143 << 8, false), ("run-end-code", 143));
        assert_eq!(of(11, false), ("run-end-signal", 11));
        assert_eq!(of(9, false), ("run-end-killed", 9));
        assert_eq!(of(9, true), ("run-end-signal", 9));
    }

    #[test]
    fn errors_have_their_own_sentences() {
        assert_eq!(
            start_failure_reason(ErrorKind::NotFound),
            "run-reason-missing"
        );
        assert_eq!(
            start_failure_reason(ErrorKind::PermissionDenied),
            "run-reason-permission"
        );
        assert_eq!(start_failure_reason(ErrorKind::Other), "run-reason-other");
    }
}
