//! The on-ledger receipt and the committed transaction identifiers, mirrored from the node
//! (`babylon-node` `core-rust/state-manager/src/receipt.rs` and `types.rs` at `v1.4.0.0`) so they
//! decode and re-encode byte for byte, and the hashes consensus agrees on: the `ConsensusReceipt`
//! hash that the signed `receipt_root` accumulates.
//!
//! Only what the chain itself holds is here (outcome, state changes, application events). What
//! the node computes locally (fee summary, balance changes) is not on the ledger and is derived
//! by the ingester.
// Its numbers come from outside: every sum says what it does when it does not fit.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![warn(missing_docs)]

use radix_common::crypto::{Hash, hash};
use radix_common::prelude::*;
use radix_engine_interface::types::EventTypeIdentifier;
use radix_transactions::model::LedgerTransactionHashesV1;
use radix_transactions::model::LedgerTransactionHashesV2;

mod accumulator;
mod kind;
mod merkle;
mod proofs;
mod round;
mod signers;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod verify;
mod versions;

pub use accumulator::EpochAccumulator;
pub use kind::{TransactionKind, transaction_kind};
pub use merkle::merkle_root;
pub use proofs::{
    CheckedProof, ProofError, Validator, ValidatorSet, announced_set, check_proof, quorum,
};
pub use round::{RoundInfo, round_update};
pub use signers::signer_keys;
pub use verify::{StreamVerifier, Verified, VerifyError, is_epoch_change, transaction_hashes};
pub use versions::*;

/// What a transaction did, as the ledger records it.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub enum LedgerTransactionOutcome {
    /// It ran to the end and its changes stand.
    Success,
    /// It failed: only its fees (and what goes with them) stand.
    Failure,
}

/// A partition-level change.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub enum PartitionChangeAction {
    /// Every substate of the partition was deleted.
    Delete,
}

/// A substate-level change, with the substate's raw SBOR value before and after.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub enum SubstateChangeAction {
    /// The substate did not exist before.
    Create {
        /// The value written.
        new: Vec<u8>,
    },
    /// The substate was written over.
    Update {
        /// The value written.
        new: Vec<u8>,
        /// The value it replaced.
        previous: Vec<u8>,
    },
    /// The substate no longer exists.
    Delete {
        /// The value deleted.
        previous: Vec<u8>,
    },
}

/// Items by node and partition (the node's `ByPartition`).
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
#[sbor(categorize_types = "T")]
pub struct ByPartition<T> {
    /// Each node's partitions with their item, in the order the ledger lists them.
    pub by_node_id: IndexMap<NodeId, IndexMap<PartitionNumber, T>>,
}

/// Items by node, partition and substate key (the node's `BySubstate`).
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
#[sbor(categorize_types = "T")]
pub struct BySubstate<T> {
    /// Each node's partitions, and in them each substate's item, in the order the ledger lists them.
    pub by_node_id: IndexMap<NodeId, IndexMap<PartitionNumber, IndexMap<SubstateKey, T>>>,
}

/// Every state change of a transaction.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct LedgerStateChanges {
    /// Changes to whole partitions.
    pub partition_level_changes: ByPartition<PartitionChangeAction>,
    /// Changes to single substates.
    pub substate_level_changes: BySubstate<SubstateChangeAction>,
}

/// An event an application emitted, with its SBOR payload.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct ApplicationEvent {
    /// Who emitted it and the event's name.
    pub type_id: EventTypeIdentifier,
    /// Its payload: SBOR of the type the emitter's blueprint gives that name.
    pub data: Vec<u8>,
}

/// The receipt as the ledger holds it.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct LedgerTransactionReceiptV1 {
    /// Whether it succeeded.
    pub outcome: LedgerTransactionOutcome,
    /// What it changed.
    pub state_changes: LedgerStateChanges,
    /// The events it emitted, in order.
    pub application_events: Vec<ApplicationEvent>,
}

/// The ledger's three roots after a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Sbor)]
pub struct LedgerHashes {
    /// Root of the state tree.
    pub state_root: Hash,
    /// Root of the epoch's transactions so far.
    pub transaction_root: Hash,
    /// Root of the epoch's receipts so far (their [`consensus_receipt_hash`]es).
    pub receipt_root: Hash,
}

/// A committed transaction's identifiers as the node first stored them.
#[derive(Debug, Clone, PartialEq, Eq, Sbor)]
pub struct CommittedTransactionIdentifiersV1 {
    /// The transaction's hashes, by kind of transaction.
    pub transaction_hashes: LedgerTransactionHashesV1,
    /// The ledger's roots once it is committed.
    pub resultant_ledger_hashes: LedgerHashes,
    /// The time its round's proposer gave, in milliseconds since the Unix epoch.
    pub proposer_timestamp_ms: i64,
}

