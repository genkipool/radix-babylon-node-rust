//! Dating each key-value and metadata entry: its last write and first sighting, from the
//! receipts and the state tree, and from creations where those are out of reach.

use std::collections::HashMap;

use radixd_index_store::{
    PLACE_UNKNOWN, decode_node_entry_key, first_seen_order_key, first_seen_value, versioned_key,
};
use radixd_ingest::storage_order_place;
use radixd_ledger_types::LedgerTransactionReceipt;

use super::collection::Collection;
use super::{Dated, HEAD};
use crate::SeedFailure;
use crate::chunked::Chunked;
use crate::pending::Spill;
use crate::rules::SeedError;

/// What is known of an entry while it is checked: its leaf's version, its last real write, and
/// its key's first sighting and place.
#[derive(Debug, Clone, Copy)]
pub(super) struct Dating {
    pub(super) leaf: u64,
    pub(super) last: Option<u64>,
    pub(super) first: Option<(u64, u32)>,
}

/// An entry's final rows: its first sighting in the key and order tables (its last known
/// write, place unknown, when no creation was found) and its value in the entry table at its
/// last write (the leaf's when none was found).
pub(super) fn write_entry(
    of: &Collection,
    key: &[u8],
    provisional: &[u8],
    dating: Dating,
    out: &mut Chunked<'_>,
    tally: &mut Dated,
) -> Result<(), SeedFailure> {
    let entry = provisional
        .get(HEAD..)
        .ok_or_else(|| SeedFailure::NodeLayout(format!("a malformed {:?} value", of.tables.key)))?;
    let last = match dating.last {
        Some(last) if last == dating.leaf => {
            tally.versions_confirmed += 1;
            last
        }
        Some(last) => {
            tally.versions_corrected += 1;
            last
        }
        None => {
            tally.versions_unverifiable += 1;
            dating.leaf
        }
    };
    let (first, place) = match dating.first {
        Some(first) => {
            tally.first_seen_known += 1;
            first
        }
        None => {
            tally.first_seen_unknown += 1;
            (last, PLACE_UNKNOWN)
        }
    };
    let (node, item) = decode_node_entry_key(key).ok_or_else(|| {
        SeedFailure::NodeLayout(format!("a {:?} key is not a node and a key", of.tables.key))
    })?;
    out.push((of.tables.key, key.to_vec(), first_seen_value(first, place)))?;
    out.push((
        of.tables.order,
        first_seen_order_key(
            &node,
            first,
            storage_order_place(
                if of.metadata_rules {
                    PLACE_UNKNOWN
                } else {
                    place
                },
                PLACE_UNKNOWN,
                item,
            ),
            item,
        ),
        Vec::new(),
    ))?;
    out.push((of.tables.entry, versioned_key(key, last), entry.to_vec()))?;
    Ok(())
}

/// Node ‖ key → its place among a receipt's creating writes (`None`: not a creation).
pub(super) type ReceiptWrites = HashMap<Vec<u8>, Option<u32>>;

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

#[cfg(test)]
#[path = "dating_tests.rs"]
mod tests;
