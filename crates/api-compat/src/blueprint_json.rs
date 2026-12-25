//! A package's blueprint substates as the Core API maps them, the JSON the Gateway keeps and
//! serves raw in `/state/package/page/blueprints`: ported from babylon-node `v1.4.0.0`
//! `core-api-server/src/core_api/conversions/substates/package.rs` (`to_api_blueprint_definition`,
//! `to_api_auth_config` and the functions they call), with the field names and tags of its
//! generated models. The Gateway stores them through its C# Core API models, which write every
//! field, null ones too (`EmitDefaultValue = true`); so does this.

use radix_blueprint_schema_init::{
    BlueprintCollectionSchema, BlueprintHook, BlueprintKeyValueSchema, Condition, FieldSchema,
    FieldTransience, GenericBound, Receiver, ReceiverInfo, RefTypes,
};
use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{
    AuthConfig, BlueprintDefinition, BlueprintInterface, BlueprintPayloadDef, BlueprintType,
    FunctionAuth, FunctionSchema, IndexedStateSchema, MethodAuthTemplate, PackageExport,
    PartitionDescription, RoleSpecification, StaticRoleDefinition,
};
use radix_engine_interface::blueprints::resource::MethodAccessibility;
use radix_engine_interface::prelude::PackageRoyaltyConfig;
use serde_json::{Map, Value, json};

use crate::details::access_rule_json;

/// The Core API's `BlueprintDefinition`; `None` when an SBOR encoding fails (it cannot).
#[must_use]
pub(crate) fn definition_json(definition: &BlueprintDefinition) -> Option<Value> {
    let BlueprintDefinition {
        interface,
        function_exports,
        hook_exports,
    } = definition;
    let hooks: Vec<Value> = hook_exports
        .iter()
        .map(|(hook, export)| {
            let hook = match hook {
                BlueprintHook::OnVirtualize => "OnVirtualize",
                BlueprintHook::OnMove => "OnMove",
                BlueprintHook::OnDrop => "OnDrop",
            };
            json!({"object_hook": hook, "export": export_json(export)})
        })
        .collect();
    Some(json!({
        "interface": interface_json(interface)?,
        "function_exports": function_exports
            .iter()
            .map(|(name, export)| (name.clone(), export_json(export)))
            .collect::<Map<_, _>>(),
        "hook_exports": hooks,
    }))
}

fn export_json(export: &PackageExport) -> Value {
    json!({
        "code_hash": hex::encode(export.code_hash.0),
        "export_name": export.export_name,
    })
}

fn interface_json(interface: &BlueprintInterface) -> Option<Value> {
    let BlueprintInterface {
        blueprint_type,
        is_transient,
        generics,
        feature_set,
        state,
        functions,
        events,
        types,
    } = interface;
    let outer = match blueprint_type {
        BlueprintType::Outer => None,
        BlueprintType::Inner { outer_blueprint } => Some(outer_blueprint.clone()),
    };
    let generics: Vec<Value> = generics
        .iter()
        .map(|GenericBound::Any| json!({"constraints": "Any"}))
        .collect();
    let mut function_map = Map::new();
    for (name, schema) in functions {
        function_map.insert(name.clone(), function_json(schema)?);
    }
    let mut event_map = Map::new();
    for (name, payload) in events {
        event_map.insert(name.clone(), payload_json(payload)?);
    }
    let mut type_map = Map::new();
    for (name, id) in types {
        type_map.insert(name.clone(), scoped_type_id_json(id)?);
    }
    Some(json!({
        "outer_blueprint": outer,
        "is_transient": is_transient,
        "generic_type_parameters": generics,
        "features": feature_set.iter().collect::<Vec<_>>(),
        "state": state_json(state)?,
        "functions": function_map,
        "events": event_map,
        "types": type_map,
    }))
}

