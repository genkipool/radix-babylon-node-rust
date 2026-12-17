//! Dating each key-value and metadata entry: its last write and first sighting, from the
//! receipts and the state tree, and from creations where those are out of reach.

use super::*;

pub(super) fn kv_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(kv_writes(r)?
        .into_iter()
        .map(|w| ([w.store.as_bytes(), &w.key[..]].concat(), w.created))
        .collect())
}

pub(super) fn metadata_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    Ok(metadata_writes(r)?
        .into_iter()
        .map(|w| ([w.entity.as_bytes(), &w.key[..]].concat(), w.created))
        .collect())
}

/// One partition's writes to accounts' rules, each as a "creation" (see the module's notes).
fn rule_writes(r: &LedgerTransactionReceipt, partition: u8) -> Writes {
    Ok(account_rule_writes(r)?
        .into_iter()
        .filter(|w| w.partition == partition)
        .map(|w| ([w.account.as_bytes(), &w.key[..]].concat(), true))
        .collect())
}

pub(super) fn preference_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, RESOURCE_PREFERENCES_PARTITION)
}

pub(super) fn depositor_receipt_writes(r: &LedgerTransactionReceipt) -> Writes {
    rule_writes(r, AUTHORIZED_DEPOSITORS_PARTITION)
}

/// Node ‖ key → its place among a receipt's creating writes (`None`: not a creation).
type ReceiptWrites = HashMap<Vec<u8>, Option<u32>>;

/// One receipt's writes to `of`, node ‖ key → the write's place among the receipt's creating
/// writes (`None`: not a creation).
pub(super) fn receipt_writes(
    of: &Collection,
    receipt: &LedgerTransactionReceipt,
    version: u64,
) -> Result<ReceiptWrites, SeedFailure> {
    let writes = (of.writes)(receipt)
        .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
    let mut place = 0u32;
    let mut out = HashMap::with_capacity(writes.len());
    for (key, created) in writes {
        let created = created.then(|| {
            place += 1;
            place - 1
        });
        out.insert(key, created);
    }
    Ok(out)
}

/// Applies one receipt at `version` to an entry's dating: a write at or below its leaf is its
/// last real write if none was found yet, and a creation gives its first sighting.
pub(super) fn apply(dating: &mut Dating, version: u64, created: Option<u32>) {
    if version > dating.leaf {
        return;
    }
    if dating.last.is_none() {
        dating.last = Some(version);
    }
    if let Some(place) = created
        && dating.first.is_none()
    {
        dating.first = Some((version, place));
    }
}

impl Spill for Dating {
    /// leaf (8) ‖ last: 0, or 1 ‖ version (8) ‖ first: 0, or 1 ‖ version (8) ‖ place (4).
    fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.leaf.to_be_bytes().to_vec();
        match self.last {
            Some(last) => out.extend([&[1][..], &last.to_be_bytes()].concat()),
            None => out.push(0),
        }
        match self.first {
            Some((version, place)) => {
                out.extend([&[1][..], &version.to_be_bytes(), &place.to_be_bytes()].concat());
            }
            None => out.push(0),
        }
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let u64_at = |b: &[u8]| b.get(..8)?.try_into().ok().map(u64::from_be_bytes);
        let leaf = u64_at(bytes)?;
        let (last, rest) = match bytes.get(8)? {
            0 => (None, bytes.get(9..)?),
            1 => (Some(u64_at(bytes.get(9..)?)?), bytes.get(17..)?),
            _ => return None,
        };
        let first = match rest {
            [0] => None,
            [1, version @ .., p0, p1, p2, p3] if version.len() == 8 => {
                Some((u64_at(version)?, u32::from_be_bytes([*p0, *p1, *p2, *p3])))
            }
            _ => return None,
        };
        Some(Self { leaf, last, first })
    }
}

/// Tags of the dating step's pending maps in `seed_pending`: one per collection, then the
/// creations looked up for entries still undated.
const DATING_TAG: u8 = 10;
const BY_CREATION_TAG: u8 = 20;

/// One collection's entries still being dated, and what the seed did with it.
struct Dating1<'c, 's> {
    of: &'c Collection,
    pending: Pending<'s, Dating>,
    /// The newest pending leaf: where the scan back starts.
    top: Option<u64>,
    tally: Dated,
}

