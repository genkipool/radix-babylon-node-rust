//! An entity's and its modules' role assignments, as `RoleAssignmentsMapper` writes them.

use std::collections::HashMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::{scrypto_decode, scrypto_encode};
use radix_common::prelude::NodeId;
use radix_engine_interface::api::{AttachedModuleId, ModuleId};
use radix_engine_interface::blueprints::package::{
    AuthConfig, BlueprintVersionKey, MethodAuthTemplate, RoleSpecification,
};
use radix_engine_interface::blueprints::resource::{AccessRule, ModuleRoleKey, OwnerRoleEntry};
use radix_engine_interface::types::{ObjectInfo, ObjectType};
use radixd_index_store::View;
use serde_json::{Value, json};

use crate::details::{
    access_rule_json, metadata_module_owner_entries, role_key_json, royalty_module_owner_entries,
};
use crate::nf_data::DataError;
use crate::substates::{entry, field, map_at, substate_at};
use radixd_ingest::{OWNER_ROLE_PARTITION, PACKAGE_AUTH_TEMPLATE_PARTITION, ROLE_RULES_PARTITION};

fn module_name(module: ModuleId) -> &'static str {
    match module {
        ModuleId::Main => "Main",
        ModuleId::Metadata => "Metadata",
        ModuleId::Royalty => "Royalty",
        ModuleId::RoleAssignment => "RoleAssignment",
    }
}

/// The Gateway's `role_assignments`; `None` when the entity has no owner role then.
///
/// # Errors
/// [`DataError`].
pub(crate) fn role_assignments(
    store: &View<'_>,
    enc: &AddressBech32Encoder,
    node: &NodeId,
    info: &ObjectInfo,
    at: u64,
) -> Result<Option<Value>, DataError> {
    let Some(owner) = substate_at(store, node, OWNER_ROLE_PARTITION, &[0], at)? else {
        return Ok(None);
    };
    let owner: OwnerRoleEntry = field(&owner).ok_or(DataError::Malformed)?;
    let updater = format!("{:?}", owner.updater);
    let owner = json!({
        "rule": access_rule_json(enc, &owner.rule).ok_or(DataError::Malformed)?,
        "updater": updater,
    });
    let mut explicit: HashMap<(String, &'static str), AccessRule> = HashMap::new();
    for (key, value) in map_at(store, node, ROLE_RULES_PARTITION, at)? {
        let key: ModuleRoleKey = scrypto_decode(&key).map_err(|_| DataError::Malformed)?;
        if let Some(rule) = entry::<AccessRule>(&value) {
            explicit.insert((key.key.key, module_name(key.module)), rule);
        }
    }
    let blueprint = &info.blueprint_info;
    let template_key = scrypto_encode(&BlueprintVersionKey {
        blueprint: blueprint.blueprint_id.blueprint_name.clone(),
        version: blueprint.blueprint_version,
    })
    .map_err(|_| DataError::Malformed)?;
    let package = blueprint.blueprint_id.package_address.into_node_id();
    let mut entries = Vec::new();
    if let Some(template) = substate_at(
        store,
        &package,
        PACKAGE_AUTH_TEMPLATE_PARTITION,
        &template_key,
        at,
    )? {
        let config: AuthConfig = entry(&template).ok_or(DataError::Malformed)?;
        if let MethodAuthTemplate::StaticRoleDefinition(definition) = config.method_auth
            && let RoleSpecification::Normal(roles) = definition.roles
        {
            // The Gateway keeps the template in a Postgres `jsonb`, which orders an object's
            // keys by length, then bytewise: the roles come back in that order.
            let mut roles: Vec<_> = roles.into_iter().collect();
            roles.sort_by(|(a, _), (b, _)| {
                (a.key.len(), a.key.as_bytes()).cmp(&(b.key.len(), b.key.as_bytes()))
            });
            for (role, updaters) in roles {
                entries.push(json!({
                    "role_key": role_key_json(&role.key, "Main"),
                    "updater_roles": updaters
                        .list
                        .iter()
                        .map(|u| role_key_json(&u.key, "Main"))
                        .collect::<Vec<_>>(),
                }));
            }
        }
    }
    if let ObjectType::Global { modules } = &info.object_type {
        if modules.contains_key(&AttachedModuleId::Metadata) {
            entries.extend(metadata_module_owner_entries());
        }
        if modules.contains_key(&AttachedModuleId::Royalty) {
            entries.extend(royalty_module_owner_entries());
        }
    }
    for entry in &mut entries {
        let name = entry["role_key"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let module = match entry["role_key"]["module"].as_str() {
            Some("Metadata") => "Metadata",
            Some("Royalty") => "Royalty",
            _ => "Main",
        };
        entry["assignment"] = match explicit.get(&(name, module)) {
            Some(rule) => json!({
                "resolution": "Explicit",
                "explicit_rule": access_rule_json(enc, rule).ok_or(DataError::Malformed)?,
            }),
            None => json!({"resolution": "Owner"}),
        };
    }
    Ok(Some(json!({"owner": owner, "entries": entries})))
}
