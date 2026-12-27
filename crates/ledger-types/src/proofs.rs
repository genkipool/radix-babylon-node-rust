//! Ledger proofs as the Core API's `/stream/proofs` serves them, checked as the node checks a
//! sync response (`RemoteSyncResponseSignaturesVerifier` and `...ValidatorSetVerifier`): every
//! signature must be a valid secp256k1 signature over the vote hash (`ConsensusHasher`), and the
//! signers that belong to the epoch's validator set must hold at least `n - (n - 1) / 3` of its
//! power. The validator set is the one the previous epoch's proof announced.

use std::str::FromStr as _;

use radix_common::crypto::{
    Hash, Secp256k1PublicKey, Secp256k1Signature, blake2b_256_hash, verify_secp256k1,
};
use radix_common::math::Decimal;
use serde::Deserialize;

use crate::LedgerHashes;

#[derive(Debug, Deserialize)]
struct WireHashes {
    state_tree_hash: String,
    transaction_tree_hash: String,
    receipt_tree_hash: String,
}

#[derive(Debug, Deserialize)]
struct WireValidator {
    address: String,
    key: WireKey,
    stake: String,
}

#[derive(Debug, Deserialize)]
struct WireKey {
    key_hex: String,
}

#[derive(Debug, Deserialize)]
struct WireNextEpoch {
    epoch: u64,
    validators: Vec<WireValidator>,
}

#[derive(Debug, Deserialize)]
struct WireHeader {
    epoch: u64,
    round: u64,
    state_version: u64,
    hashes: WireHashes,
    consensus_parent_round_timestamp_ms: i64,
    proposer_timestamp_ms: i64,
    #[serde(default)]
    next_epoch: Option<WireNextEpoch>,
    #[serde(default)]
    next_protocol_version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireSignature {
    validator_key: WireKey,
    validator_address: String,
    timestamp_ms: i64,
    signature: WireSignatureBytes,
}

#[derive(Debug, Deserialize)]
struct WireSignatureBytes {
    signature_hex: String,
}

#[derive(Debug, Deserialize)]
struct WireOrigin {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    opaque_hash: Option<String>,
    #[serde(default)]
    timestamped_signatures: Vec<WireSignature>,
}

#[derive(Debug, Deserialize)]
struct WireProof {
    ledger_header: WireHeader,
    origin: WireOrigin,
}

/// One validator of an epoch: its key, its address and its voting power (stake in attos).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validator {
    /// Its consensus key: a compressed secp256k1 public key.
    pub key: [u8; 33],
    /// Its `validator_…` address.
    pub address: String,
    /// Its voting power: its stake, in attos of XRD.
    pub power: u128,
}

/// The set that signs an epoch's proofs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatorSet {
    /// The epoch whose proofs the set signs.
    pub epoch: u64,
    /// Its members.
    pub validators: Vec<Validator>,
}

/// A proof whose signatures reached the quorum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedProof {
    /// The epoch the proof belongs to.
    pub epoch: u64,
    /// The state version it proves.
    pub state_version: u64,
    /// The ledger's roots at that version.
    pub hashes: LedgerHashes,
    /// The set that signs the next epoch, when this proof ends its epoch.
    pub next: Option<ValidatorSet>,
}

/// Why a proof is not believed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProofError {
    /// A field that is missing or does not read, and which.
    Malformed(String),
    /// Not a consensus proof (genesis or a protocol update): signed by no one here.
    NotSigned,
    /// Signed for another epoch than the set given.
    WrongEpoch {
        /// The epoch of the set given.
        set: u64,
        /// The epoch the proof says.
        proof: u64,
    },
    /// A signature that does not verify.
    BadSignature {
        /// Address of the validator whose signature it claims to be.
        validator: String,
    },
    /// The set's members that signed hold less than the quorum.
    NoQuorum {
        /// Voting power of those that signed.
        signed: u128,
        /// The quorum: see [`quorum`].
        needed: u128,
    },
}

fn hex_hash(text: &str) -> Result<Hash, ProofError> {
    Hash::from_str(text).map_err(|e| ProofError::Malformed(format!("{e:?}")))
}

fn key_of(text: &str) -> Result<[u8; 33], ProofError> {
    let bytes = hex::decode(text).map_err(|e| ProofError::Malformed(e.to_string()))?;
    bytes
        .try_into()
        .map_err(|_| ProofError::Malformed("key length".into()))
}

fn power_of(stake: &str) -> Result<u128, ProofError> {
    let d = Decimal::from_str(stake).map_err(|e| ProofError::Malformed(format!("{e:?}")))?;
    u128::try_from(d.attos()).map_err(|_| ProofError::Malformed(format!("stake {stake}")))
}

fn set_of(next: &WireNextEpoch) -> Result<ValidatorSet, ProofError> {
    let validators = next
        .validators
        .iter()
        .map(|v| {
            Ok(Validator {
                key: key_of(&v.key.key_hex)?,
                address: v.address.clone(),
                power: power_of(&v.stake)?,
            })
        })
        .collect::<Result<_, ProofError>>()?;
    Ok(ValidatorSet {
        epoch: next.epoch,
        validators,
    })
}

