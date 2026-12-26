//! Checks a stream of committed transactions against the ledger's own roots, without trusting
//! whoever served them: each raw transaction must hash to the ledger transaction hash its
//! identifiers name, and the receipt and transaction accumulators, rebuilt here leaf by leaf,
//! must reach exactly the `receipt_root` and `transaction_root` the identifiers carry. Those
//! roots are what the validators sign (ledger proofs), so once the last root of a run equals a
//! signed proof's, every transaction and receipt before it is the signed ledger.

use radix_common::crypto::Hash;
use radix_common::prelude::*;
use radix_engine_interface::types::Emitter;
use radix_transactions::model::{
    LedgerTransactionHashesV2, PreparationSettings, PrepareError, RawLedgerTransaction,
};

use crate::accumulator::EpochAccumulator;
use crate::{
    CommittedTransactionIdentifiers, LedgerHashes, LedgerTransactionReceipt,
    consensus_receipt_hash, decode_identifiers, decode_receipt,
};

/// A transaction that passed every check.
#[derive(Debug, Clone)]
pub struct Verified {
    /// The state version the transaction committed.
    pub state_version: u64,
    /// Its receipt, as the ledger holds it.
    pub receipt: LedgerTransactionReceipt,
    /// Its identifiers and the ledger's roots after it.
    pub identifiers: CommittedTransactionIdentifiers,
    /// The transaction's hashes (its intent's and its subintents' too), computed here from its
    /// bytes: of those in `identifiers` only the ledger transaction hash is checked.
    pub hashes: LedgerTransactionHashesV2,
    /// This transaction ended its epoch.
    pub epoch_change: bool,
}

/// Why a transaction was refused; nothing after it is accepted until the stream is restarted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// Not the version that comes next.
    OutOfOrder {
        /// The version that comes next.
        expected: u64,
        /// The version that came.
        got: u64,
    },
    /// Bytes that do not decode as what they claim.
    Undecodable {
        /// Its state version.
        version: u64,
        /// What does not decode, and why.
        what: String,
    },
    /// The raw transaction does not hash to the identifiers' ledger transaction hash.
    TransactionHash {
        /// Its state version.
        version: u64,
    },
    /// The rebuilt receipt accumulator does not reach the identifiers' `receipt_root`.
    ReceiptRoot {
        /// The state version where the roots part.
        version: u64,
    },
    /// The rebuilt transaction accumulator does not reach the identifiers' `transaction_root`.
    TransactionRoot {
        /// The state version where the roots part.
        version: u64,
    },
}

/// Where the stream stands: the last verified version and its roots.
#[derive(Debug, Clone)]
pub struct StreamVerifier {
    last: u64,
    roots: LedgerHashes,
    receipts: EpochAccumulator,
    transactions: EpochAccumulator,
}

/// A raw ledger transaction's hashes, computed from its bytes.
///
/// # Errors
/// [`PrepareError`] for bytes that are not one.
pub fn transaction_hashes(raw: &[u8]) -> Result<LedgerTransactionHashesV2, PrepareError> {
    // The preparation limits bound sizes only, not the hash; genesis transactions are larger
    // than a user's, and whoever read the bytes already bounds them.
    let settings = PreparationSettings {
        max_ledger_payload_length: usize::MAX,
        max_user_payload_length: usize::MAX,
        ..PreparationSettings::latest()
    };
    let prepared = RawLedgerTransaction::from_slice(raw).prepare(&settings)?;
    Ok(prepared.create_hashes())
}

/// The receipt ends its epoch (the consensus manager emitted `EpochChangeEvent`).
#[must_use]
pub fn is_epoch_change(receipt: &LedgerTransactionReceipt) -> bool {
    let manager = CONSENSUS_MANAGER.into_node_id();
    receipt.application_events.iter().any(|e| {
        matches!(&e.type_id.0, Emitter::Method(node, _) if *node == manager)
            && e.type_id.1 == "EpochChangeEvent"
    })
}

impl StreamVerifier {
    /// Before genesis: version 0, every root zero, and the first epoch starts there.
    #[must_use]
    pub fn from_pre_genesis() -> Self {
        let zero = Hash([0; Hash::LENGTH]);
        Self::at_epoch_start(
            0,
            LedgerHashes {
                state_root: zero,
                transaction_root: zero,
                receipt_root: zero,
            },
        )
    }

    /// Right after the epoch-change transaction at `version`, whose roots are `roots` (taken from
    /// a signed epoch proof, or from a run verified earlier).
    #[must_use]
    pub fn at_epoch_start(version: u64, roots: LedgerHashes) -> Self {
        Self {
            last: version,
            roots,
            receipts: EpochAccumulator::new(roots.receipt_root),
            transactions: EpochAccumulator::new(roots.transaction_root),
        }
    }

    /// The last verified version and the roots after it.
    #[must_use]
    pub const fn verified_up_to(&self) -> (u64, LedgerHashes) {
        (self.last, self.roots)
    }

    /// Checks the next transaction. On a refusal the verifier is unchanged.
    ///
    /// # Errors
    /// Any of [`VerifyError`].
    pub fn accept_next(
        &mut self,
        version: u64,
        raw: &[u8],
        receipt: &[u8],
        identifiers: &[u8],
    ) -> Result<Verified, VerifyError> {
        let expected = self.last.saturating_add(1);
        if version != expected {
            return Err(VerifyError::OutOfOrder {
                expected,
                got: version,
            });
        }
        let undecodable = |what: String| VerifyError::Undecodable { version, what };
        let ids = decode_identifiers(identifiers).map_err(|e| undecodable(format!("{e:?}")))?;
        let receipt = decode_receipt(receipt).map_err(|e| undecodable(format!("{e:?}")))?;
        let hashes = transaction_hashes(raw).map_err(|e| undecodable(format!("{e:?}")))?;
        if hashes.ledger_transaction_hash != ids.transaction_hashes.ledger_transaction_hash {
            return Err(VerifyError::TransactionHash { version });
        }
        let mut receipts = self.receipts.clone();
        if receipts.add_leaf(consensus_receipt_hash(&receipt))
            != ids.resultant_ledger_hashes.receipt_root
        {
            return Err(VerifyError::ReceiptRoot { version });
        }
        let mut transactions = self.transactions.clone();
        let leaf = ids.transaction_hashes.ledger_transaction_hash.into_hash();
        if transactions.add_leaf(leaf) != ids.resultant_ledger_hashes.transaction_root {
            return Err(VerifyError::TransactionRoot { version });
        }
        let epoch_change = is_epoch_change(&receipt);
        let roots = ids.resultant_ledger_hashes;
        *self = if epoch_change {
            Self::at_epoch_start(version, roots)
        } else {
            Self {
                last: version,
                roots,
                receipts,
                transactions,
            }
        };
        Ok(Verified {
            state_version: version,
            receipt,
            identifiers: ids,
            hashes,
            epoch_change,
        })
    }
}
