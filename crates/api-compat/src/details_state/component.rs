//! A component's details: its blueprint, its state, its royalty config and royalty vault.

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{
    ACCESS_CONTROLLER_PACKAGE, ACCOUNT_PACKAGE, CONSENSUS_MANAGER_PACKAGE, IDENTITY_PACKAGE,
    LOCKER_PACKAGE, METADATA_MODULE_PACKAGE, PACKAGE_PACKAGE, POOL_PACKAGE, RESOURCE_PACKAGE,
    ROLE_ASSIGNMENT_MODULE_PACKAGE, ROYALTY_MODULE_PACKAGE, TRANSACTION_PROCESSOR_PACKAGE,
    TRANSACTION_TRACKER_PACKAGE,
};
use radix_common::crypto::hash;
use radix_common::data::scrypto::scrypto_decode;
use radix_common::prelude::NodeId;
use radix_common::types::RoyaltyAmount;
use radix_engine_interface::api::AttachedModuleId;
use radix_engine_interface::types::{ObjectInfo, ObjectType};
use radixd_index_store::View;
use serde_json::{Value, json};

use super::DetailsOptIns;
use super::state_json::{native_state, scrypto_state};
use super::vaults::royalty_balance;
use crate::address::encode;
use crate::nf_data::DataError;
use crate::substates::{dated_map_at, entry, substate_at};
use radixd_ingest::{MAIN_FIELDS_PARTITION, ROYALTY_CONFIG_PARTITION};

/// The packages whose blueprints are native: their components' state is not Scrypto SBOR.
const NATIVE_PACKAGES: [radix_common::types::PackageAddress; 13] = [
    PACKAGE_PACKAGE,
    RESOURCE_PACKAGE,
    ACCOUNT_PACKAGE,
    IDENTITY_PACKAGE,
    CONSENSUS_MANAGER_PACKAGE,
    ACCESS_CONTROLLER_PACKAGE,
    POOL_PACKAGE,
    TRANSACTION_PROCESSOR_PACKAGE,
    METADATA_MODULE_PACKAGE,
    ROYALTY_MODULE_PACKAGE,
    ROLE_ASSIGNMENT_MODULE_PACKAGE,
    TRANSACTION_TRACKER_PACKAGE,
    LOCKER_PACKAGE,
];

pub(super) fn component_details(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    node: &NodeId,
    info: &ObjectInfo,
    at: u64,
    opt_ins: DetailsOptIns,
) -> Result<Value, DataError> {
    let blueprint = &info.blueprint_info;
    let package = blueprint.blueprint_id.package_address;
    let name = blueprint.blueprint_id.blueprint_name.as_str();
    let version = blueprint.blueprint_version;
    let mut details = json!({
        "type": "Component",
        "package_address": encode(enc, package.as_node_id())?,
        "blueprint_name": name,
        "blueprint_version": format!("{}.{}.{}", version.major, version.minor, version.patch),
    });
    let state = substate_at(store, node, MAIN_FIELDS_PARTITION, &[0], at)?;
    let state = match state {
        None => None,
        Some(row) if NATIVE_PACKAGES.contains(&package) => native_state(enc, package, name, &row)?,
        Some(row) => scrypto_state(store, enc, node, info, &row, at)?,
    };
    if let Some(state) = state {
        details["state"] = state;
    }
    let royalty_module = matches!(&info.object_type, ObjectType::Global { modules }
        if modules.contains_key(&AttachedModuleId::Royalty));
    if opt_ins.royalty_vault_balance && royalty_module {
        royalty_balance(store, node, at, &mut details)?;
    }
    if opt_ins.royalty_config {
        let mut rules = Vec::new();
        // The Gateway puts each rule first as a receipt writes it, so the latest written lead;
        // one receipt writes a node's entries by the hash of each key (which leads its sort
        // key): within a version, by that hash, descending.
        let mut config = dated_map_at(store, node, ROYALTY_CONFIG_PARTITION, at)?;
        config.sort_by_cached_key(|(key, written, _)| std::cmp::Reverse((*written, hash(key).0)));
        for (key, _, value) in config {
            let method: String = scrypto_decode(&key).map_err(|_| DataError::Malformed)?;
            let Some(amount) = entry::<RoyaltyAmount>(&value) else {
                continue;
            };
            let mut rule = json!({"method_name": method});
            match amount {
                RoyaltyAmount::Free => {}
                RoyaltyAmount::Xrd(a) => {
                    rule["royalty_amount"] = json!({"amount": a.to_string(), "unit": "XRD"});
                }
                RoyaltyAmount::Usd(a) => {
                    rule["royalty_amount"] = json!({"amount": a.to_string(), "unit": "USD"});
                }
            }
            rules.push(rule);
        }
        details["royalty_config"] = if rules.is_empty() {
            json!({"is_enabled": false})
        } else {
            json!({"is_enabled": true, "method_rules": rules})
        };
    }
    Ok(details)
}
