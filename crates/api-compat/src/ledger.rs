//! The `ledger_state` every answer carries: the index's cursor and the round it stands in.

use radixd_index_store::{Store, StoreError};
use radixd_indexer::{PipelineError, round_at, rounds_known_from};

use crate::model::LedgerState;

/// Why the ledger state could not be read.
#[derive(Debug)]
pub enum LedgerStateError {
    Store(StoreError),
    Round(PipelineError),
}

/// The ledger state the index stands at; `None` before it has a cursor and a round update.
///
/// # Errors
/// [`LedgerStateError`].
pub fn ledger_state(store: &Store, network: &str) -> Result<Option<LedgerState>, LedgerStateError> {
    let Some(cursor) = store.cursor().map_err(LedgerStateError::Store)? else {
        return Ok(None);
    };
    ledger_state_at(store, network, cursor)
}

/// The ledger state at `state_version`, when the index can tell it: at or before its cursor and
/// at or after its first round update. `None` otherwise.
///
/// # Errors
/// [`LedgerStateError`].
pub fn ledger_state_at(
    store: &Store,
    network: &str,
    state_version: u64,
) -> Result<Option<LedgerState>, LedgerStateError> {
    let Some(cursor) = store.cursor().map_err(LedgerStateError::Store)? else {
        return Ok(None);
    };
    let from = rounds_known_from(store).map_err(LedgerStateError::Round)?;
    if state_version > cursor || from.is_none_or(|from| state_version < from) {
        return Ok(None);
    }
    let Some(round) = round_at(store, state_version).map_err(LedgerStateError::Round)? else {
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

/// Unix milliseconds as the Gateway writes them: `YYYY-MM-DDTHH:MM:SS.mmmZ`, UTC.
#[must_use]
pub fn iso_millis(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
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
    use super::iso_millis;

    #[test]
    fn timestamps_come_out_as_the_gateway_writes_them() {
        for (ms, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (1_765_234_567_890, "2025-12-08T22:56:07.890Z"),
            (1_798_761_599_999, "2026-12-31T23:59:59.999Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (4_102_444_800_123, "2100-01-01T00:00:00.123Z"),
        ] {
            assert_eq!(iso_millis(ms), text);
        }
    }
}
