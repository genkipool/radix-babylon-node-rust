//! The badges entities' access rules ask for, as the Gateway's `EntitiesByRoleRequirementProcessor`
//! finds them: every resource and non-fungible named in an owner role, a role rule or a
//! blueprint's function rules. Once seen for an entity one stays, whatever the rule becomes.

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{AuthConfig, FunctionAuth};
use radix_engine_interface::prelude::{
    AccessRule, BasicRequirement, CompositeRequirement, OwnerRoleEntry, ResourceOrNonFungible,
};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::partition::{Pass, written};
use crate::versioned::{decode_versioned, unversion};
use crate::{
    NotAnEntry, OWNER_ROLE_PARTITION, PACKAGE_AUTH_TEMPLATE_PARTITION, ROLE_RULES_PARTITION,
    entry_payload,
};

/// One entity whose rules ask for one badge.
pub type RoleBadge = (NodeId, ResourceOrNonFungible);

/// The badges a rule names, each once, in the rule's order. An amount of a resource names the
/// resource.
#[must_use]
pub fn rule_badges(rule: &AccessRule) -> IndexSet<ResourceOrNonFungible> {
    let mut out = index_set_new();
    if let AccessRule::Protected(requirement) = rule {
        requirement_badges(requirement, &mut out);
    }
    out
}

fn requirement_badges(
    requirement: &CompositeRequirement,
    out: &mut IndexSet<ResourceOrNonFungible>,
) {
    match requirement {
        CompositeRequirement::AnyOf(inner) | CompositeRequirement::AllOf(inner) => {
            for requirement in inner {
                requirement_badges(requirement, out);
            }
        }
        CompositeRequirement::BasicRequirement(basic) => match basic {
            BasicRequirement::Require(badge) => {
                out.insert(badge.clone());
            }
            BasicRequirement::AmountOf(_, resource) => {
                out.insert(ResourceOrNonFungible::Resource(*resource));
            }
            BasicRequirement::CountOf(_, badges)
            | BasicRequirement::AllOf(badges)
            | BasicRequirement::AnyOf(badges) => out.extend(badges.iter().cloned()),
        },
    }
}

/// The badges one substate of a global entity asks for, by its partition: an owner role, a role
/// rule or (a package's) a blueprint's function rules. None for any other substate, and for an
/// entry holding nothing.
///
/// # Errors
/// [`NotAnEntry`] when a substate of those partitions does not decode as one.
pub fn substate_badges(
    node: &NodeId,
    partition: u8,
    substate: &[u8],
) -> Result<IndexSet<ResourceOrNonFungible>, NotAnEntry> {
    let kind = node.entity_type();
    if !kind.is_some_and(|k| k.is_global()) {
        return Ok(index_set_new());
    }
    match partition {
        OWNER_ROLE_PARTITION => {
            let owner: OwnerRoleEntry = field_value(substate)?;
            Ok(rule_badges(&owner.rule))
        }
        ROLE_RULES_PARTITION => Ok(entry_payload(substate)?
            .map(|p| decode_versioned::<AccessRule>(&p))
            .transpose()?
            .map(|rule| rule_badges(&rule))
            .unwrap_or_default()),
        PACKAGE_AUTH_TEMPLATE_PARTITION if kind == Some(EntityType::GlobalPackage) => {
            let config = entry_payload(substate)?
                .map(|p| decode_versioned::<AuthConfig>(&p))
                .transpose()?;
            let Some(FunctionAuth::AccessRules(rules)) = config.map(|c| c.function_auth) else {
                return Ok(index_set_new());
            };
            Ok(rules.values().flat_map(rule_badges).collect())
        }
        _ => Ok(index_set_new()),
    }
}

/// A field substate's value (`V1 { payload: V1(value), lock_status }`), decoded.
fn field_value<T: ScryptoDecode>(substate: &[u8]) -> Result<T, NotAnEntry> {
    let value = scrypto_decode(substate).map_err(|_| NotAnEntry)?;
    let Some(ScryptoValue::Tuple { fields }) = unversion(value) else {
        return Err(NotAnEntry);
    };
    let payload = fields.into_iter().next().ok_or(NotAnEntry)?;
    let value = unversion(payload).ok_or(NotAnEntry)?;
    let bytes = scrypto_encode(&value).map_err(|_| NotAnEntry)?;
    scrypto_decode(&bytes).map_err(|_| NotAnEntry)
}

/// The badges one transaction's rules ask for, each entity and badge once, in the order the
/// Gateway numbers them: the Core API's created substates, then its updated ones, each in the
/// receipt's order.
///
/// # Errors
/// As [`substate_badges`].
pub fn role_badges(receipt: &LedgerTransactionReceipt) -> Result<Vec<RoleBadge>, NotAnEntry> {
    let mut out: IndexSet<RoleBadge> = index_set_new();
    let changes = &receipt.state_changes.substate_level_changes.by_node_id;
    for wanted in [Pass::Created, Pass::Updated] {
        for (node, partitions) in changes {
            for (partition, entries) in partitions {
                for change in entries.values().filter(|c| Pass::of(c) == wanted) {
                    let Some(new) = written(change) else {
                        continue;
                    };
                    let badges = substate_badges(node, partition.0, new)?;
                    out.extend(badges.into_iter().map(|badge| (*node, badge)));
                }
            }
        }
    }
    Ok(out.into_iter().collect())
}

#[cfg(test)]
#[path = "role_badges_tests.rs"]
mod tests;
