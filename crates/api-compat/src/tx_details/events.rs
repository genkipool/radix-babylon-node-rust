//! A transaction's events: their data read by their schemas, and what emitted them.

use std::collections::HashMap;

use radix_common::data::scrypto::{VersionedScryptoSchema, scrypto_decode};
use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{BlueprintDefinition, BlueprintPayloadDef};
use radix_engine_interface::types::OuterObjectInfo;
use radixd_index_store::{Rows, Table, schema_row_key};
use serde_json::{Map, Value, json};

use super::{Context, OptIns, items, put, str_of};
use crate::details_state::entity_info;
use crate::nf_data::DataError;
use crate::sbor_json::programmatic_json;

/// An event's type: whose schema tells it, which, and the type in it.
struct EventType<'v> {
    entity: &'v str,
    schema_hash: &'v str,
    id: LocalTypeId,
}

impl<'v> EventType<'v> {
    fn of(event: &'v Value) -> Result<Self, DataError> {
        let full = &event["type"]["type_reference"]["full_type_id"];
        let id = &full["local_type_id"];
        let index = id["id"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(DataError::Malformed)?;
        Ok(Self {
            entity: str_of(full, "entity_address")?,
            schema_hash: str_of(full, "schema_hash")?,
            id: match id["kind"].as_str() {
                Some("SchemaLocal") => LocalTypeId::SchemaLocalIndex(index),
                Some("WellKnown") => {
                    let index = u8::try_from(index).map_err(|_| DataError::Malformed)?;
                    LocalTypeId::WellKnown(WellKnownTypeId::of(index))
                }
                _ => return Err(DataError::Malformed),
            },
        })
    }

    fn definition(&self) -> Value {
        match self.id {
            LocalTypeId::SchemaLocalIndex(index) => json!({
                "kind": "SchemaLocal",
                "local_type_id": index,
                "entity": self.entity,
                "schema_hash_hex": self.schema_hash,
            }),
            LocalTypeId::WellKnown(id) => json!({
                "kind": "WellKnown",
                "well_known_type_id": id.as_index(),
            }),
        }
    }
}

/// The schemas read for one answer, by whose and which.
type Schemas = HashMap<(NodeId, Vec<u8>), VersionedScryptoSchema>;

/// What an event's emitter is.
struct Emitter {
    package: String,
    blueprint: String,
    outer: Option<String>,
    global: String,
}

impl Context<'_> {
    /// An event's data as programmatic JSON, with the names its schema gives.
    fn event_data(
        &self,
        event: &Value,
        kind: &EventType<'_>,
        schemas: &mut Schemas,
    ) -> Result<Value, DataError> {
        let malformed = |_| DataError::Malformed;
        let hash = hex::decode(kind.schema_hash).map_err(malformed)?;
        let payload = hex::decode(str_of(&event["data"], "hex")?).map_err(malformed)?;
        let key = (self.node(kind.entity)?, hash);
        if !schemas.contains_key(&key) {
            let hash = key
                .1
                .as_slice()
                .try_into()
                .map_err(|_| DataError::Malformed)?;
            let row = self
                .store
                .lookup(Table::Schema, &schema_row_key(key.0.as_bytes(), hash))?
                .ok_or(DataError::Malformed)?;
            let schema = scrypto_decode(&row).map_err(|_| DataError::Malformed)?;
            schemas.insert(key.clone(), schema);
        }
        let schema = schemas.get(&key).ok_or(DataError::Malformed)?;
        programmatic_json(&payload, schema, kind.id, &self.enc).ok_or(DataError::Malformed)
    }

    /// The blueprint of `package` (the first) that names an event `name` of type `kind`.
    fn blueprint_with(
        &self,
        package: &NodeId,
        name: &str,
        kind: &EventType<'_>,
    ) -> Result<String, DataError> {
        let is_it = |definition: &BlueprintDefinition| {
            let named = definition.interface.events.get(name);
            named.is_some_and(|payload| {
                matches!(payload, BlueprintPayloadDef::Static(scoped)
                    if scoped.1 == kind.id && scoped.0.0.to_string() == kind.schema_hash)
            })
        };
        crate::blueprints::definitions(self.store, package, self.top)?
            .into_iter()
            .find(|(_, definition)| is_it(definition))
            .map(|(name, _)| name)
            .ok_or(DataError::Malformed)
    }

