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

/// One receipt's writes to `of`, node ‖ key → the write's place among the receipt's creating
/// writes (`None`: not a creation).
pub(super) fn receipt_writes(
    of: &Collection,
    receipt: &LedgerTransactionReceipt,
    version: u64,
) -> Result<HashMap<Vec<u8>, Option<u32>>, SeedFailure> {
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

/// One collection's entries still being dated, and what the seed did with it.
struct Dating1<'c> {
    of: &'c Collection,
    pending: HashMap<Vec<u8>, Dating>,
    tally: Dated,
}

/// Checks every seeded entry of key-value stores, metadata and accounts' rules against the
/// receipts (see the module's notes) and writes its rows. The receipts read back are read once
/// for all.
pub(crate) fn verify_versions(
    node: &NodeDb,
    store: &Store,
    rewrite_scan: u64,
    threads: usize,
    report: &mut SeedReport,
) -> Result<(), SeedFailure> {
    let mut out = Chunked::new(store);
    let mut all = [
        settle_at_leaves(node, store, &KV, &mut out)?,
        settle_at_leaves(node, store, &METADATA, &mut out)?,
        settle_at_leaves(node, store, &RESOURCE_PREFERENCES, &mut out)?,
        settle_at_leaves(node, store, &AUTHORIZED_DEPOSITORS, &mut out)?,
    ];
    let read = scan_back(node, rewrite_scan, threads, &mut all)?;
    for one in &mut all {
        one.tally.scan_versions = read;
        if one.of.metadata_rules {
            date_at_creation(node, store, one)?;
        }
        for (key, dating) in std::mem::take(&mut one.pending) {
            let value = store.lookup(one.of.key, &key)?.ok_or_else(|| {
                SeedFailure::NodeLayout(format!("a {:?} row went missing", one.of.key))
            })?;
            write_entry(one.of, &key, &value, dating, &mut out, &mut one.tally)?;
        }
    }
    out.flush()?;
    let [kv, metadata, preferences, depositors] = all;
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
fn settle_at_leaves<'c>(
    node: &NodeDb,
    store: &Store,
    of: &'c Collection,
    out: &mut Chunked<'_>,
) -> Result<Dating1<'c>, SeedFailure> {
    let mut one = Dating1 {
        of,
        pending: HashMap::new(),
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
                    one.pending.insert(key, dating);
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
    all: &mut [Dating1<'_>],
) -> Result<u64, SeedFailure> {
    let top = all
        .iter()
        .flat_map(|one| one.pending.values().map(|d| d.leaf))
        .max();
    let Some(top) = top.filter(|_| rewrite_scan > 0) else {
        return Ok(0);
    };
    let mut open: usize = all.iter().map(|one| one.pending.len()).sum();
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
                    if let Some(dating) = one.pending.get_mut(&key) {
                        let was_open = dating.first.is_none();
                        apply(dating, version, created);
                        if was_open && dating.first.is_some() {
                            open -= 1;
                        }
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
    one: &mut Dating1<'_>,
) -> Result<(), SeedFailure> {
    let found = date_from_creations(
        one.of,
        &mut one.pending,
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
/// key), `receipt` a version's receipt; each receipt is read once. Gives how many were found.
pub(super) fn date_from_creations(
    of: &Collection,
    pending: &mut HashMap<Vec<u8>, Dating>,
    mut created: impl FnMut(&[u8]) -> Result<Option<u64>, SeedFailure>,
    mut receipt: impl FnMut(u64) -> Result<Option<LedgerTransactionReceipt>, SeedFailure>,
) -> Result<u64, SeedFailure> {
    let mut by_creation: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
    for (key, dating) in pending.iter() {
        if dating.first.is_some() {
            continue;
        }
        let Some(entity) = key.get(..30) else {
            continue;
        };
        if let Some(version) = created(entity)? {
            by_creation.entry(version).or_default().push(key.clone());
        }
    }
    let mut found = 0u64;
    for (version, keys) in by_creation {
        let Some(receipt) = receipt(version)? else {
            continue;
        };
        let writes = receipt_writes(of, &receipt, version)?;
        for key in keys {
            if let (Some(Some(place)), Some(dating)) = (writes.get(&key), pending.get_mut(&key))
                && version <= dating.leaf
            {
                dating.first = Some((version, *place));
                found += 1;
            }
        }
    }
    Ok(found)
}
