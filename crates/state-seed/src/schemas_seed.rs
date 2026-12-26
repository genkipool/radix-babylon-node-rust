//! The schemas entities store, in the order the Gateway numbers them: by the transaction that
//! stored them and, within one, as its receipt lists them. A schema is stored once and stays,
//! so its state-tree leaf dates it; the receipt is only read when an entity stored several in
//! one transaction.

use std::collections::BTreeMap;

use radix_common::constants::{
    ACCESS_CONTROLLER_PACKAGE, ACCOUNT_PACKAGE, CONSENSUS_MANAGER_PACKAGE, FAUCET_PACKAGE,
    GENESIS_HELPER_PACKAGE, IDENTITY_PACKAGE, LOCKER_PACKAGE, METADATA_MODULE_PACKAGE,
    PACKAGE_PACKAGE, POOL_PACKAGE, RESOURCE_PACKAGE, ROLE_ASSIGNMENT_MODULE_PACKAGE,
    ROYALTY_MODULE_PACKAGE, TEST_UTILS_PACKAGE, TRANSACTION_PROCESSOR_PACKAGE,
    TRANSACTION_TRACKER_PACKAGE,
};
use radix_common::prelude::{NodeId, PackageAddress};
use radixd_index_store::{Table, first_seen_order_key, schema_row_key};
use radixd_ingest::{SCHEMAS_PARTITION, schema_writes};
use radixd_ledger_types::LedgerTransactionReceipt;

use crate::blueprints_seed::{Dated, dated_items};
use crate::chunked::Chunked;
use crate::node_db::NodeDb;
use crate::rules::{SchemaEntry, SeedRow, node_key};
use crate::{SeedFailure, SeedReport, decoded_receipt};

/// The packages the engine brings, whose schemas the ledger stored by hash (genesis' receipts).
const NATIVE_PACKAGES: [PackageAddress; 16] = [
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
    TEST_UTILS_PACKAGE,
    GENESIS_HELPER_PACKAGE,
    FAUCET_PACKAGE,
    TRANSACTION_TRACKER_PACKAGE,
    LOCKER_PACKAGE,
];

/// A schema's hash.
type SchemaHashBytes = [u8; 32];

/// The schemas of the entity being read: an entity's come in one run.
#[derive(Default)]
pub(crate) struct Schemas(Option<(NodeId, Vec<(SchemaHashBytes, u64)>)>);

impl Schemas {
    /// Writes the schema's own row and keeps its hash and date until its entity's run ends.
    ///
    /// # Errors
    /// The node's or the store's.
    pub(crate) fn entry(
        &mut self,
        (node, tip): (&NodeDb, u64),
        entry: SchemaEntry,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let (owner, hash) = (entry.node, entry.hash.0.0);
        let leaf = (node_key(&owner), SCHEMAS_PARTITION, entry.sort);
        let stored = node.upsert_version(tip, leaf)?;
        report.schemas += 1;
        let key = schema_row_key(owner.as_bytes(), &hash);
        out.push((Table::Schema, key, entry.schema))?;
        match &mut self.0 {
            Some((current, held)) if *current == owner => held.push((hash, stored)),
            _ => {
                self.finish(node, out, report)?;
                self.0 = Some((owner, vec![(hash, stored)]));
            }
        }
        Ok(())
    }

    /// Writes the order rows of the entity read last.
    ///
    /// # Errors
    /// The node's or the store's.
    pub(crate) fn finish(
        &mut self,
        node: &NodeDb,
        out: &mut Chunked<'_>,
        report: &mut SeedReport,
    ) -> Result<(), SeedFailure> {
        let Some((owner, held)) = self.0.take() else {
            return Ok(());
        };
        let mut by_version: BTreeMap<u64, Vec<SchemaHashBytes>> = BTreeMap::new();
        for (hash, stored) in held {
            by_version.entry(stored).or_default().push(hash);
        }
        for (version, hashes) in by_version {
            let rows = if hashes.len() == 1 {
                rows_in_order(&owner, version, &hashes)
            } else {
                let receipt = decoded_receipt(node, version)?;
                let (rows, dated) = order_rows(&owner, version, hashes, receipt.as_ref());
                let tied = rows.len() as u64;
                match dated {
                    Dated::Confirmed => report.schema_ties_ordered += tied,
                    Dated::Unconfirmed(_) | Dated::Unverifiable => {
                        report.schema_ties_unverifiable += tied;
                    }
                }
                rows
            };
            for row in rows {
                out.push(row)?;
            }
        }
        Ok(())
    }
}

/// The order rows of the schemas `owner` stored at `version`, `hashes` as the node keeps them:
/// in that version's receipt's order. Without a receipt, in the order seen in every one read:
/// the engine's own packages by hash, any other entity as the node keeps them.
fn order_rows(
    owner: &NodeId,
    version: u64,
    mut hashes: Vec<SchemaHashBytes>,
    receipt: Option<&LedgerTransactionReceipt>,
) -> (Vec<SeedRow>, Dated) {
    if NATIVE_PACKAGES.iter().any(|p| p.as_node_id() == owner) {
        hashes.sort_unstable();
    }
    let named = receipt.map(|r| {
        let of_owner = schema_writes(r).into_iter().filter(|(n, ..)| n == owner);
        of_owner.map(|(_, hash, _)| hash.0.0).collect()
    });
    let (hashes, dated) = dated_items(named, &hashes);
    (rows_in_order(owner, version, &hashes), dated)
}

fn rows_in_order(owner: &NodeId, version: u64, hashes: &[SchemaHashBytes]) -> Vec<SeedRow> {
    (0u32..)
        .zip(hashes)
        .map(|(place, hash)| {
            let key = first_seen_order_key(owner.as_bytes(), version, place, hash);
            (Table::SchemaOrder, key, Vec::new())
        })
        .collect()
}

#[cfg(test)]
#[path = "schemas_seed_tests.rs"]
mod tests;
