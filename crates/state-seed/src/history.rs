use std::collections::BTreeMap;

use radix_common::prelude::NodeId;
use radixd_index_store::{
    MINT_PLACE_UNKNOWN, Store, Table, decode_entity_vault, decode_nf_mint, decode_vault_balance,
    entity_vault_value, nf_mint_order_key, vault_history_key,
};
use radixd_ingest::{storage_order_place, vault_creation_order};

use crate::chunked::{Chunked, pieces};
use crate::node_db::NodeDb;
use crate::rules::{SeedError, balance_changed_in};
use crate::{SeedFailure, SeedReport, decoded_receipt};

use crate::pending::{Pending, Spill};

/// Each resource's ids in mint order, with its running count of minted ids, from the checked
/// `nf_mint` rows (a resource's rows are together, keyed by it).
pub(super) fn write_mint_order(store: &Store) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut current: Option<[u8; 30]> = None;
    let mut mints: Vec<(u64, u32, Vec<u8>)> = Vec::new();
    for piece in pieces(store, Table::NfMint) {
        for (key, value) in piece? {
            let (version, place) = decode_nf_mint(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_mint value".into()))?;
            let (resource, id) = key
                .split_first_chunk::<30>()
                .ok_or_else(|| SeedFailure::NodeLayout("an nf_mint key too short".into()))?;
            if current.as_ref() != Some(resource)
                && let Some(done) = current.replace(*resource)
            {
                push_mint_order(&done, &mut mints, &mut out)?;
            }
            mints.push((version, place, id.to_vec()));
        }
    }
    if let Some(done) = current {
        push_mint_order(&done, &mut mints, &mut out)?;
    }
    out.flush()?;
    Ok(())
}

/// One resource's mints, sorted into mint order, as `nf_mint_order` rows with the count of ids
/// minted so far.
fn push_mint_order(
    resource: &[u8; 30],
    mints: &mut Vec<(u64, u32, Vec<u8>)>,
    out: &mut Chunked<'_>,
) -> Result<(), SeedFailure> {
    // Ids minted together whose places are unknown sort as the node stores them (see
    // `storage_order_place`).
    mints.sort_by_cached_key(|(version, place, id)| {
        (
            *version,
            storage_order_place(*place, MINT_PLACE_UNKNOWN, id),
            id.clone(),
        )
    });
    for (count, (version, place, id)) in (1u64..).zip(mints.drain(..)) {
        out.push((
            Table::NfMintOrder,
            nf_mint_order_key(
                resource,
                version,
                storage_order_place(place, MINT_PLACE_UNKNOWN, &id),
                &id,
            ),
            count.to_be_bytes().to_vec(),
        ))?;
    }
    Ok(())
}

/// A vault's balance in attos with a version: its rewrite while pending, its real last change
/// once found.
pub(super) type VersionedBalance = (u64, [u8; 24]);

/// Each vault's balance as the first row of its history, at its (checked) last write: reads at
/// an earlier version can then go back as far as that.
pub(super) fn write_history_base(store: &Store) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::VaultBalance) {
        for (vault, value) in piece? {
            let (attos, version) = decode_vault_balance(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed vault_balance value".into()))?;
            out.push((
                Table::VaultHistory,
                vault_history_key(&vault, version),
                attos.to_vec(),
            ))?;
        }
    }
    out.flush()?;
    Ok(())
}

impl Spill for VersionedBalance {
    /// version (8, big-endian) ‖ attos (24).
    fn to_bytes(&self) -> Vec<u8> {
        [&self.0.to_be_bytes()[..], &self.1].concat()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (version, attos) = bytes.split_at_checked(8)?;
        Some((
            u64::from_be_bytes(version.try_into().ok()?),
            attos.try_into().ok()?,
        ))
    }
}

/// Reads receipts back from `top` (the newest rewrite), at most `budget` of them and never past
/// a pruned one, for each vault's last real balance change below its rewrite. Found vaults
/// leave `pending` and go to `found` with their real version; the rest stay. Returns the count
/// of receipts read.
pub(super) fn scan_for_changes(
    node: &NodeDb,
    pending: &mut Pending<'_, VersionedBalance>,
    (top, budget): (Option<u64>, u64),
    mut found: impl FnMut(NodeId, VersionedBalance) -> Result<(), SeedFailure>,
) -> Result<u64, SeedFailure> {
    let Some(top) = top.filter(|_| budget > 0 && !pending.is_empty()) else {
        return Ok(0);
    };
    let mut read = 0;
    node.receipts_back(top, |version, bytes| {
        let receipt = radixd_ledger_types::decode_receipt(bytes)
            .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
        read += 1;
        for vault in receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .keys()
        {
            let Some(rewrite) = pending.update(vault.as_bytes(), |(rewrite, _)| *rewrite)? else {
                continue;
            };
            if rewrite > version
                && balance_changed_in(&receipt, vault)
                && let Some((_, attos)) = pending.remove(vault.as_bytes())?
            {
                found(*vault, (version, attos))?;
            }
        }
        Ok(pending.is_empty() || read >= budget)
    })?;
    Ok(read)
}

/// Fills in each vault's place among the vaults its creating transaction created, from that
/// receipt (each read once); where the receipt is pruned the place stays unknown.
pub(super) fn fill_creation_order(
    node: &NodeDb,
    store: &Store,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::EntityVault) {
        let piece = piece?;
        let mut by_version: BTreeMap<u64, Vec<(Vec<u8>, NodeId)>> = BTreeMap::new();
        for (key, value) in piece {
            let (created, _) = decode_entity_vault(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed entity_vault value".into()))?;
            let vault = key
                .get(2 * NodeId::LENGTH..)
                .and_then(|b| b.try_into().ok())
                .map(NodeId)
                .ok_or_else(|| {
                    SeedFailure::NodeLayout("an entity_vault key is not 3 node ids".into())
                })?;
            by_version.entry(created).or_default().push((key, vault));
        }
        for (version, rows) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.creation_order_unknown += rows.len() as u64;
                continue;
            };
            let order = vault_creation_order(&receipt)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            for (key, vault) in rows {
                // The state tree says the vault was created here, so the receipt must create it.
                let place = order.get(&vault).copied().ok_or_else(|| {
                    SeedFailure::Rule(SeedError::Receipt(format!(
                        "{version} does not create {vault:?}, though the state tree says so"
                    )))
                })?;
                report.creation_order_known += 1;
                out.push((Table::EntityVault, key, entity_vault_value(version, place)))?;
            }
        }
    }
    out.flush()?;
    Ok(())
}
