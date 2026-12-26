//! The round a transaction closes: what the Gateway reports as a ledger state's epoch, round
//! and proposer round timestamp (`LedgerTransactionProcessor`: each round update transaction
//! sets them, every other transaction carries them on).

use radix_transactions::model::{LedgerTransaction, RawLedgerTransaction, TransactionPayload};

/// How every raw round update transaction starts: the transaction payload prefix, the
/// any-transaction enum at its ledger-transaction variant (7) with one field, and the ledger
/// transaction enum at `RoundUpdateV1` (2). Other transactions are not decoded to look for one;
/// round updates are, whatever their size (the leaders of missed rounds grow them).
const ROUND_UPDATE_PREFIX: [u8; 6] = [0x4d, 0x22, 0x07, 0x01, 0x22, 0x02];

/// The epoch, round and proposer timestamp a round update transaction sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundInfo {
    /// The epoch the round is in.
    pub epoch: u64,
    /// The round, counted within its epoch.
    pub round: u64,
    /// The time the round's proposer gave, in milliseconds since the Unix epoch.
    pub proposer_timestamp_ms: i64,
}

impl RoundInfo {
    /// Epoch ‖ round ‖ timestamp, big-endian, as the index keeps it.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; 24] {
        let mut out = [0u8; 24];
        out[..8].copy_from_slice(&self.epoch.to_be_bytes());
        out[8..16].copy_from_slice(&self.round.to_be_bytes());
        out[16..].copy_from_slice(&self.proposer_timestamp_ms.to_be_bytes());
        out
    }

    /// Back from [`Self::to_bytes`]; `None` when malformed.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; 24] = bytes.try_into().ok()?;
        let (epoch, rest) = bytes.split_first_chunk::<8>()?;
        let (round, timestamp) = rest.split_first_chunk::<8>()?;
        Some(Self {
            epoch: u64::from_be_bytes(*epoch),
            round: u64::from_be_bytes(*round),
            proposer_timestamp_ms: i64::from_be_bytes(timestamp.try_into().ok()?),
        })
    }
}

/// Whether a raw ledger transaction starts as every round update does.
pub(crate) fn is_round_update(raw: &[u8]) -> bool {
    raw.starts_with(&ROUND_UPDATE_PREFIX)
}

/// The round a raw ledger transaction sets, when it is a round update; `None` for any other
/// transaction (or bytes that do not decode as one: the stream verifier has prepared every
/// transaction before this is asked).
#[must_use]
pub fn round_update(raw: &[u8]) -> Option<RoundInfo> {
    if !is_round_update(raw) {
        return None;
    }
    let raw = RawLedgerTransaction::from_slice(raw);
    round_info(LedgerTransaction::from_raw(&raw).ok()?)
}

/// The round a ledger transaction sets: `None` unless it is a round update.
fn round_info(transaction: LedgerTransaction) -> Option<RoundInfo> {
    match transaction {
        LedgerTransaction::RoundUpdateV1(update) => Some(RoundInfo {
            epoch: update.epoch.number(),
            round: update.round.number(),
            proposer_timestamp_ms: update.proposer_timestamp_ms,
        }),
        _ => None,
    }
}

#[cfg(test)]
#[path = "round_tests.rs"]
mod tests;
