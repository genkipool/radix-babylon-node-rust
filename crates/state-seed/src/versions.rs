use super::*;
use crate::pending::{Budget, Pending, Spill};

/// The last round update at or before `tip`, searching back at most `search` versions (an
/// epoch start is a round update too, so the epoch search bounds this one).
pub(super) fn last_round(
    node: &NodeDb,
    tip: u64,
    search: u64,
) -> Result<(u64, RoundInfo), SeedFailure> {
    let lowest = tip.saturating_sub(search).max(1);
    let mut version = tip;
    while version >= lowest {
        let Some(raw) = node.raw_transaction(version)? else {
            break;
        };
        if let Some(round) = round_update(&raw) {
            return Ok((version, round));
        }
        version -= 1;
    }
    Err(SeedFailure::NoRoundUpdate {
        tip,
        searched: tip - version,
    })
}

pub(super) fn find_epoch_start(
    node: &NodeDb,
    tip: u64,
    epoch_search: u64,
) -> Result<(u64, LedgerHashes), SeedFailure> {
    let lowest = tip.saturating_sub(epoch_search).max(1);
    let mut version = tip;
    while version >= lowest {
        let Some((receipt, identifiers)) = node.receipt_and_identifiers(version)? else {
            break;
        };
        if let Some(roots) = epoch_start_roots(&receipt, &identifiers)? {
            return Ok((version, roots));
        }
        version -= 1;
    }
    Err(SeedFailure::NoEpochStart {
        tip,
        searched: tip - version,
    })
}

/// The global root of a node, walking the seeded `parent` rows.
fn global_root(store: &Store, node: &NodeId) -> Result<Option<NodeId>, SeedFailure> {
    let mut current = *node;
    for _ in 0..64 {
        if current.is_global() {
            return Ok(Some(current));
        }
        let Some(row) = store.lookup(Table::Parent, current.as_bytes())? else {
            return Ok(None);
        };
        let Some(parent) = row.get(..NodeId::LENGTH).and_then(|b| b.try_into().ok()) else {
            return Ok(None);
        };
        current = NodeId(parent);
    }
    Ok(None)
}

pub(crate) fn decoded_receipt(
    node: &NodeDb,
    version: u64,
) -> Result<Option<radixd_ledger_types::LedgerTransactionReceipt>, SeedFailure> {
    let Some((receipt, _)) = node.receipt_and_identifiers(version)? else {
        return Ok(None);
    };
    radixd_ledger_types::decode_receipt(&receipt)
        .map(Some)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))
}

/// The last version before `before` whose receipt changes `vault`'s balance, found through its
/// owning account's change index; `None` when nothing can tell.
fn last_real_change(
    node: &NodeDb,
    store: &Store,
    vault: &NodeId,
    before: u64,
) -> Result<Option<u64>, SeedFailure> {
    let Some(owner) = global_root(store, vault)? else {
        return Ok(None);
    };
    if !is_account(&owner) {
        return Ok(None);
    }
    // A missing receipt stops the walk with nothing found: what it held cannot be told.
    let mut found = None;
    node.account_changes_before(owner.as_bytes(), before, |version| {
        match decoded_receipt(node, version)? {
            None => Ok(true),
            Some(receipt) if balance_changed_in(&receipt, vault) => {
                found = Some(version);
                Ok(true)
            }
            Some(_) => Ok(false),
        }
    })?;
    Ok(found)
}

/// Checks every seeded balance version against the receipt at that version (each receipt read
/// once), and moves the ones that are only a rewrite back to the last real change.
pub(super) fn verify_balance_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut unindexed = Pending::new(store, budget, BALANCE_TAG)?;
    let mut top = None;
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::VaultBalance) {
        let piece = piece?;
        let mut by_version: BTreeMap<u64, Vec<(NodeId, [u8; 24])>> = BTreeMap::new();
        for (vault, value) in piece {
            let vault = NodeId(vault.as_slice().try_into().map_err(|_| {
                SeedFailure::NodeLayout("a vault_balance key is not a node id".into())
            })?);
            let (attos, version) = decode_vault_balance(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed vault_balance value".into()))?;
            by_version.entry(version).or_default().push((vault, attos));
        }
        for (version, vaults) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.balance_versions_unverifiable += vaults.len() as u64;
                continue;
            };
            for (vault, attos) in vaults {
                if balance_changed_in(&receipt, &vault) {
                    report.balance_versions_confirmed += 1;
                    continue;
                }
                match last_real_change(node, store, &vault, version)? {
                    Some(real) => {
                        report.balance_versions_corrected += 1;
                        out.push((
                            Table::VaultBalance,
                            vault.as_bytes().to_vec(),
                            vault_balance_value(attos, real),
                        ))?;
                    }
                    None => {
                        top = top.max(Some(version));
                        unindexed.insert(vault.as_bytes().to_vec(), (version, attos))?;
                    }
                }
            }
        }
    }
    let mut found = 0u64;
    let read = scan_for_changes(
        node,
        &mut unindexed,
        (top, rewrite_scan),
        |vault, (real, attos)| {
            found += 1;
            out.push((
                Table::VaultBalance,
                vault.as_bytes().to_vec(),
                vault_balance_value(attos, real),
            ))?;
            Ok(())
        },
    )?;
    report.rewrite_scan_versions = read;
    report.balance_versions_found_by_scan = found;
    report.balance_versions_corrected += found;
    report.balance_versions_unverifiable += unindexed.len();
    unindexed.clear()?;
    out.flush()?;
    Ok(())
}

