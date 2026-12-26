//! What the badges the engine gives by itself stand for, as the Gateway's
//! `ImplicitRequirementsProcessor` keeps it: one row for each badge, from the first transaction
//! that made it known, for good.

use std::collections::HashSet;

use radix_common::prelude::{NonFungibleLocalId, PublicKey};
use radixd_index_store::{
    Batch, IMPLICIT_FROM_GENESIS, Rows as _, StandsFor, Store, Table, implicit_badge_key,
    implicit_badge_value,
};
use radixd_ingest::{Implied, implied_blueprints, implied_by_user};
use radixd_ledger_types::{TransactionKind, Verified, signer_keys};

use crate::IndexError;
use crate::lockers::bad;

/// What a stretch's transactions made known, by badge, in order.
#[derive(Default)]
pub(crate) struct Implicit {
    rows: Vec<(Vec<u8>, Vec<u8>)>,
}

/// The row of what `implied` tells, first seen at `version`.
fn row(implied: &Implied, version: u64) -> Option<(Vec<u8>, Vec<u8>)> {
    let (resource, id) = implied.badge().into_parts();
    let NonFungibleLocalId::Bytes(id) = id else {
        return None;
    };
    let key = implicit_badge_key(resource.as_bytes(), id.value());
    let value = match implied {
        Implied::Signer(PublicKey::Ed25519(key)) => {
            implicit_badge_value(version, StandsFor::Whole(&key.0))
        }
        Implied::Signer(PublicKey::Secp256k1(key)) => {
            implicit_badge_value(version, StandsFor::Whole(&key.0))
        }
        Implied::Caller(entity) => {
            implicit_badge_value(version, StandsFor::Whole(entity.as_bytes()))
        }
        Implied::PackageCode(package) => {
            implicit_badge_value(version, StandsFor::Whole(package.as_bytes()))
        }
        Implied::Blueprint(blueprint) => {
            let package = blueprint.package_address.into_node_id().0;
            let name = &blueprint.blueprint_name;
            implicit_badge_value(version, StandsFor::Blueprint(package, name))
        }
    };
    Some((key, value))
}

/// Whether the index holds them from genesis, or this stretch, from `first`, starts there: else
/// none are written.
pub(crate) fn implicit_known(store: &Store, first: u64) -> Result<bool, IndexError> {
    let marked = store.lookup(Table::Checkpoint, IMPLICIT_FROM_GENESIS);
    Ok(first == 1 || marked.map_err(bad(first))?.is_some())
}

impl Implicit {
    /// Learns what one transaction makes known.
    pub(crate) fn learn(
        &mut self,
        transaction: &Verified,
        kind: Option<&TransactionKind>,
    ) -> Result<(), IndexError> {
        let version = transaction.state_version;
        let refused = |what: &str| IndexError::Substate(version, what.to_owned());
        let mut found = implied_blueprints(&transaction.receipt);
        if let Some(TransactionKind::User(user)) = kind {
            let hashes = transaction.hashes.as_user();
            let keys = hashes.and_then(|hashes| signer_keys(user, hashes));
            let keys = keys.ok_or_else(|| refused("a signature without a key"))?;
            found.extend(implied_by_user(keys, &transaction.receipt));
        }
        for implied in &found {
            self.rows
                .push(row(implied, version).ok_or_else(|| refused("implicit badge's id"))?);
        }
        Ok(())
    }

    /// Writes to `batch`, whose stretch starts at `first`, what neither it nor `store` had seen.
    pub(crate) fn write(
        self,
        batch: &mut Batch,
        store: &Store,
        first: u64,
    ) -> Result<(), IndexError> {
        if first == 1 {
            batch.put(
                Table::Checkpoint,
                IMPLICIT_FROM_GENESIS.to_vec(),
                Vec::new(),
            );
        }
        let mut seen = HashSet::new();
        for (key, value) in self.rows {
            if !seen.insert(key.clone()) {
                continue;
            }
            let known = store.lookup(Table::ImplicitBadge, &key);
            if known.map_err(bad(first))?.is_none() {
                batch.put(Table::ImplicitBadge, key, value);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "implicit_tests.rs"]
mod tests;
