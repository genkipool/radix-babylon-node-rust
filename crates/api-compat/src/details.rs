//! `/state/entity/details`: the parts of an item read from the index, as the Gateway's
//! `EntityStateQuerier.EntityDetails` writes them.
//!
//! - `explicit_metadata` (`MetadataMultiLookupQuery`): the asked keys holding a value at the
//!   version, each once, in the order asked; `total_count` the number found.
//! - `ancestor_identities`: an internal entity's parent, its owner (the nearest ancestor that is
//!   not a key-value store) and its global ancestor, as the Gateway's ledger extender dates them
//!   when it first sees the entity.
//! - the pre-allocated account and identity details (`PreAllocatedEntityDataProvider`): the
//!   owner rule its key's signature badge makes, `securify` assigned to it, and the metadata
//!   module's roles left to the owner.
//!
//! Access rules are written in the Core API's JSON, which the Gateway stores as it gets it.

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{
    ACCOUNT_PACKAGE, ED25519_SIGNATURE_RESOURCE, IDENTITY_PACKAGE, SECP256K1_SIGNATURE_RESOURCE,
};
use radix_common::data::scrypto::scrypto_encode;
use radix_common::prelude::{
    EntityType, NodeId, NonFungibleGlobalId, NonFungibleIdType, NonFungibleLocalId,
};

use radix_engine_interface::blueprints::resource::{
    AccessRule, BasicRequirement, CompositeRequirement, ResourceOrNonFungible,
};
use radixd_index_store::{Seeker, Store, Table};
use serde_json::{Value, json};

use crate::kv::entry_with;
use crate::metadata_value::metadata_item_value;
use crate::model::{EntityMetadataCollection, EntityMetadataItem};
use crate::nf_data::DataError;

/// The longest chain of owners followed; deeper means a cycle or corrupt data.
const MAX_DEPTH: usize = 64;

/// The asked metadata keys (each a name's SBOR, as the index keys them) holding a value at
/// `at`, each once, in the order asked.
///
/// # Errors
/// [`DataError`]: the store's, or a stored value that is not a metadata value.
pub fn explicit_metadata(
    store: &Store,
    enc: &AddressBech32Encoder,
    entity: &NodeId,
    keys: &[(String, Vec<u8>)],
    at: u64,
) -> Result<EntityMetadataCollection, DataError> {
    explicit_metadata_with(
        &mut store.seeker(Table::MetadataEntry),
        enc,
        entity,
        keys,
        at,
    )
}

/// [`explicit_metadata`] through a [`Seeker`] of [`Table::MetadataEntry`], for many entities
/// in one request.
///
/// # Errors
/// [`DataError`]: the store's, or a stored value that is not a metadata value.
pub fn explicit_metadata_with(
    seeker: &mut Seeker<'_>,
    enc: &AddressBech32Encoder,
    entity: &NodeId,
    keys: &[(String, Vec<u8>)],
    at: u64,
) -> Result<EntityMetadataCollection, DataError> {
    let mut items = Vec::new();
    for (name, key) in keys {
        let Some((written, Some(value), locked)) = entry_with(seeker, entity, key, at)? else {
            continue;
        };
        items.push(EntityMetadataItem {
            key: name.clone(),
            value: metadata_item_value(&value, enc).ok_or(DataError::Malformed)?,
            is_locked: locked,
            last_updated_at_state_version: written,
        });
    }
    Ok(EntityMetadataCollection {
        total_count: items.len() as u64,
        next_cursor: None,
        items,
    })
}