/// A location row being checked: its key and the vault it names (`None`: burned).
pub(super) type Location = (Vec<u8>, Option<[u8; 30]>);

/// A location row waiting for the receipt that put its id there: the version it was seeded at
/// and the row.
pub(super) struct LocationPending(pub(super) u64, pub(super) Location);

impl Spill for LocationPending {
    /// version (8) ‖ 0, or 1 ‖ vault (30) ‖ the row's key.
    fn to_bytes(&self) -> Vec<u8> {
        let Self(version, (key, vault)) = self;
        let vault = match vault {
            Some(vault) => [&[1][..], vault].concat(),
            None => vec![0],
        };
        [&version.to_be_bytes()[..], &vault, key].concat()
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let version = u64::from_be_bytes(bytes.get(..8)?.try_into().ok()?);
        let (vault, key) = match bytes.get(8)? {
            0 => (None, bytes.get(9..)?),
            1 => (Some(bytes.get(9..39)?.try_into().ok()?), bytes.get(39..)?),
            _ => return None,
        };
        Some(Self(version, (key.to_vec(), vault)))
    }
}

/// Tags of these steps' pending maps in `seed_pending`.
const BALANCE_TAG: u8 = 4;
const LOCATION_TAG: u8 = 1;

/// What a receipt does to ids' locations, one key per event: `D` ‖ vault ‖ id for an id
/// deposited into a vault, `B` ‖ resource ‖ id for a burn.
fn location_events(
    receipt: &radixd_ledger_types::LedgerTransactionReceipt,
    version: u64,
) -> Result<HashSet<Vec<u8>>, SeedFailure> {
    let bad = |e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}")));
    let mut out = HashSet::new();
    for change in vault_id_changes(receipt).map_err(bad)? {
        if change.deposited {
            out.insert([b"D", change.vault.as_bytes(), &change.key[..]].concat());
        }
    }
    for (resource, key) in burned_ids(receipt).map_err(bad)? {
        out.insert([b"B", resource.as_bytes(), &key[..]].concat());
    }
    Ok(out)
}

/// Checks every seeded location version against the receipt at that version, and moves the
/// ones that are only a rewrite of the leaf back to the last receipt that put the id there.
pub(super) fn verify_location_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut pending = Pending::new(store, budget, LOCATION_TAG)?;
    let mut top = None;
    let mut out = Chunked::new(store);
    for piece in pieces(store, Table::NfLocation) {
        let piece = piece?;
        let mut by_version: BTreeMap<u64, Vec<(Vec<u8>, Location)>> = BTreeMap::new();
        for (key, value) in piece {
            let (version, vault) = decode_nf_location(&value)
                .ok_or_else(|| SeedFailure::NodeLayout("a malformed nf_location value".into()))?;
            let (resource, id) = key.split_at_checked(NodeId::LENGTH).ok_or_else(|| {
                SeedFailure::NodeLayout("an nf_location key shorter than a node id".into())
            })?;
            let event = match vault {
                Some(vault) => [b"D", &vault[..], id].concat(),
                None => [b"B", resource, id].concat(),
            };
            by_version
                .entry(version)
                .or_default()
                .push((event, (key.clone(), vault)));
        }
        for (version, rows) in by_version {
            let Some(receipt) = decoded_receipt(node, version)? else {
                report.location_versions_unverifiable += rows.len() as u64;
                continue;
            };
            let events = location_events(&receipt, version)?;
            for (event, location) in rows {
                if events.contains(&event) {
                    report.location_versions_confirmed += 1;
                } else {
                    top = top.max(Some(version));
                    pending.insert(event, LocationPending(version, location))?;
                }
            }
        }
    }
    let mut read = 0u64;
    if let Some(top) = top.filter(|_| rewrite_scan > 0) {
        node.receipts_back(top, |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            read += 1;
            for event in location_events(&receipt, version)? {
                let found = pending
                    .update(&event, |LocationPending(rewrite, _)| *rewrite > version)?
                    .unwrap_or(false);
                if let Some(LocationPending(_, (key, vault))) =
                    found.then(|| pending.remove(&event)).transpose()?.flatten()
                {
                    report.location_versions_corrected += 1;
                    let vault = vault.as_ref().map(|v| &v[..]);
                    out.push((Table::NfLocation, key, nf_location_value(version, vault)))?;
                }
            }
            Ok(pending.is_empty() || read >= rewrite_scan)
        })?;
    }
    report.location_scan_versions = read;
    report.location_versions_unverifiable += pending.len();
    pending.clear()?;
    out.flush()?;
    Ok(())
}