fn state_json(state: &IndexedStateSchema) -> Option<Value> {
    let IndexedStateSchema {
        fields,
        collections,
        num_logical_partitions,
    } = state;
    let fields = match fields {
        Some((partition, schemas)) => {
            let schemas: Option<Vec<Value>> = schemas.iter().map(field_json).collect();
            json!({
                "partition_description": partition_json(partition),
                "fields": schemas?,
            })
        }
        None => Value::Null,
    };
    let collections: Option<Vec<Value>> = collections
        .iter()
        .map(|(partition, schema)| {
            Some(json!({
                "partition_description": partition_json(partition),
                "collection_schema": collection_json(schema)?,
            }))
        })
        .collect();
    Some(json!({
        "fields": fields,
        "collections": collections?,
        "num_partitions": num_logical_partitions,
    }))
}

fn partition_json(partition: &PartitionDescription) -> Value {
    let (kind, value) = match partition {
        PartitionDescription::Logical(offset) => ("Logical", offset.0),
        PartitionDescription::Physical(number) => ("Physical", number.0),
    };
    json!({"type": kind, "value": value})
}

fn field_json(schema: &FieldSchema<BlueprintPayloadDef>) -> Option<Value> {
    let FieldSchema {
        field,
        condition,
        transience,
    } = schema;
    let condition = match condition {
        Condition::Always => json!({"type": "Always"}),
        Condition::IfFeature(feature) => json!({"type": "IfOwnFeature", "feature_name": feature}),
        Condition::IfOuterFeature(feature) => {
            json!({"type": "IfOuterObjectFeature", "feature_name": feature})
        }
    };
    let default = match transience {
        FieldTransience::NotTransient => None,
        FieldTransience::TransientStatic { default_value } => Some(hex::encode(default_value)),
    };
    Some(json!({
        "field_type_ref": payload_json(field)?,
        "condition": condition,
        "transient_default_value_hex": default,
    }))
}

fn collection_json(schema: &BlueprintCollectionSchema<BlueprintPayloadDef>) -> Option<Value> {
    let (
        kind,
        BlueprintKeyValueSchema {
            key,
            value,
            allow_ownership,
        },
    ) = match schema {
        BlueprintCollectionSchema::KeyValueStore(s) => ("KeyValue", s),
        BlueprintCollectionSchema::Index(s) => ("Index", s),
        BlueprintCollectionSchema::SortedIndex(s) => ("SortedIndex", s),
    };
    Some(json!({
        "type": kind,
        "key_type_ref": payload_json(key)?,
        "value_type_ref": payload_json(value)?,
        "allow_ownership": allow_ownership,
    }))
}

fn function_json(schema: &FunctionSchema) -> Option<Value> {
    let FunctionSchema {
        receiver,
        input,
        output,
    } = schema;
    Some(json!({
        "receiver_info": receiver.as_ref().map(receiver_json),
        "input": payload_json(input)?,
        "output": payload_json(output)?,
    }))
}

fn receiver_json(info: &ReceiverInfo) -> Value {
    let receiver = match info.receiver {
        Receiver::SelfRef => "SelfRef",
        Receiver::SelfRefMut => "SelfRefMut",
    };
    json!({
        "receiver": receiver,
        "reference_type": {
            "raw_bits": info.ref_types.bits(),
            "normal": info.ref_types.intersects(RefTypes::NORMAL),
            "direct_access": info.ref_types.intersects(RefTypes::DIRECT_ACCESS),
        },
    })
}

fn payload_json(payload: &BlueprintPayloadDef) -> Option<Value> {
    Some(match payload {
        BlueprintPayloadDef::Static(id) => {
            json!({"type": "Static", "type_id": scoped_type_id_json(id)?})
        }
        BlueprintPayloadDef::Generic(index) => json!({"type": "Generic", "generic_index": index}),
    })
}

fn scoped_type_id_json(ScopedTypeId(schema_hash, local): &ScopedTypeId) -> Option<Value> {
    let (kind, id) = match local {
        LocalTypeId::WellKnown(id) => ("WellKnown", u64::from(id.as_index() as u8)),
        LocalTypeId::SchemaLocalIndex(index) => ("SchemaLocal", u64::try_from(*index).ok()?),
    };
    Some(json!({
        "schema_hash": hex::encode(schema_hash.0),
        "local_type_id": {
            "kind": kind,
            "id": id,
            "as_sbor": {
                "hex": hex::encode(scrypto_encode(local).ok()?),
                "programmatic_json": null,
            },
        },
    }))
}