/// An internal entity's (parent, owner, global ancestor); `None` for a global entity or one
/// whose ancestry the index does not hold.
///
/// # Errors
/// [`DataError`]: the store's, or a malformed `parent` row.
pub fn ancestors(
    store: &Store,
    entity: &NodeId,
) -> Result<Option<(NodeId, NodeId, NodeId)>, DataError> {
    if entity.is_global() {
        return Ok(None);
    }
    let (mut parent, mut owner) = (None, None);
    let mut node = *entity;
    for _ in 0..MAX_DEPTH {
        let Some(row) = store.lookup(Table::Parent, node.as_bytes())? else {
            return Ok(None);
        };
        let up: [u8; 30] = row
            .get(..30)
            .and_then(|b| b.try_into().ok())
            .ok_or(DataError::Malformed)?;
        node = NodeId(up);
        parent.get_or_insert(node);
        if owner.is_none() && node.entity_type() != Some(EntityType::InternalKeyValueStore) {
            owner = Some(node);
        }
        if node.is_global() {
            return Ok(parent.zip(owner).map(|(p, o)| (p, o, node)));
        }
    }
    Err(DataError::Malformed)
}

fn address(enc: &AddressBech32Encoder, node: &NodeId) -> Option<String> {
    enc.encode(node.as_bytes()).ok()
}

/// The Core API's name of an id type (`NonFungibleIdType`).
#[must_use]
pub const fn core_id_type(kind: NonFungibleIdType) -> &'static str {
    match kind {
        NonFungibleIdType::String => "String",
        NonFungibleIdType::Integer => "Integer",
        NonFungibleIdType::Bytes => "Bytes",
        NonFungibleIdType::RUID => "RUID",
    }
}

/// The Core API's `NonFungibleLocalId`.
#[must_use]
pub fn local_id_json(id: &NonFungibleLocalId) -> Value {
    json!({
        "simple_rep": id.to_string(),
        "id_type": core_id_type(id.id_type()),
        "sbor_hex": hex::encode(scrypto_encode(id).unwrap_or_default()),
    })
}

fn requirement_json(enc: &AddressBech32Encoder, r: &ResourceOrNonFungible) -> Option<Value> {
    Some(match r {
        ResourceOrNonFungible::Resource(resource) => json!({
            "type": "Resource",
            "resource": address(enc, resource.as_node_id())?,
        }),
        ResourceOrNonFungible::NonFungible(id) => json!({
            "type": "NonFungible",
            "non_fungible": {
                "resource_address": address(enc, id.resource_address().as_node_id())?,
                "local_id": local_id_json(id.local_id()),
            },
        }),
    })
}

fn list_json(enc: &AddressBech32Encoder, list: &[ResourceOrNonFungible]) -> Option<Vec<Value>> {
    list.iter().map(|r| requirement_json(enc, r)).collect()
}

fn basic_json(enc: &AddressBech32Encoder, rule: &BasicRequirement) -> Option<Value> {
    Some(match rule {
        BasicRequirement::Require(r) => json!({
            "type": "Require",
            "requirement": requirement_json(enc, r)?,
        }),
        BasicRequirement::AmountOf(amount, resource) => json!({
            "type": "AmountOf",
            "amount": amount.to_string(),
            "resource": address(enc, resource.as_node_id())?,
        }),
        BasicRequirement::CountOf(count, list) => json!({
            "type": "CountOf",
            "count": count,
            "list": list_json(enc, list)?,
        }),
        BasicRequirement::AllOf(list) => json!({"type": "AllOf", "list": list_json(enc, list)?}),
        BasicRequirement::AnyOf(list) => json!({"type": "AnyOf", "list": list_json(enc, list)?}),
    })
}

fn composite_json(enc: &AddressBech32Encoder, rule: &CompositeRequirement) -> Option<Value> {
    let all = |rules: &[CompositeRequirement]| -> Option<Vec<Value>> {
        rules.iter().map(|r| composite_json(enc, r)).collect()
    };
    Some(match rule {
        CompositeRequirement::BasicRequirement(basic) => json!({
            "type": "ProofRule",
            "proof_rule": basic_json(enc, basic)?,
        }),
        CompositeRequirement::AnyOf(rules) => json!({"type": "AnyOf", "access_rules": all(rules)?}),
        CompositeRequirement::AllOf(rules) => json!({"type": "AllOf", "access_rules": all(rules)?}),
    })
}