/// Checks every seeded entry of key-value stores, metadata and accounts' rules against the
/// receipts (see the module's notes) and writes its rows. The receipts read back are read once
/// for all.
pub(crate) fn verify_versions(
    node: &NodeDb,
    store: &Store,
    (rewrite_scan, threads): (u64, usize),
    budget: &Budget,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let collections = [
        &KV,
        &METADATA,
        &RESOURCE_PREFERENCES,
        &AUTHORIZED_DEPOSITORS,
    ];
    let mut all = Vec::with_capacity(collections.len());
    for (tag, of) in (DATING_TAG..).zip(collections) {
        let pending = Pending::new(store, budget, tag)?;
        all.push(settle_at_leaves(node, store, of, pending, &mut out)?);
    }
    let read = scan_back(node, rewrite_scan, threads, &mut all)?;
    for one in &mut all {
        one.tally.scan_versions = read;
        if one.of.metadata_rules {
            date_at_creation(node, store, budget, one)?;
        }
        let (of, tally) = (one.of, &mut one.tally);
        one.pending.drain(|key, dating| {
            let value = store.lookup(of.key, &key)?.ok_or_else(|| {
                SeedFailure::NodeLayout(format!("a {:?} row went missing", of.key))
            })?;
            write_entry(of, &key, &value, dating, &mut out, tally)
        })?;
    }
    let Ok([kv, metadata, preferences, depositors]) = <[_; 4]>::try_from(all) else {
        unreachable!("one dating per collection")
    };
    out.flush()?;
    report.kv_versions_confirmed += kv.tally.versions_confirmed;
    report.kv_versions_corrected += kv.tally.versions_corrected;
    report.kv_versions_unverifiable += kv.tally.versions_unverifiable;
    report.kv_first_seen_known += kv.tally.first_seen_known;
    report.kv_first_seen_unknown += kv.tally.first_seen_unknown;
    report.kv_scan_versions = read;
    let entries = (report.metadata.entries, report.metadata.counts);
    report.metadata = Dated {
        entries: entries.0,
        counts: entries.1,
        ..metadata.tally
    };
    for (dated, checked) in [
        (&mut report.resource_preferences, preferences.tally),
        (&mut report.authorized_depositors, depositors.tally),
    ] {
        *dated = Dated {
            entries: dated.entries,
            counts: 0,
            ..checked
        };
    }
    Ok(())
}

/// Each seeded entry of `of` checked against the receipt at its leaf's version: settled there
/// (its rows written), left to the scan back, or, when that receipt is gone, written as is (the
/// node prunes receipts from the oldest up: none older is left either).
fn settle_at_leaves<'c, 's>(
    node: &NodeDb,
    store: &Store,
    of: &'c Collection,
    pending: Pending<'s, Dating>,
    out: &mut Chunked<'_>,
) -> Result<Dating1<'c, 's>, SeedFailure> {
    let mut one = Dating1 {
        of,
        pending,
        top: None,
        tally: Dated::default(),
    };
    for piece in pieces(store, of.key) {
        let mut by_leaf: BTreeMap<u64, Vec<Row>> = BTreeMap::new();
        for (key, value) in piece? {
            let leaf = value
                .get(..8)
                .and_then(|v| <[u8; 8]>::try_from(v).ok())
                .map(u64::from_be_bytes)
                .ok_or_else(|| SeedFailure::NodeLayout(format!("a malformed {of:?} value")))?;
            by_leaf.entry(leaf).or_default().push((key, value));
        }
        for (leaf, entries) in by_leaf {
            let writes = match decoded_receipt(node, leaf)? {
                Some(receipt) => Some(receipt_writes(of, &receipt, leaf)?),
                None => None,
            };
            for (key, value) in entries {
                let mut dating = Dating {
                    leaf,
                    last: None,
                    first: None,
                };
                if let Some(created) = writes.as_ref().and_then(|w| w.get(&key)) {
                    apply(&mut dating, leaf, *created);
                }
                let settled = dating.last.is_some() && dating.first.is_some();
                if settled || writes.is_none() {
                    write_entry(of, &key, &value, dating, out, &mut one.tally)?;
                } else {
                    one.top = one.top.max(Some(leaf));
                    one.pending.insert(key, dating)?;
                }
            }
        }
    }
    Ok(one)
}

