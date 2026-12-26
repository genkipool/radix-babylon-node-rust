//! What sent a transaction: a user, consensus, or the ledger's own making.

use radix_transactions::model::{
    LedgerTransaction, RawLedgerTransaction, TransactionPayload as _, UserTransaction,
};

use crate::round::is_round_update;

/// A ledger transaction by what sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransactionKind {
    /// A user's, as signed.
    User(Box<UserTransaction>),
    /// Consensus closing a round.
    RoundUpdate,
    /// Genesis or a protocol update.
    System,
}

/// What sent a raw ledger transaction; `None` for bytes that do not decode as one (the stream
/// verifier has prepared every transaction before this is asked). A round update is told by how
/// it starts, without decoding it: most of the ledger is round updates.
#[must_use]
pub fn transaction_kind(raw: &[u8]) -> Option<TransactionKind> {
    if is_round_update(raw) {
        return Some(TransactionKind::RoundUpdate);
    }
    Some(
        match LedgerTransaction::from_raw(&RawLedgerTransaction::from_slice(raw)).ok()? {
            LedgerTransaction::UserV1(user) => {
                TransactionKind::User(Box::new(UserTransaction::V1(*user)))
            }
            LedgerTransaction::UserV2(user) => {
                TransactionKind::User(Box::new(UserTransaction::V2(*user)))
            }
            // A round update was told above and never comes here.
            LedgerTransaction::Genesis(_)
            | LedgerTransaction::FlashV1(_)
            | LedgerTransaction::RoundUpdateV1(_) => TransactionKind::System,
        },
    )
}

#[cfg(test)]
#[path = "kind_tests.rs"]
mod tests;
