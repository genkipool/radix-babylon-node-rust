//! The epochs each validator was active in, with its proposals: a `validator_epoch` row holds
//! many epochs and the totals before them, written again at each epoch change.

use super::*;

/// Marks an index filled from the first transaction as holding every epoch (a store commits the
/// mark only on an index with nothing past version 0). Whether it did.
pub(super) fn from_genesis(batch: &mut Batch, first: u64) -> bool {
    if first == 1 {
        batch.put(Table::Checkpoint, UPTIME_FROM.to_vec(), u64_value(0));
    }
    first == 1
}

impl StretchState<'_> {
    /// The validator's row for `epoch`: its last one, or a new one that goes on from it.
    fn uptime_row(
        &self,
        validator: &NodeId,
        epoch: u64,
        version: u64,
    ) -> Result<UptimeRow, IndexError> {
        let malformed = || {
            IndexError::Store(
                version,
                format!("malformed {:?} row", Table::ValidatorEpoch),
            )
        };
        let last = if let Some(last) = self.uptimes.get(validator) {
            Some(last.clone())
        } else {
            self.store
                .last_versioned(Table::ValidatorEpoch, validator.as_bytes(), u64::MAX)
                .map_err(bad(version))?
                .map(|(row, value)| Some((row, UptimeRow::from_bytes(&value)?)))
                .map(|row| row.ok_or_else(malformed))
                .transpose()?
        };
        match last {
            None => Ok(UptimeRow::default()),
            Some((row, last)) if row == uptime_row_of(epoch) => Ok(last),
            Some((_, last)) => last
                .after()
                .map(UptimeRow::going_on_from)
                .ok_or(IndexError::Uptime(version, *validator)),
        }
    }
}

/// The uptime rows of one transaction (none but at an epoch change). The first epoch change an
/// index without earlier ones sees is where its uptimes start.
pub(super) fn index_uptime(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    let emissions = radixd_ingest::validator_emissions(receipt)
        .map_err(|validator| IndexError::Uptime(version, validator))?;
    let Some(first) = emissions.first() else {
        return Ok(());
    };
    if !entries.uptime_known {
        let marked = entries
            .store
            .lookup(Table::Checkpoint, UPTIME_FROM)
            .map_err(bad(version))?;
        if marked.is_none() {
            batch.put(
                Table::Checkpoint,
                UPTIME_FROM.to_vec(),
                u64_value(first.epoch),
            );
        }
        entries.uptime_known = true;
    }
    for emission in emissions {
        let mut row = entries.uptime_row(&emission.validator, emission.epoch, version)?;
        row.set(emission.epoch, emission.made, emission.missed);
        let at = uptime_row_of(emission.epoch);
        batch.put(
            Table::ValidatorEpoch,
            uptime_key(&emission.validator.0, at),
            row.to_bytes(),
        );
        entries.uptimes.insert(emission.validator, (at, row));
    }
    Ok(())
}