/// Reads receipts back from the newest pending leaf, within `rewrite_scan`, applying each to
/// every collection's pending entries; stops once all have their first sighting. `threads`
/// decode receipts at once (see [`Receipts::back_parallel`]); they are applied newest first, as
/// one thread would. Gives the receipts read.
///
/// [`Receipts::back_parallel`]: crate::node_db::Receipts::back_parallel
fn scan_back(
    node: &NodeDb,
    rewrite_scan: u64,
    threads: usize,
    all: &mut [Dating1<'_, '_>],
) -> Result<u64, SeedFailure> {
    let top = all.iter().filter_map(|one| one.top).max();
    let Some(top) = top.filter(|_| rewrite_scan > 0) else {
        return Ok(0);
    };
    let mut open: u64 = all.iter().map(|one| one.pending.len()).sum();
    let collections: Vec<&Collection> = all.iter().map(|one| one.of).collect();
    node.receipts().back_parallel(
        top,
        rewrite_scan,
        threads,
        |version, bytes| {
            let receipt = radixd_ledger_types::decode_receipt(bytes)
                .map_err(|e| SeedFailure::Rule(SeedError::Receipt(format!("{version}: {e:?}"))))?;
            let writes = collections
                .iter()
                .map(|of| receipt_writes(of, &receipt, version))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(writes.iter().any(|w| !w.is_empty()).then_some(writes))
        },
        |version, writes| {
            for (one, writes) in all.iter_mut().zip(writes) {
                if one.pending.is_empty() {
                    continue;
                }
                for (key, created) in writes {
                    let closed = one.pending.update(&key, |dating| {
                        let was_open = dating.first.is_none();
                        apply(dating, version, created);
                        was_open && dating.first.is_some()
                    })?;
                    if closed == Some(true) {
                        open -= 1;
                    }
                }
            }
            Ok(open == 0)
        },
    )
}

/// Pending entries of `one` still without a first sighting, looked for in the receipt that
/// created their entity (its `global_entity` row): see [`date_from_creations`].
fn date_at_creation(
    node: &NodeDb,
    store: &Store,
    budget: &Budget,
    one: &mut Dating1<'_, '_>,
) -> Result<(), SeedFailure> {
    let found = date_from_creations(
        one.of,
        &mut one.pending,
        Pending::new(store, budget, BY_CREATION_TAG)?,
        |entity| {
            store
                .lookup(Table::GlobalEntity, entity)?
                .map(|v| {
                    <[u8; 8]>::try_from(v.as_slice())
                        .map(u64::from_be_bytes)
                        .map_err(|_| {
                            SeedFailure::NodeLayout("a malformed global_entity value".into())
                        })
                })
                .transpose()
        },
        |version| decoded_receipt(node, version),
    )?;
    one.tally.first_seen_at_creation += found;
    Ok(())
}

/// Gives each pending entry without a first sighting the one its entity's creation receipt
/// holds, when that receipt (still kept, at or below the entry's leaf) creates the key: its
/// version and place. `created` gives an entity's creation version (the first 30 bytes of a
/// key), `receipt` a version's receipt. The entries to look up wait in `by_creation`, keyed by
/// creation version ‖ key, so the receipts are read in order and each at most twice (once for
/// the ones held in memory, once for the ones on disk). Gives how many were found.
pub(super) fn date_from_creations(
    of: &Collection,
    pending: &mut Pending<'_, Dating>,
    mut by_creation: Pending<'_, ()>,
    mut created: impl FnMut(&[u8]) -> Result<Option<u64>, SeedFailure>,
    mut receipt: impl FnMut(u64) -> Result<Option<LedgerTransactionReceipt>, SeedFailure>,
) -> Result<u64, SeedFailure> {
    pending.for_each(|key, dating| {
        if dating.first.is_some() {
            return Ok(());
        }
        let Some(entity) = key.get(..30) else {
            return Ok(());
        };
        match created(entity)? {
            Some(version) => by_creation.insert([&version.to_be_bytes()[..], key].concat(), ()),
            None => Ok(()),
        }
    })?;
    let mut found = 0u64;
    // The last receipt read (its version, and its writes unless it is pruned).
    let mut writes: Option<(u64, Option<ReceiptWrites>)> = None;
    by_creation.drain(|row, ()| {
        let (version, key) = row.split_at(8);
        let version = u64::from_be_bytes(version.try_into().unwrap_or_default());
        if writes.as_ref().is_none_or(|(at, _)| *at != version) {
            let read = match receipt(version)? {
                Some(r) => Some(receipt_writes(of, &r, version)?),
                None => None,
            };
            writes = Some((version, read));
        }
        let place = writes
            .as_ref()
            .and_then(|(_, w)| w.as_ref()?.get(key).copied().flatten());
        if let Some(place) = place {
            let dated = pending.update(key, |dating| {
                let dates = version <= dating.leaf;
                if dates {
                    dating.first = Some((version, place));
                }
                dates
            })?;
            if dated == Some(true) {
                found += 1;
            }
        }
        Ok(())
    })?;
    Ok(found)
}

#[cfg(test)]
#[path = "dating_tests.rs"]
mod tests;
