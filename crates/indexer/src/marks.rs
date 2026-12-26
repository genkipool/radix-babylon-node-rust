//! The marks of the rows that need the whole ledger: an index writes them only if it has done so
//! since the first transaction, or since a seed that computed what came before.

use radixd_index_store::{Batch, Rows as _, Store, Table};

use crate::IndexError;
use crate::lockers::bad;

fn has_mark(store: &Store, first: u64, mark: &[u8]) -> Result<bool, IndexError> {
    let row = store.lookup(Table::Checkpoint, mark);
    Ok(row.map_err(bad(first))?.is_some())
}

/// Whether a stretch from `first` writes the rows `mark` tells of: `store` already holds them
/// all, or the stretch starts at the first transaction.
pub(crate) fn holds(store: &Store, first: u64, mark: &[u8]) -> Result<bool, IndexError> {
    Ok(first == 1 || has_mark(store, first, mark)?)
}

/// Sets `mark` when the stretch starts at the first transaction (a store commits it only on an
/// index with nothing past version 0).
pub(crate) fn set(batch: &mut Batch, first: u64, mark: &[u8]) {
    if first == 1 {
        batch.put(Table::Checkpoint, mark.to_vec(), Vec::new());
    }
}

/// [`holds`], and sets the mark if it was not there.
pub(crate) fn known(
    store: &Store,
    batch: &mut Batch,
    first: u64,
    mark: &[u8],
) -> Result<bool, IndexError> {
    if has_mark(store, first, mark)? {
        return Ok(true);
    }
    set(batch, first, mark);
    Ok(first == 1)
}
