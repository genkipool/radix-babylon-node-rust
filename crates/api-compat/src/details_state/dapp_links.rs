//! An entity's two-way dApp links: what its metadata and a dApp definition's say of each other,
//! as the Gateway's `StandardMetadataResolver` checks them (`dapp_two_way_links`).
//!
//! A dApp definition is an account whose `account_type` is `dapp definition`. A link holds when
//! both ends name each other:
//! - a resource's `dapp_definitions`, and any other entity's `dapp_definition`, with the dApp's
//!   `claimed_entities`;
//! - two dApp definitions' `dapp_definitions`;
//! - a dApp's `account_locker` with the locker's `dapp_definition`, when it is claimed too.
//!
//! A value of another type than the key's says nothing. The Gateway checks the links of an
//! entity in parallel and lists them in the order they end, which changes from one answer to the
//! next: here they come in the order the metadata lists them.

use radix_common::address::AddressBech32Encoder;
use radix_common::prelude::NodeId;
use radix_common::types::EntityType;
use radix_engine_interface::object_modules::metadata::MetadataValue;
use radix_engine_interface::types::BlueprintId;
use radixd_index_store::View;
use radixd_ingest::is_account;
use serde_json::{Value, json};

use super::named::NamedValues;
use crate::address::encode;
use crate::nf_data::DataError;

const DAPP_DEFINITION: &str = "dapp_definition";
const DAPP_DEFINITIONS: &str = "dapp_definitions";
const CLAIMED_ENTITIES: &str = "claimed_entities";

/// The links read from the metadata of one version.
pub(super) struct DappLinks<'a>(NamedValues<'a>);

impl<'a> DappLinks<'a> {
    pub(super) fn new(store: &'a View<'a>, at: u64) -> Self {
        Self(NamedValues::new(store, at))
    }

    /// Sets on `details` what a resource, a package or a component (of `blueprint`) is linked
    /// to; nothing without links.
    ///
    /// # Errors
    /// [`DataError`].
    pub(super) fn put(
        &mut self,
        enc: &AddressBech32Encoder,
        node: &NodeId,
        blueprint: &BlueprintId,
        details: &mut Value,
    ) -> Result<(), DataError> {
        if node.is_global_resource_manager() {
            let dapps = self.dapps_claiming(node)?;
            if !dapps.is_empty() {
                details["two_way_linked_dapps"] = dapp_items(enc, &dapps)?;
            }
            return Ok(());
        }
        let direct = self.dapp_of(node)?;
        if node.entity_type() == Some(EntityType::GlobalPackage) {
            if let Some(dapp) = direct {
                details["two_way_linked_dapp_address"] = json!(encode(enc, &dapp)?);
            }
            return Ok(());
        }
        let by_blueprint = self.dapp_of_blueprint(blueprint)?;
        for (field, dapp) in [
            ("two_way_linked_dapp_address", direct.or(by_blueprint)),
            ("direct_linked_dapp_address", direct),
            ("blueprint_linked_dapp_address", by_blueprint),
        ] {
            if let Some(dapp) = dapp {
                details[field] = json!(encode(enc, &dapp)?);
            }
        }
        if is_account(node)
            && let Some(told) = self.dapp_details(enc, node)?
        {
            details["two_way_linked_dapp_details"] = told;
        }
        Ok(())
    }

