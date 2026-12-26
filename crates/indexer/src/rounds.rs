//! The rounds the index keeps, and the versions it can answer from.

use radixd_index_store::{
    MARKERS_FROM, ROUNDS_FROM, Rows, SEEDED_AT, Store, Table, decode_u64_value, decode_version_key,
    version_key,
};
use radixd_ledger_types::RoundInfo;

use crate::PipelineError;

/// The round the ledger stood in at `version` (the last round update at or before it), with the
/// version it starts at, as far back as the index has taken round updates: `None` before the
/// first one.
///
/// # Errors
/// The store's, or a malformed row.
pub fn round_at(
    store: &impl Rows,
    version: u64,
) -> Result<Option<(u64, RoundInfo)>, PipelineError> {
    if version < rounds_from(store)? {
        return Ok(None);
    }
    store
        .last_at_or_before(Table::Round, &version_key(version))
        .map_err(PipelineError::Store)?
        .map(read_round)
        .transpose()
}

/// The first round the index knows, with the version it starts at; `None` before any.
///
/// # Errors
/// The store's, or a malformed row.
pub fn first_round(store: &impl Rows) -> Result<Option<(u64, RoundInfo)>, PipelineError> {
    first_round_from(store, &version_key(rounds_from(store)?))
}

/// [`first_round`], looked for from the key `from`: no round row is before it.
pub(crate) fn first_round_from(
    store: &impl Rows,
    from: &[u8],
) -> Result<Option<(u64, RoundInfo)>, PipelineError> {
    store
        .first_at_or_after(Table::Round, from)
        .map_err(PipelineError::Store)?
        .map(read_round)
        .transpose()
}

/// The first version whose round the index knows (its first round update), `None` before any.
///
/// # Errors
/// The store's, or a malformed row.
pub fn rounds_known_from(store: &Store) -> Result<Option<u64>, PipelineError> {
    Ok(first_round(store)?.map(|(start, _)| start))
}

/// The version the index was seeded at, the first one it can answer for: 0 when it was filled
/// from genesis.
///
/// # Errors
/// The store's, or a malformed row.
pub fn seeded_at(store: &impl Rows) -> Result<u64, PipelineError> {
    checkpoint(store, SEEDED_AT)
}

/// The first version all of whose markers the index has (see [`MARKERS_FROM`]); 0 when it has
/// every one's.
///
/// # Errors
/// The store's, or a malformed row.
pub fn markers_from(store: &impl Rows) -> Result<u64, PipelineError> {
    checkpoint(store, MARKERS_FROM)
}

/// A version no round row is before (see [`ROUNDS_FROM`]); 0 when none has been pruned.
fn rounds_from(store: &impl Rows) -> Result<u64, PipelineError> {
    checkpoint(store, ROUNDS_FROM)
}

/// The version `checkpoint` holds under `key`; 0 when it holds none.
fn checkpoint(store: &impl Rows, key: &[u8]) -> Result<u64, PipelineError> {
    store
        .lookup(Table::Checkpoint, key)
        .map_err(PipelineError::Store)?
        .map_or(Ok(0), |row| {
            decode_u64_value(&row).ok_or(PipelineError::BadCheckpoint)
        })
}

/// The round the index stands in: the round at its cursor.
///
/// # Errors
/// The store's, or a malformed row.
pub fn ledger_round(store: &Store) -> Result<Option<RoundInfo>, PipelineError> {
    match store.cursor().map_err(PipelineError::Store)? {
        Some(cursor) => Ok(round_at(store, cursor)?.map(|(_, round)| round)),
        None => Ok(None),
    }
}

pub(crate) fn round_row(version: u64, round: &RoundInfo) -> (Vec<u8>, Vec<u8>) {
    (version_key(version), round.to_bytes().to_vec())
}

/// A [`round_row`] back into the version the round starts at and the round.
fn read_round((key, row): (Vec<u8>, Vec<u8>)) -> Result<(u64, RoundInfo), PipelineError> {
    decode_version_key(&key)
        .zip(RoundInfo::from_bytes(&row))
        .ok_or(PipelineError::BadCheckpoint)
}