    /// What the entity that emitted an event is. The index keeps what the global entities are
    /// and, of the internal ones, what vaults hold; another internal component is of the
    /// package its event's type is of.
    fn emitter(
        &self,
        address: &str,
        name: &str,
        kind: &EventType<'_>,
    ) -> Result<Emitter, DataError> {
        let node = self.node(address)?;
        let global = self.global(address)?;
        let vault = match node.entity_type() {
            Some(EntityType::InternalFungibleVault) => Some("FungibleVault"),
            Some(EntityType::InternalNonFungibleVault) => Some("NonFungibleVault"),
            _ => None,
        };
        if let Some(blueprint) = vault {
            let resource = self
                .store
                .lookup(Table::VaultResource, node.as_bytes())?
                .and_then(|row| row.try_into().ok().map(NodeId))
                .ok_or(DataError::Malformed)?;
            return Ok(Emitter {
                package: self.address(RESOURCE_PACKAGE.as_node_id())?,
                blueprint: blueprint.to_owned(),
                outer: Some(self.address(&resource)?),
                global,
            });
        }
        if let Some(info) = entity_info(self.store, &node, self.top)? {
            let info = info.blueprint_info;
            let outer = match info.outer_obj_info {
                OuterObjectInfo::Some { outer_object } => {
                    Some(self.address(outer_object.as_node_id())?)
                }
                OuterObjectInfo::None => None,
            };
            return Ok(Emitter {
                package: self.address(info.blueprint_id.package_address.as_node_id())?,
                blueprint: info.blueprint_id.blueprint_name,
                outer,
                global,
            });
        }
        Ok(Emitter {
            package: kind.entity.to_owned(),
            blueprint: self.blueprint_with(&self.node(kind.entity)?, name, kind)?,
            outer: None,
            global,
        })
    }

    /// One of `detailed_events`.
    fn detailed_event(
        &self,
        event: &Value,
        kind: &EventType<'_>,
        data: Value,
    ) -> Result<Value, DataError> {
        let name = str_of(&event["type"], "name")?;
        let by = &event["type"]["emitter"];
        let (package, blueprint, emitter) = if by["type"] == "Function" {
            let blueprint = str_of(by, "blueprint_name")?;
            (
                str_of(by, "package_address")?.to_owned(),
                blueprint.to_owned(),
                json!({
                    "type": "PackageFunction",
                    "function_emitter": {"blueprint": blueprint},
                }),
            )
        } else {
            let address = str_of(&by["entity"], "entity_address")?;
            let of = self.emitter(address, name, kind)?;
            let mut emitter = Map::new();
            put(&mut emitter, "type", json!("EntityMethod"));
            put(
                &mut emitter,
                "method_emitter",
                json!({"entity": address, "module": by["object_module_id"]}),
            );
            put(&mut emitter, "outer_emitter", of.outer.map(Value::from));
            put(&mut emitter, "global_emitter", Value::from(of.global));
            (of.package, of.blueprint, Value::from(emitter))
        };
        Ok(json!({
            "identifier": {"package": package, "blueprint": blueprint, "event": name},
            "payload_type_definition": kind.definition(),
            "emitter": emitter,
            "payload": {"programmatic_json": data},
        }))
    }

    /// `events` and `detailed_events`, those asked for.
    pub(super) fn put_events(
        &self,
        receipt: &mut Map<String, Value>,
        events: &Value,
        opt_ins: OptIns,
    ) -> Result<(), DataError> {
        if !opt_ins.events && !opt_ins.detailed_events {
            return Ok(());
        }
        let mut schemas = Schemas::new();
        let (mut plain, mut detailed) = (Vec::new(), Vec::new());
        for event in items(events) {
            let kind = EventType::of(event)?;
            let data = self.event_data(event, &kind, &mut schemas)?;
            if opt_ins.events {
                plain.push(json!({
                    "name": event["type"]["name"],
                    "emitter": event["type"]["emitter"],
                    "data": data,
                }));
            }
            if opt_ins.detailed_events {
                detailed.push(self.detailed_event(event, &kind, data)?);
            }
        }
        if opt_ins.events {
            receipt.insert("events".to_owned(), plain.into());
        }
        if opt_ins.detailed_events {
            receipt.insert("detailed_events".to_owned(), detailed.into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
