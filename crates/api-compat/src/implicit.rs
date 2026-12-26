//! `/extensions/implicit-requirements/lookup` from the index, as the Gateway's
//! `ImplicitRequirementsQuerier` answers it: what the badges the engine gives by itself stand for.
//! It tells no ledger state and takes none: the answer is always the index's top.
//!
//! Known difference: the Gateway only knows a badge by its hash alone, and nothing for the same id
//! as every other route writes it, in brackets; both are read here (see docs/OFFICIAL-ISSUES.md).

use radix_common::prelude::{
    AddressBech32Encoder, ED25519_SIGNATURE_RESOURCE, GLOBAL_CALLER_RESOURCE, NodeId,
    PACKAGE_OF_DIRECT_CALLER_RESOURCE, SECP256K1_SIGNATURE_RESOURCE, SYSTEM_EXECUTION_RESOURCE,
};
use radixd_index_store::{Rows, StandsFor, Table, View, decode_implicit_badge, implicit_badge_key};
use serde::Serialize;

use crate::nf_data::DataError;

/// `ResolvedImplicitRequirement`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub(crate) enum Resolved {
    ProtocolExecution,
    ValidatorExecution,
    Ed25519PublicKey(Signer),
    Secp256k1PublicKey(Signer),
    GlobalCallerEntity {
        first_seen_state_version: u64,
        entity_address: String,
    },
    GlobalCallerBlueprint {
        first_seen_state_version: u64,
        package_address: String,
        blueprint_name: String,
    },
    PackageOfDirectCaller {
        first_seen_state_version: u64,
        package_address: String,
    },
}

/// A signer's key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Signer {
    first_seen_state_version: u64,
    public_key_bytes_hex: String,
}

/// The hash an id names, lower case alone, as the Gateway compares it: by itself, or in brackets.
fn asked_hash(id: &str) -> Option<Vec<u8>> {
    let bare = id.strip_prefix('[').and_then(|id| id.strip_suffix(']'));
    let bare = bare.unwrap_or(id);
    let lower = !bare.bytes().any(|b| b.is_ascii_uppercase());
    lower.then(|| hex::decode(bare).ok()).flatten()
}

/// What the badge `id` of `resource` (one of the engine's five) stands for; `None` when nothing on
/// the ledger made it known.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn resolved(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    resource: &NodeId,
    id: Option<&str>,
) -> Result<Option<Resolved>, DataError> {
    let Some(id) = id else {
        return Ok(None);
    };
    if resource == SYSTEM_EXECUTION_RESOURCE.as_node_id() {
        return Ok(match id {
            "#0#" => Some(Resolved::ProtocolExecution),
            "#1#" => Some(Resolved::ValidatorExecution),
            _ => None,
        });
    }
    let Some(hash) = asked_hash(id) else {
        return Ok(None);
    };
    let key = implicit_badge_key(resource.as_bytes(), &hash);
    let Some(row) = store.lookup(Table::ImplicitBadge, &key)? else {
        return Ok(None);
    };
    let (first_seen_state_version, stands_for) =
        decode_implicit_badge(&row).ok_or(DataError::Malformed)?;
    let address = |bytes: &[u8]| enc.encode(bytes).map_err(|_| DataError::Malformed);
    let is = |known: &radix_common::prelude::ResourceAddress| resource == known.as_node_id();
    let signer = |key: &[u8]| Signer {
        first_seen_state_version,
        public_key_bytes_hex: hex::encode(key),
    };
    Ok(Some(match stands_for {
        StandsFor::Whole(key) if is(&ED25519_SIGNATURE_RESOURCE) => {
            Resolved::Ed25519PublicKey(signer(key))
        }
        StandsFor::Whole(key) if is(&SECP256K1_SIGNATURE_RESOURCE) => {
            Resolved::Secp256k1PublicKey(signer(key))
        }
        StandsFor::Whole(entity) if is(&GLOBAL_CALLER_RESOURCE) => Resolved::GlobalCallerEntity {
            first_seen_state_version,
            entity_address: address(entity)?,
        },
        StandsFor::Whole(package) if is(&PACKAGE_OF_DIRECT_CALLER_RESOURCE) => {
            Resolved::PackageOfDirectCaller {
                first_seen_state_version,
                package_address: address(package)?,
            }
        }
        StandsFor::Blueprint(package, name) if is(&GLOBAL_CALLER_RESOURCE) => {
            Resolved::GlobalCallerBlueprint {
                first_seen_state_version,
                package_address: address(&package)?,
                blueprint_name: name.to_owned(),
            }
        }
        _ => return Err(DataError::Malformed),
    }))
}
