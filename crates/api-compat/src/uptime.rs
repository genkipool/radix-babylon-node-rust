//! `/statistics/validators/uptime`: the proposals validators made and missed, and the epochs they
//! were active in, between two ledger states, as the Gateway's
//! `ValidatorQuerier.ValidatorsUptimeStatistics` counts them.
//!
//! It takes the totals at the last epoch a validator was active in, up to the ledger state's, less
//! those at the first from `from_ledger_state`'s on: so that first epoch is not counted. When
//! there is no such earlier epoch, it answers with the totals from genesis, whatever
//! `from_ledger_state` says.
//!
//! An index made from a node that prunes does not have the totals from genesis: a request that
//! needs them is refused, never answered with a part.

use radix_common::types::NodeId;
use radixd_index_store::{
    Rows, Table, UPTIME_FROM, Uptime, UptimeRow, View, decode_u64_value, decode_uptime_key,
    uptime_key, uptime_row_of,
};
use serde::Serialize;

use crate::nf_data::DataError;

/// A validator's part between two epochs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct UptimeItem {
    address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposals_made: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposals_missed: Option<u64>,
    epochs_active_in: u64,
}

impl UptimeItem {
    /// `did` by the entity at `address`. One never active has no proposals told.
    pub(crate) fn new(address: String, did: Uptime) -> Self {
        let active = did.epochs > 0;
        Self {
            address,
            proposals_made: active.then_some(did.made),
            proposals_missed: active.then_some(did.missed),
            epochs_active_in: did.epochs,
        }
    }
}

/// The first epoch the index has every active validator of (0: from genesis); `None` when it
/// has none yet.
pub(crate) fn uptime_from(store: &View<'_>) -> Result<Option<u64>, DataError> {
    store
        .lookup(Table::Checkpoint, UPTIME_FROM)?
        .map(|value| decode_u64_value(&value).ok_or(DataError::Malformed))
        .transpose()
}

/// What `validator` did from epoch `from` to `to`, in an index with every epoch from `known` on;
/// `None` when that takes older ones.
pub(crate) fn uptime_between(
    store: &View<'_>,
    validator: &NodeId,
    (from, to): (u64, u64),
    known: u64,
) -> Result<Option<Uptime>, DataError> {
    let last = up_to(store, validator, to)?;
    let first = up_to_first(store, validator, from)?;
    Ok(match first {
        Some(first) if from >= known && first.epochs < last.epochs => {
            Some(less(last, first).ok_or(DataError::Malformed)?)
        }
        _ => (known == 0).then_some(last),
    })
}

fn less(last: Uptime, first: Uptime) -> Option<Uptime> {
    Some(Uptime {
        made: last.made.checked_sub(first.made)?,
        missed: last.missed.checked_sub(first.missed)?,
        epochs: last.epochs.checked_sub(first.epochs)?,
    })
}

/// The totals up to and with epoch `to`.
fn up_to(store: &View<'_>, validator: &NodeId, to: u64) -> Result<Uptime, DataError> {
    let prefix = validator.as_bytes();
    let Some((at, value)) =
        store.last_versioned(Table::ValidatorEpoch, prefix, uptime_row_of(to))?
    else {
        return Ok(Uptime::default());
    };
    UptimeRow::from_bytes(&value)
        .and_then(|row| row.up_to(at, to))
        .ok_or(DataError::Malformed)
}

/// The totals up to and with the first epoch from `from` on `validator` was active in.
fn up_to_first(
    store: &View<'_>,
    validator: &NodeId,
    from: u64,
) -> Result<Option<Uptime>, DataError> {
    let start = uptime_key(&validator.0, uptime_row_of(from));
    // Its epochs in the row of `from` may all be earlier: then the next row has it.
    for (key, value) in store.rows_from(Table::ValidatorEpoch, &start, 2)? {
        let (of, at) = decode_uptime_key(&key).ok_or(DataError::Malformed)?;
        if of != validator.0 {
            break;
        }
        let row = UptimeRow::from_bytes(&value).ok_or(DataError::Malformed)?;
        let first = row.epochs(at).find(|&epoch| epoch >= from);
        if let Some(first) = first {
            return row.up_to(at, first).ok_or(DataError::Malformed).map(Some);
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "uptime_tests.rs"]
mod tests;
