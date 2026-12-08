//! The decisions of `radixd run`'s loop that are not the supervisor's policy: when a health probe
//! is due, when to tell the operator about a restart, which sentence explains an error. Pure, so
//! they are tested here; the loop only does the I/O.

use std::io::ErrorKind;

use crate::ReadError;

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

/// How a failed read of a file is told.
#[must_use]
pub const fn read_error_of(kind: ErrorKind) -> ReadError {
    match kind {
        ErrorKind::NotFound => ReadError::NotFound,
        ErrorKind::PermissionDenied => ReadError::PermissionDenied,
        ErrorKind::InvalidData => ReadError::NotText,
        _ => ReadError::Other,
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
    fn times_are_converted_in_whole_units() {
        assert_eq!(uptime_seconds(2_999), 2);
        assert_eq!(uptime_seconds(3_000), 3);
        assert_eq!(grace_ms(60), 60_000);
        assert_eq!(grace_ms(u32::MAX), u64::from(u32::MAX) * 1000);
    }

    #[test]
    fn errors_have_their_own_sentences() {
        assert_eq!(read_error_of(ErrorKind::NotFound), ReadError::NotFound);
        assert_eq!(
            read_error_of(ErrorKind::PermissionDenied),
            ReadError::PermissionDenied
        );
        assert_eq!(read_error_of(ErrorKind::InvalidData), ReadError::NotText);
        assert_eq!(read_error_of(ErrorKind::Interrupted), ReadError::Other);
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