/// The Core API's `AuthConfig`; `None` when an address in a rule does not encode.
#[must_use]
pub(crate) fn auth_config_json(enc: &AddressBech32Encoder, config: &AuthConfig) -> Option<Value> {
    let (function_auth_type, function_rules) = match &config.function_auth {
        FunctionAuth::AllowAll => ("AllowAll", Value::Null),
        FunctionAuth::AccessRules(rules) => {
            let mut map = Map::new();
            for (name, rule) in rules {
                map.insert(name.clone(), access_rule_json(enc, rule)?);
            }
            ("FunctionAccessRules", Value::Object(map))
        }
        FunctionAuth::RootOnly => ("RootOnly", Value::Null),
    };
    let (method_auth_type, method_roles) = match &config.method_auth {
        MethodAuthTemplate::AllowAll => ("AllowAll", Value::Null),
        MethodAuthTemplate::StaticRoleDefinition(definition) => {
            ("StaticRoleDefinition", static_roles_json(definition))
        }
    };
    Some(json!({
        "function_auth_type": function_auth_type,
        "function_access_rules": function_rules,
        "method_auth_type": method_auth_type,
        "method_roles": method_roles,
    }))
}

fn static_roles_json(definition: &StaticRoleDefinition) -> Value {
    let (specification, roles) = match &definition.roles {
        RoleSpecification::Normal(roles) => {
            let roles: Map<String, Value> = roles
                .iter()
                .map(|(role, updaters)| {
                    let updaters: Vec<&String> = updaters.list.iter().map(|r| &r.key).collect();
                    (role.key.clone(), json!({"updater_roles": updaters}))
                })
                .collect();
            ("Normal", Value::Object(roles))
        }
        RoleSpecification::UseOuter => ("UseOuter", Value::Null),
    };
    let methods: Map<String, Value> = definition
        .methods
        .iter()
        .map(|(method, accessibility)| (method.ident.clone(), accessibility_json(accessibility)))
        .collect();
    json!({
        "role_specification": specification,
        "roles": roles,
        "method_accessibility_map": methods,
    })
}

fn accessibility_json(accessibility: &MethodAccessibility) -> Value {
    match accessibility {
        MethodAccessibility::Public => json!({"type": "Public"}),
        MethodAccessibility::OuterObjectOnly => json!({"type": "OuterObjectOnly"}),
        MethodAccessibility::RoleProtected(roles) => {
            let roles: Vec<&String> = roles.list.iter().map(|r| &r.key).collect();
            json!({"type": "RoleProtected", "allowed_roles": roles})
        }
        MethodAccessibility::OwnPackageOnly => json!({"type": "OwnPackageOnly"}),
    }
}

/// The Gateway's `BlueprintRoyaltyConfig` (its own model, not raw: `method_rules` is left out
/// when disabled, and a free method's `royalty_amount` too, as the API writes no nulls).
#[must_use]
pub(crate) fn royalty_config_json(config: &PackageRoyaltyConfig) -> Value {
    match config {
        PackageRoyaltyConfig::Disabled => json!({"is_enabled": false}),
        PackageRoyaltyConfig::Enabled(rules) => {
            let rules: Vec<Value> = rules
                .iter()
                .map(|(method, amount)| {
                    let mut rule = json!({"method_name": method});
                    let amount = match amount {
                        RoyaltyAmount::Free => None,
                        RoyaltyAmount::Xrd(a) => Some((a, "XRD")),
                        RoyaltyAmount::Usd(a) => Some((a, "USD")),
                    };
                    if let Some((amount, unit)) = amount {
                        rule["royalty_amount"] =
                            json!({"amount": amount.to_string(), "unit": unit});
                    }
                    rule
                })
                .collect();
            json!({"is_enabled": true, "method_rules": rules})
        }
    }
}

#[cfg(test)]
#[path = "blueprint_json_tests.rs"]
mod tests;