/// The vote hash a validator signs (`ConsensusHasher.toHash` with a committed header).
fn vote_hash(
    h: &WireHeader,
    opaque: &Hash,
    hashes: &LedgerHashes,
    next: Option<&ValidatorSet>,
    timestamp_ms: i64,
) -> Hash {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(&0_i32.to_be_bytes());
    out.extend_from_slice(&opaque.0);
    out.extend_from_slice(&h.state_version.to_be_bytes());
    out.extend_from_slice(&hashes.transaction_root.0);
    out.extend_from_slice(&hashes.receipt_root.0);
    out.extend_from_slice(&hashes.state_root.0);
    out.extend_from_slice(&h.epoch.to_be_bytes());
    out.extend_from_slice(&h.round.to_be_bytes());
    out.extend_from_slice(&h.consensus_parent_round_timestamp_ms.to_be_bytes());
    out.extend_from_slice(&h.proposer_timestamp_ms.to_be_bytes());
    match next {
        Some(set) => {
            out.push(1);
            out.extend_from_slice(
                &u32::try_from(set.validators.len())
                    .unwrap_or(u32::MAX)
                    .to_be_bytes(),
            );
            out.extend_from_slice(&set.epoch.to_be_bytes());
            for v in &set.validators {
                out.extend_from_slice(&v.key);
                // UInt192, big-endian: eight zero bytes, then the 128-bit power.
                out.extend_from_slice(&[0; 8]);
                out.extend_from_slice(&v.power.to_be_bytes());
            }
        }
        None => out.push(0),
    }
    if let Some(version) = &h.next_protocol_version {
        out.extend_from_slice(version.as_bytes());
    }
    out.extend_from_slice(&timestamp_ms.to_be_bytes());
    blake2b_256_hash(out)
}

/// The power that must sign: `n - (n - 1) / 3`, as the node's `ValidationState`.
#[must_use]
pub const fn quorum(total: u128) -> u128 {
    if total == 0 {
        0
    } else {
        total.saturating_sub(total.saturating_sub(1) / 3)
    }
}

/// Checks one proof (JSON, as in `/stream/proofs`' `page`) against the epoch's validator set.
///
/// # Errors
/// Any of [`ProofError`].
pub fn check_proof(
    json: &serde_json::Value,
    set: &ValidatorSet,
) -> Result<CheckedProof, ProofError> {
    let proof: WireProof =
        serde_json::from_value(json.clone()).map_err(|e| ProofError::Malformed(e.to_string()))?;
    let h = &proof.ledger_header;
    if proof.origin.kind != "Consensus" {
        return Err(ProofError::NotSigned);
    }
    if h.epoch != set.epoch {
        return Err(ProofError::WrongEpoch {
            set: set.epoch,
            proof: h.epoch,
        });
    }
    let hashes = LedgerHashes {
        state_root: hex_hash(&h.hashes.state_tree_hash)?,
        transaction_root: hex_hash(&h.hashes.transaction_tree_hash)?,
        receipt_root: hex_hash(&h.hashes.receipt_tree_hash)?,
    };
    let opaque = hex_hash(proof.origin.opaque_hash.as_deref().unwrap_or_default())?;
    let next = h.next_epoch.as_ref().map(set_of).transpose()?;
    let total = set
        .validators
        .iter()
        .try_fold(0_u128, |sum, v| sum.checked_add(v.power));
    let total = total.ok_or_else(|| ProofError::Malformed("total power".into()))?;
    let mut signed = 0_u128;
    let mut counted: Vec<[u8; 33]> = Vec::new();
    for s in &proof.origin.timestamped_signatures {
        let key = key_of(&s.validator_key.key_hex)?;
        let sig: [u8; 65] = hex::decode(&s.signature.signature_hex)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| ProofError::Malformed("signature".into()))?;
        let message = vote_hash(h, &opaque, &hashes, next.as_ref(), s.timestamp_ms);
        if !verify_secp256k1(&message, &Secp256k1PublicKey(key), &Secp256k1Signature(sig)) {
            return Err(ProofError::BadSignature {
                validator: s.validator_address.clone(),
            });
        }
        let member = set
            .validators
            .iter()
            .find(|v| v.key == key && v.address == s.validator_address);
        if let Some(v) = member.filter(|_| !counted.contains(&key)) {
            counted.push(key);
            signed = signed.saturating_add(v.power);
        }
    }
    let needed = quorum(total);
    if signed < needed {
        return Err(ProofError::NoQuorum { signed, needed });
    }
    Ok(CheckedProof {
        epoch: h.epoch,
        state_version: h.state_version,
        hashes,
        next,
    })
}

/// The validator set a proof announces for the next epoch, read without checking signatures
/// (the first, trusted anchor; every later one comes from a checked proof).
///
/// # Errors
/// A proof that does not end an epoch, or is malformed.
pub fn announced_set(json: &serde_json::Value) -> Result<ValidatorSet, ProofError> {
    let proof: WireProof =
        serde_json::from_value(json.clone()).map_err(|e| ProofError::Malformed(e.to_string()))?;
    proof
        .ledger_header
        .next_epoch
        .as_ref()
        .map(set_of)
        .transpose()?
        .ok_or(ProofError::NotSigned)
}