/// The Core API's `AccessRule`; `None` if an address does not encode.
#[must_use]
pub fn access_rule_json(enc: &AddressBech32Encoder, rule: &AccessRule) -> Option<Value> {
    Some(match rule {
        AccessRule::AllowAll => json!({"type": "AllowAll"}),
        AccessRule::DenyAll => json!({"type": "DenyAll"}),
        AccessRule::Protected(node) => json!({
            "type": "Protected",
            "access_rule": composite_json(enc, node)?,
        }),
    })
}

/// A role key (`RoleKey`) of a module: `Main`, `Metadata`, `Royalty` or `RoleAssignment`.
#[must_use]
pub fn role_key_json(name: &str, module: &str) -> Value {
    json!({"name": name, "module": module})
}

/// The metadata module's roles, each left to the owner, with its updater
/// (`RoleAssignmentsKeyProvider.MetadataModulesKeys`).
#[must_use]
pub fn metadata_module_owner_entries() -> Vec<Value> {
    module_owner_entries("Metadata", &["metadata_locker", "metadata_setter"])
}

/// The royalty module's roles, each left to the owner, with its updater.
#[must_use]
pub fn royalty_module_owner_entries() -> Vec<Value> {
    module_owner_entries(
        "Royalty",
        &["royalty_setter", "royalty_locker", "royalty_claimer"],
    )
}

fn module_owner_entries(module: &str, keys: &[&str]) -> Vec<Value> {
    keys.iter()
        .flat_map(|key| {
            let updater = format!("{key}_updater");
            [key.to_string(), updater.clone()].map(|name| {
                json!({
                    "role_key": role_key_json(&name, module),
                    "assignment": {"resolution": "Owner"},
                    "updater_roles": [role_key_json(&updater, module)],
                })
            })
        })
        .collect()
}

/// The details the Gateway makes up for a pre-allocated account or identity that never touched
/// the ledger; `None` for another entity.
#[must_use]
pub fn pre_allocated_details(entity: &NodeId, enc: &AddressBech32Encoder) -> Option<Value> {
    let hash = entity.as_bytes().get(1..)?.to_vec();
    let (badge, account) = match entity.entity_type()? {
        EntityType::GlobalPreallocatedSecp256k1Account => (SECP256K1_SIGNATURE_RESOURCE, true),
        EntityType::GlobalPreallocatedEd25519Account => (ED25519_SIGNATURE_RESOURCE, true),
        EntityType::GlobalPreallocatedSecp256k1Identity => (SECP256K1_SIGNATURE_RESOURCE, false),
        EntityType::GlobalPreallocatedEd25519Identity => (ED25519_SIGNATURE_RESOURCE, false),
        _ => return None,
    };
    let id = NonFungibleGlobalId::new(badge, NonFungibleLocalId::bytes(hash).ok()?);
    let rule = access_rule_json(
        enc,
        &AccessRule::Protected(CompositeRequirement::BasicRequirement(
            BasicRequirement::Require(ResourceOrNonFungible::NonFungible(id)),
        )),
    )?;
    let mut entries = vec![json!({
        "role_key": role_key_json("securify", "Main"),
        "assignment": {"resolution": "Explicit", "explicit_rule": rule.clone()},
        "updater_roles": [role_key_json("_self_", "Main")],
    })];
    entries.extend(metadata_module_owner_entries());
    let package = if account {
        ACCOUNT_PACKAGE
    } else {
        IDENTITY_PACKAGE
    };
    let mut details = json!({
        "type": "Component",
        "package_address": address(enc, package.as_node_id())?,
        "blueprint_name": if account { "Account" } else { "Identity" },
        "blueprint_version": "1.0.0",
        "role_assignments": {
            "owner": {"rule": rule, "updater": "Object"},
            "entries": entries,
        },
    });
    if account {
        details["state"] = json!({"default_deposit_rule": "Accept"});
    }
    Some(details)
}

#[cfg(test)]
#[path = "details_tests.rs"]
mod tests;