/// The same since transactions may hold subintents, whose hashes are listed too.
#[derive(Debug, Clone, PartialEq, Eq, Sbor)]
pub struct CommittedTransactionIdentifiersV2 {
    /// The transaction's hashes, by kind of transaction.
    pub transaction_hashes: LedgerTransactionHashesV2,
    /// The ledger's roots once it is committed.
    pub resultant_ledger_hashes: LedgerHashes,
    /// The time its round's proposer gave, in milliseconds since the Unix epoch.
    pub proposer_timestamp_ms: i64,
}

impl From<CommittedTransactionIdentifiersV1> for CommittedTransactionIdentifiersV2 {
    fn from(v: CommittedTransactionIdentifiersV1) -> Self {
        Self {
            transaction_hashes: v.transaction_hashes.into(),
            resultant_ledger_hashes: v.resultant_ledger_hashes,
            proposer_timestamp_ms: v.proposer_timestamp_ms,
        }
    }
}

#[derive(ScryptoSbor)]
struct PartitionChange {
    node_id: NodeId,
    partition_num: PartitionNumber,
    action: PartitionChangeAction,
}

#[derive(ScryptoSbor)]
struct SubstateChange {
    node_id: NodeId,
    partition_num: PartitionNumber,
    substate_key: SubstateKey,
    action: SubstateChangeAction,
}

/// The compressed receipt whose hash consensus signs over (`receipt_root` accumulates it).
#[derive(ScryptoCategorize, ScryptoEncode)]
struct ConsensusReceipt {
    outcome: LedgerTransactionOutcome,
    substate_change_root: Hash,
    event_root: Hash,
}

/// Why bytes are not what they claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Not a receipt: the decoder's words.
    Receipt(String),
    /// Not a transaction's identifiers: the decoder's words.
    Identifiers(String),
}

/// Decodes a receipt as N10a streams it (`VersionedLedgerTransactionReceipt`).
///
/// # Errors
/// Bytes that are not that type.
pub fn decode_receipt(bytes: &[u8]) -> Result<LedgerTransactionReceipt, DecodeError> {
    scrypto_decode::<VersionedLedgerTransactionReceipt>(bytes)
        .map(VersionedLedgerTransactionReceipt::fully_update_and_into_latest_version)
        .map_err(|e| DecodeError::Receipt(format!("{e:?}")))
}

/// Decodes identifiers as N10a streams them, older versions brought up to date.
///
/// # Errors
/// Bytes that are not that type.
pub fn decode_identifiers(bytes: &[u8]) -> Result<CommittedTransactionIdentifiers, DecodeError> {
    scrypto_decode::<VersionedCommittedTransactionIdentifiers>(bytes)
        .map(VersionedCommittedTransactionIdentifiers::fully_update_and_into_latest_version)
        .map_err(|e| DecodeError::Identifiers(format!("{e:?}")))
}

fn encode_hash<T: ScryptoEncode>(value: &T) -> Hash {
    // These types hold only plain data: their encoding cannot fail short of an SBOR depth
    // beyond what decoding accepted, which `scrypto_decode` already refused.
    hash(scrypto_encode(value).unwrap_or_default())
}

/// The hash of a receipt's `ConsensusReceipt`: what the signed `receipt_root` accumulates.
#[must_use]
pub fn consensus_receipt_hash(receipt: &LedgerTransactionReceipt) -> Hash {
    let partitions = receipt
        .state_changes
        .partition_level_changes
        .by_node_id
        .iter()
        .flat_map(|(node_id, parts)| {
            parts.iter().map(|(partition_num, action)| {
                encode_hash(&PartitionChange {
                    node_id: *node_id,
                    partition_num: *partition_num,
                    action: action.clone(),
                })
            })
        });
    let substates = receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .iter()
        .flat_map(|(node_id, parts)| {
            parts.iter().flat_map(move |(partition_num, keys)| {
                keys.iter().map(move |(substate_key, action)| {
                    encode_hash(&SubstateChange {
                        node_id: *node_id,
                        partition_num: *partition_num,
                        substate_key: substate_key.clone(),
                        action: action.clone(),
                    })
                })
            })
        });
    let changes: Vec<Hash> = partitions.chain(substates).collect();
    let events: Vec<Hash> = receipt.application_events.iter().map(encode_hash).collect();
    hash(
        scrypto_encode(&ConsensusReceipt {
            outcome: receipt.outcome.clone(),
            substate_change_root: merkle_root(&changes),
            event_root: merkle_root(&events),
        })
        .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests;
