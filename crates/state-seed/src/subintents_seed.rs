//! The subintents finalized up to the seed's tip. The node keeps each one's version by its hash,
//! and the identifiers of that version name the transaction intent that committed it.

use radixd_index_store::{Store, Table, decode_u64_value, subintent_value};
use radixd_ledger_types::decode_identifiers;

use crate::chunked::Chunked;
use crate::node_db::{NodeDb, SUBINTENTS};
use crate::rules::SeedError;
use crate::{SeedFailure, SeedReport};

/// Writes the `subintent` rows. A node that prunes its history drops a subintent with the
/// transaction that finalized it; one whose version's identifiers are gone is counted and left
/// out.
pub(super) fn write_subintents(
    node: &NodeDb,
    store: &Store,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    node.for_each(SUBINTENTS, |subintent, version| {
        let bad = || SeedError::Subintent(subintent.to_vec());
        let version = decode_u64_value(version).ok_or_else(bad)?;
        let Some(identifiers) = node.identifiers(version)? else {
            report.subintents_unverifiable += 1;
            return Ok(());
        };
        let identifiers = decode_identifiers(&identifiers)
            .map_err(|e| SeedError::Identifiers(format!("{version}: {e:?}")))?;
        let user = identifiers.transaction_hashes.as_user();
        let intent = user.ok_or_else(bad)?;
        report.subintents += 1;
        out.push((
            Table::Subintent,
            subintent.to_vec(),
            subintent_value(version, &intent.transaction_intent_hash.0.0),
        ))?;
        Ok(())
    })?;
    out.flush()?;
    Ok(())
}
