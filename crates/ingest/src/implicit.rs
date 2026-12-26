//! What the badges the engine gives by itself stand for, as the Gateway's
//! `ImplicitRequirementsProcessor` finds it: a signer's key, a global caller (an entity or a
//! blueprint) and the package of a direct caller. An access rule names one by a hash of what it
//! stands for, so what it stands for is only known once seen.

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::BlueprintVersionKey;
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::partition::{changes_in, written};
use crate::{BLUEPRINT_DEFINITIONS_PARTITION, global_entities_created};

/// What one implicit badge stands for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Implied {
    /// The signer with this key.
    Signer(PublicKey),
    /// This global entity, as the caller.
    Caller(GlobalAddress),
    /// This blueprint's functions, as the caller.
    Blueprint(BlueprintId),
    /// Any code of this package, as the direct caller.
    PackageCode(PackageAddress),
}

impl Implied {
    /// The badge that stands for it.
    #[must_use]
    pub fn badge(&self) -> NonFungibleGlobalId {
        match self {
            Self::Signer(key) => NonFungibleGlobalId::from_public_key(*key),
            Self::Caller(entity) => NonFungibleGlobalId::global_caller_badge(*entity),
            Self::Blueprint(blueprint) => NonFungibleGlobalId::global_caller_badge(
                GlobalCaller::PackageBlueprint(blueprint.clone()),
            ),
            Self::PackageCode(package) => {
                NonFungibleGlobalId::package_of_direct_caller_badge(*package)
            }
        }
    }
}

/// What a user's transaction makes known: its signers (`keys`) and the global entities it
/// created, each package also as its own code's caller. The Gateway leaves out the entities that
/// genesis and protocol updates made.
#[must_use]
pub fn implied_by_user(
    keys: impl IntoIterator<Item = PublicKey>,
    receipt: &LedgerTransactionReceipt,
) -> Vec<Implied> {
    let mut out: Vec<_> = keys.into_iter().map(Implied::Signer).collect();
    for node in global_entities_created(receipt) {
        out.extend(GlobalAddress::try_from(node).ok().map(Implied::Caller));
        out.extend(
            PackageAddress::try_from(node)
                .ok()
                .map(Implied::PackageCode),
        );
    }
    out
}

/// The blueprints of the packages one transaction (whoever sent it) wrote.
#[must_use]
pub fn implied_blueprints(receipt: &LedgerTransactionReceipt) -> Vec<Implied> {
    let mut out = Vec::new();
    let partition = PartitionNumber(BLUEPRINT_DEFINITIONS_PARTITION);
    let written_in = changes_in(receipt, EntityType::GlobalPackage, partition)
        .filter_map(|(node, entries)| Some((PackageAddress::try_from(*node).ok()?, entries)));
    for (package, entries) in written_in {
        for (key, change) in entries {
            let (SubstateKey::Map(key), Some(_)) = (key, written(change)) else {
                continue;
            };
            if let Ok(key) = scrypto_decode::<BlueprintVersionKey>(key) {
                out.push(Implied::Blueprint(BlueprintId::new(
                    &package,
                    key.blueprint,
                )));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "implicit_tests.rs"]
mod tests;
