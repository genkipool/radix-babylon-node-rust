//! Anchoring the seed's tip: the epoch start it verifies from and the last round update.

use radixd_ledger_types::{LedgerHashes, RoundInfo, round_update};

use crate::SeedFailure;
use crate::node_db::NodeDb;
use crate::rules::epoch_start_roots;

/// Whether `node` has what a seed starts from: a transaction, and an epoch start and a round
/// update in its last `epoch_search` versions. A node that has just been made has not, and will.
///
/// # Errors
/// Any other [`SeedFailure`]: a database that does not read.
pub fn ready(node: &NodeDb, epoch_search: u64) -> Result<bool, SeedFailure> {
    let Some(tip) = node.tip()? else {
        return Ok(false);
    };
    let found =
        find_epoch_start(node, tip, epoch_search).and_then(|_| last_round(node, tip, epoch_search));
    match found {
        Ok(_) => Ok(true),
        Err(SeedFailure::NoEpochStart { .. } | SeedFailure::NoRoundUpdate { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The last round update at or before `tip`, searching back at most `search` versions (an
/// epoch start is a round update too, so the epoch search bounds this one).
pub(super) fn last_round(
    node: &NodeDb,
    tip: u64,
    search: u64,
) -> Result<(u64, RoundInfo), SeedFailure> {
    let lowest = tip.saturating_sub(search).max(1);
    let mut version = tip;
    while version >= lowest {
        let Some(raw) = node.raw_transaction(version)? else {
            break;
        };
        if let Some(round) = round_update(&raw) {
            return Ok((version, round));
        }
        version -= 1;
    }
    Err(SeedFailure::NoRoundUpdate {
        tip,
        searched: tip - version,
    })
}

pub(super) fn find_epoch_start(
    node: &NodeDb,
    tip: u64,
    epoch_search: u64,
) -> Result<(u64, LedgerHashes), SeedFailure> {
    let lowest = tip.saturating_sub(epoch_search).max(1);
    let mut version = tip;
    while version >= lowest {
        let Some((receipt, identifiers)) = node.receipt_and_identifiers(version)? else {
            break;
        };
        if let Some(roots) = epoch_start_roots(&receipt, &identifiers)? {
            return Ok((version, roots));
        }
        version -= 1;
    }
    Err(SeedFailure::NoEpochStart {
        tip,
        searched: tip - version,
    })
}
