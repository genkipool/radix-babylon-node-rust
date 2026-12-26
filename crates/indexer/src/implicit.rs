//! What the badges the engine gives by itself stand for, as the Gateway's
//! `ImplicitRequirementsProcessor` keeps it: one row for each badge, from the first transaction
//! that made it known, for good.

use std::collections::HashSet;

use radix_common::prelude::{NonFungibleLocalId, PublicKey};
use radix_transactions::model::UserTransactionHashesV2;
use radixd_index_store::{
    Batch, IMPLICIT_FROM_GENESIS, Row, Rows as _, StandsFor, Store, Table, implicit_badge_key,
    implicit_badge_value,
};
use radixd_ingest::{Implied, implied_blueprints, implied_by_user};
use radixd_ledger_types::{LedgerTransactionReceipt, TransactionKind, Verified, signer_keys};

use crate::IndexError;
use crate::lockers::bad;

/// What a stretch's transactions made known, by badge, in order.
#[derive(Default)]
pub(crate) struct Implicit {
    rows: Vec<Row>,
}

/// The row of what `implied` tells, first seen at `version`.
fn row(implied: &Implied, version: u64) -> Option<Row> {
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

/// The `ImplicitBadge` rows of what the transaction at `version` makes known, as if none were
/// known before; `hashes` are its own, when a user sent it.
///
/// # Errors
/// [`IndexError::Substate`] for a signature that gives no key.
pub fn implicit_rows(
    version: u64,
    receipt: &LedgerTransactionReceipt,
    kind: Option<&TransactionKind>,
    hashes: Option<&UserTransactionHashesV2>,
) -> Result<Vec<Row>, IndexError> {
    let refused = |what: &str| IndexError::Substate(version, what.to_owned());
    let mut found = implied_blueprints(receipt);
    if let Some(TransactionKind::User(user)) = kind {
        let keys = hashes.and_then(|hashes| signer_keys(user, hashes));
        let keys = keys.ok_or_else(|| refused("a signature without a key"))?;
        found.extend(implied_by_user(keys, receipt));
    }
    let rows = found.iter().map(|implied| row(implied, version));
    rows.map(|row| row.ok_or_else(|| refused("implicit badge's id")))
        .collect()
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
        self.rows.extend(implicit_rows(
            transaction.state_version,
            &transaction.receipt,
            kind,
            transaction.hashes.as_user(),
        )?);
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