    /// What a dApp definition is linked to; `None` when nothing, or for another account.
    fn dapp_details(
        &mut self,
        enc: &AddressBech32Encoder,
        dapp: &NodeId,
    ) -> Result<Option<Value>, DataError> {
        if !self.is_dapp(dapp)? {
            return Ok(None);
        }
        let mut told = json!({});
        let mut partners = Vec::new();
        for partner in self.0.addresses(dapp, DAPP_DEFINITIONS)? {
            if self.is_dapp(&partner)?
                && self.0.addresses(&partner, DAPP_DEFINITIONS)?.contains(dapp)
            {
                partners.push(partner);
            }
        }
        if !partners.is_empty() {
            told["dapps"] = dapp_items(enc, &partners)?;
        }
        let claimed = self.0.addresses(dapp, CLAIMED_ENTITIES)?;
        let mut entities = Vec::new();
        for entity in &claimed {
            if !self.names_dapp(entity, dapp)? {
                continue;
            }
            let mut item = json!({"entity_address": encode(enc, entity)?});
            if entity.entity_type() == Some(EntityType::GlobalPackage)
                && let Some(blueprints) = self.linking_blueprints(entity)?
            {
                item["auto_link_blueprints"] = json!(blueprints);
            }
            entities.push(item);
        }
        if !entities.is_empty() {
            told["entities"] = json!({"items": entities});
        }
        if let Some(locker) = self.0.address(dapp, "account_locker")?
            && locker.entity_type() == Some(EntityType::GlobalAccountLocker)
            && claimed.contains(&locker)
            && self.names_dapp(&locker, dapp)?
        {
            told["primary_locker"] = json!(encode(enc, &locker)?);
        }
        Ok(told
            .as_object()
            .is_some_and(|t| !t.is_empty())
            .then_some(told))
    }

    /// Whether `entity` names `dapp` as its own. An account never does: it is no part of
    /// another dApp.
    fn names_dapp(&mut self, entity: &NodeId, dapp: &NodeId) -> Result<bool, DataError> {
        if is_account(entity) {
            Ok(false)
        } else if entity.is_global_resource_manager() {
            Ok(self.0.addresses(entity, DAPP_DEFINITIONS)?.contains(dapp))
        } else {
            Ok(self.0.address(entity, DAPP_DEFINITION)?.as_ref() == Some(dapp))
        }
    }

    /// The dApps a resource names that claim it.
    fn dapps_claiming(&mut self, resource: &NodeId) -> Result<Vec<NodeId>, DataError> {
        let mut dapps = Vec::new();
        for dapp in self.0.addresses(resource, DAPP_DEFINITIONS)? {
            if self.claims(&dapp, resource)? {
                dapps.push(dapp);
            }
        }
        Ok(dapps)
    }

    /// The dApp an entity that is neither an account nor a resource names, when it claims it.
    fn dapp_of(&mut self, entity: &NodeId) -> Result<Option<NodeId>, DataError> {
        if is_account(entity) {
            return Ok(None);
        }
        match self.0.address(entity, DAPP_DEFINITION)? {
            Some(dapp) if self.claims(&dapp, entity)? => Ok(Some(dapp)),
            _ => Ok(None),
        }
    }

    /// The dApp of the blueprint's package, when the package shares it with that blueprint's
    /// components.
    fn dapp_of_blueprint(&mut self, blueprint: &BlueprintId) -> Result<Option<NodeId>, DataError> {
        let package = blueprint.package_address.as_node_id();
        match self.linking_blueprints(package)? {
            Some(names) if names.contains(&blueprint.blueprint_name) => self.dapp_of(package),
            _ => Ok(None),
        }
    }

    fn claims(&mut self, dapp: &NodeId, entity: &NodeId) -> Result<bool, DataError> {
        Ok(self.is_dapp(dapp)? && self.0.addresses(dapp, CLAIMED_ENTITIES)?.contains(entity))
    }

    fn is_dapp(&mut self, node: &NodeId) -> Result<bool, DataError> {
        Ok(is_account(node)
            && matches!(self.0.value(node, "account_type")?,
                Some(MetadataValue::String(kind)) if kind == "dapp definition"))
    }

    /// The blueprints whose components a package links to its own dApp.
    fn linking_blueprints(&mut self, package: &NodeId) -> Result<Option<Vec<String>>, DataError> {
        Ok(match self.0.value(package, "enable_blueprint_linking")? {
            Some(MetadataValue::StringArray(names)) => Some(names),
            _ => None,
        })
    }
}

fn dapp_items(enc: &AddressBech32Encoder, dapps: &[NodeId]) -> Result<Value, DataError> {
    let items = dapps
        .iter()
        .map(|dapp| Ok(json!({"dapp_address": encode(enc, dapp)?})));
    let items: Result<Vec<_>, DataError> = items.collect();
    items.map(|items| json!({"items": items}))
}

#[cfg(test)]
#[path = "dapp_links_tests.rs"]
mod tests;
