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

/// Whether a probe's answer is news worth a log line: the first one, or a change.
#[must_use]
pub fn health_changed<T: PartialEq>(last: Option<&T>, now: &T) -> bool {
    last != Some(now)
}

/// The catalog id of what a changed health is told as. No answer is normal from a node that has
/// not answered since it started (`before` is `None`), and not from one that had.
#[must_use]
pub const fn health_message(before: Option<Health>, now: Health) -> &'static str {
    match now {
        Health::Up => "run-health-up",
        Health::Syncing => "run-health-syncing",
        Health::OutOfSync => "run-health-out-of-sync",
        Health::BootingPreGenesis => "run-health-pre-genesis",
        Health::Unknown => "run-health-unknown",
        Health::Unreachable if before.is_none() => "run-health-starting",
        Health::Unreachable => "run-health-unreachable",
    }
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
        assert!(health_changed(None, &1));
        assert!(health_changed(Some(&1), &2));
        assert!(!health_changed(Some(&2), &2));
    }

    #[test]
    fn no_answer_is_only_alarming_from_a_node_that_had_answered() {
        let none = Health::Unreachable;
        assert_eq!(health_message(None, none), "run-health-starting");
        let was = Some(Health::Up);
        assert_eq!(health_message(was, none), "run-health-unreachable");
        assert_eq!(health_message(None, Health::Up), "run-health-up");
        for (now, id) in [
            (Health::Syncing, "run-health-syncing"),
            (Health::OutOfSync, "run-health-out-of-sync"),
            (Health::BootingPreGenesis, "run-health-pre-genesis"),
            (Health::Unknown, "run-health-unknown"),
        ] {
            assert_eq!(health_message(was, now), id);
            assert_eq!(health_message(None, now), id);
        }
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
