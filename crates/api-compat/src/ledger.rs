//! The `ledger_state` every answer carries: the index's cursor and the round it stands in.

use radixd_index_store::{Rows, StoreError, View};
use radixd_indexer::{PipelineError, round_at, seeded_at};

use crate::model::LedgerState;

/// Why the ledger state could not be read.
#[derive(Debug)]
pub enum LedgerStateError {
    /// The index did not read.
    Store(StoreError),
    /// The index's round or seed row did not read.
    Round(PipelineError),
}

/// The ledger state the index stands at; `None` before it has a cursor and a round update.
///
/// # Errors
/// [`LedgerStateError`].
pub fn ledger_state(
    store: &View<'_>,
    network: &str,
) -> Result<Option<LedgerState>, LedgerStateError> {
    let Some(cursor) = store.cursor().map_err(LedgerStateError::Store)? else {
        return Ok(None);
    };
    ledger_state_at(store, network, cursor)
}

/// The proposer timestamp (Unix ms) of the round the index's cursor stands in, if known.
///
/// # Errors
/// [`LedgerStateError`].
pub fn tip_round_ms(store: &View<'_>) -> Result<Option<i64>, LedgerStateError> {
    let Some(cursor) = store.cursor().map_err(LedgerStateError::Store)? else {
        return Ok(None);
    };
    Ok(round_at(store, cursor)
        .map_err(LedgerStateError::Round)?
        .map(|(_, round)| round.proposer_timestamp_ms))
}

/// A positive duration as the Gateway writes it in messages (.NET
/// `FormatPositiveDurationHumanReadable`): "1 day, 2 hours, 1 minute, 5 seconds", the zero
/// parts left out; under a second, in milliseconds; "0 milliseconds" for none.
#[must_use]
pub fn human_duration(ms: i64) -> String {
    let ms = ms.max(0);
    let secs = ms / 1000;
    let parts = [
        (secs / 86_400, "day", "days"),
        (secs % 86_400 / 3600, "hour", "hours"),
        (secs % 3600 / 60, "minute", "minutes"),
        (secs % 60, "second", "seconds"),
    ];
    let mut out: Vec<String> = parts
        .iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|&(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
        .collect();
    if out.is_empty() && ms > 0 {
        out.push(format!(
            "{ms} {}",
            if ms == 1 {
                "millisecond"
            } else {
                "milliseconds"
            }
        ));
    }
    if out.is_empty() {
        return "0 milliseconds".into();
    }
    out.join(", ")
}

/// The ledger state at `state_version`, when the index can tell it: at or before its cursor and
/// at or after its first round update and the version it was seeded at. `None` otherwise.
///
/// # Errors
/// [`LedgerStateError`].
pub fn ledger_state_at(
    store: &View<'_>,
    network: &str,
    state_version: u64,
) -> Result<Option<LedgerState>, LedgerStateError> {
    let Some(cursor) = store.cursor().map_err(LedgerStateError::Store)? else {
        return Ok(None);
    };
    if state_version > cursor {
        return Ok(None);
    }
    if state_version < seeded_at(store).map_err(LedgerStateError::Round)? {
        return Ok(None);
    }
    let Some((_, round)) = round_at(store, state_version).map_err(LedgerStateError::Round)? else {
        return Ok(None);
    };
    Ok(Some(LedgerState {
        network: network.to_owned(),
        state_version,
        proposer_round_timestamp: iso_millis(round.proposer_timestamp_ms),
        epoch: round.epoch,
        round: round.round,
    }))
}

/// Unix milliseconds as the Gateway writes them: .NET's `yyyy-MM-ddTHH:mm:ss.FFFFFFFK` in UTC,
/// which drops the fraction's trailing zeros and, when nothing is left, its point
/// (`…:24.67Z`, `…:24Z`), as the recorded answers show.
#[must_use]
pub fn iso_millis(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let fraction = if millis == 0 {
        String::new()
    } else {
        format!(".{millis:03}").trim_end_matches('0').to_owned()
    };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}{fraction}Z",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60
    )
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian (H. Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::iso_millis;

    /// (year, month, day) to days since 1970-01-01 (H. Hinnant's `days_from_civil`).
    fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// `YYYY-MM-DDTHH:MM:SS[.f…]Z` back to Unix milliseconds.
    fn parse(text: &str) -> i64 {
        let n = |range: std::ops::Range<usize>| text[range].parse::<i64>().unwrap();
        let days = days_from_civil(n(0..4), n(5..7), n(8..10));
        let secs = days * 86_400 + n(11..13) * 3600 + n(14..16) * 60 + n(17..19);
        let fraction = text[19..text.len() - 1].trim_start_matches('.');
        let millis = if fraction.is_empty() {
            0
        } else {
            format!("{fraction:0<3}")[..3].parse::<i64>().unwrap()
        };
        secs * 1000 + millis
    }

    /// Every `proposer_round_timestamp` the mainnet Gateway wrote in the recorded answers
    /// (1 206, with 0 to 3 digits of fraction; `proposer-timestamps.txt.zst`) comes out the same.
    #[test]
    fn recorded_timestamps_come_out_the_same() {
        let stamps = radixd_testdata::read(
            radixd_testdata::mainnet_dir().join("../gateway-mainnet/proposer-timestamps.txt.zst"),
        )
        .unwrap();
        let stamps = String::from_utf8(stamps).unwrap();
        let mut fractions = std::collections::BTreeSet::new();
        for stamp in stamps.lines() {
            assert_eq!(iso_millis(parse(stamp)), stamp);
            fractions.insert(stamp.len());
        }
        assert_eq!(stamps.lines().count(), 1206);
        // "…:SSZ", "…:SS.fZ", "…:SS.ffZ", "…:SS.fffZ".
        assert_eq!(fractions.into_iter().collect::<Vec<_>>(), [20, 22, 23, 24]);
    }

    #[test]
    fn timestamps_come_out_as_the_gateway_writes_them() {
        for (ms, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (1_765_234_567_890, "2025-12-08T22:56:07.89Z"),
            (1_765_234_567_891, "2025-12-08T22:56:07.891Z"),
            (1_765_234_567_600, "2025-12-08T22:56:07.6Z"),
            (1_798_761_599_999, "2026-12-31T23:59:59.999Z"),
            (951_782_400_000, "2000-02-29T00:00:00Z"),
            (4_102_444_800_123, "2100-01-01T00:00:00.123Z"),
            (1_796_772_330_379, "2026-12-08T23:25:30.379Z"),
        ] {
            assert_eq!(iso_millis(ms), text);
        }
    }

    #[test]
    fn durations_read_as_the_gateway_writes_them() {
        assert_eq!(super::human_duration(0), "0 milliseconds");
        assert_eq!(super::human_duration(1), "1 millisecond");
        assert_eq!(super::human_duration(999), "999 milliseconds");
        assert_eq!(super::human_duration(1_000), "1 second");
        assert_eq!(super::human_duration(61_500), "1 minute, 1 second");
        assert_eq!(super::human_duration(3_600_000), "1 hour");
        assert_eq!(
            super::human_duration(2 * 86_400_000 + 7_322_000),
            "2 days, 2 hours, 2 minutes, 2 seconds"
        );
    }
}
