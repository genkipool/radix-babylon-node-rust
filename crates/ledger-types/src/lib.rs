//! The on-ledger receipt and the committed transaction identifiers, mirrored from the node
//! (`babylon-node` `core-rust/state-manager/src/receipt.rs` and `types.rs` at `v1.4.0.0`) so they
//! decode and re-encode byte for byte, and the hashes consensus agrees on: the `ConsensusReceipt`
//! hash that the signed `receipt_root` accumulates.
//!
//! Only what the chain itself holds is here (outcome, state changes, application events). What
//! the node computes locally (fee summary, balance changes) is not on the ledger and is derived
//! by the ingester.
#![warn(missing_docs)]

use radix_common::crypto::{Hash, hash};
use radix_common::prelude::*;
use radix_engine_interface::types::EventTypeIdentifier;
use radix_transactions::model::LedgerTransactionHashesV1;
use radix_transactions::model::LedgerTransactionHashesV2;
use sbor::{define_single_versioned, define_versioned};

mod accumulator;
mod kind;
mod merkle;
mod proofs;
mod round;
mod signers;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod verify;

pub use accumulator::EpochAccumulator;
pub use kind::{TransactionKind, transaction_kind};
pub use merkle::merkle_root;
pub use proofs::{
    CheckedProof, ProofError, Validator, ValidatorSet, announced_set, check_proof, quorum,
};
pub use round::{RoundInfo, round_update};
pub use signers::signer_keys;
pub use verify::{StreamVerifier, Verified, VerifyError, is_epoch_change, transaction_hashes};

/// What a transaction did, as the ledger records it.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub enum LedgerTransactionOutcome {
    Success,
    Failure,
}

/// A partition-level change.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub enum PartitionChangeAction {
    Delete,
}

/// A substate-level change, with the substate's raw SBOR value before and after.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub enum SubstateChangeAction {
    Create { new: Vec<u8> },
    Update { new: Vec<u8>, previous: Vec<u8> },
    Delete { previous: Vec<u8> },
}

/// Items by node and partition (the node's `ByPartition`).
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
#[sbor(categorize_types = "T")]
pub struct ByPartition<T> {
    pub by_node_id: IndexMap<NodeId, IndexMap<PartitionNumber, T>>,
}

/// Items by node, partition and substate key (the node's `BySubstate`).
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
#[sbor(categorize_types = "T")]
pub struct BySubstate<T> {
    pub by_node_id: IndexMap<NodeId, IndexMap<PartitionNumber, IndexMap<SubstateKey, T>>>,
}

/// Every state change of a transaction.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct LedgerStateChanges {
    pub partition_level_changes: ByPartition<PartitionChangeAction>,
    pub substate_level_changes: BySubstate<SubstateChangeAction>,
}

/// An event an application emitted, with its SBOR payload.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct ApplicationEvent {
    pub type_id: EventTypeIdentifier,
    pub data: Vec<u8>,
}

/// The receipt as the ledger holds it.
#[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
pub struct LedgerTransactionReceiptV1 {
    pub outcome: LedgerTransactionOutcome,
    pub state_changes: LedgerStateChanges,
    pub application_events: Vec<ApplicationEvent>,
}

define_single_versioned! {
    #[derive(Debug, Clone, PartialEq, Eq, ScryptoSbor)]
    pub VersionedLedgerTransactionReceipt(LedgerTransactionReceiptVersions) => LedgerTransactionReceipt = LedgerTransactionReceiptV1
}

/// The ledger's three roots after a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Sbor)]
pub struct LedgerHashes {
    pub state_root: Hash,
    pub transaction_root: Hash,
    pub receipt_root: Hash,
}

#[derive(Debug, Clone, PartialEq, Eq, Sbor)]
pub struct CommittedTransactionIdentifiersV1 {
    pub transaction_hashes: LedgerTransactionHashesV1,
    pub resultant_ledger_hashes: LedgerHashes,
    pub proposer_timestamp_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Sbor)]
pub struct CommittedTransactionIdentifiersV2 {
    pub transaction_hashes: LedgerTransactionHashesV2,
    pub resultant_ledger_hashes: LedgerHashes,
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

define_versioned! {
    #[derive(Debug, Clone, PartialEq, Eq, Sbor)]
    pub VersionedCommittedTransactionIdentifiers(CommittedTransactionIdentifiersVersions) {
        previous_versions: [
            1 => CommittedTransactionIdentifiersV1: { updates_to: 2 },
        ],
        latest_version: {
            2 => CommittedTransactionIdentifiers = CommittedTransactionIdentifiersV2,
        },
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
    Receipt(String),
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
