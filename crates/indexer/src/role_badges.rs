//! The badges entities' access rules ask for, as the Gateway's `EntitiesByRoleRequirementProcessor`
//! keeps them: one row for each entity and badge, from the first rule that asked, for good.

use radixd_index_store::{Rows, decode_role_badge_order_key};

use super::*;

/// What a stretch learned of badges, by their SBOR.
#[derive(Default)]
pub(super) struct Badges {
    /// The badge and entity pairs first seen in it.
    seen: HashSet<Vec<u8>>,
    /// How many entities have asked for each badge after it so far.
    counts: HashMap<Vec<u8>, u64>,
}

impl StretchState<'_> {
    /// How many entities have asked for `badge` before the next one: this stretch's count, or the
    /// one on the badge's last row.
    fn asked_for(&self, badge: &[u8], version: u64) -> Result<u64, IndexError> {
        if let Some(count) = self.badges.counts.get(badge) {
            return Ok(*count);
        }
        let last = self
            .store
            .scan_prefix_rev(Table::RoleBadgeOrder, badge, None, 1)
            .map_err(bad(version))?;
        let Some((key, value)) = last.first() else {
            return Ok(0);
        };
        decode_role_badge_order_key(key)
            .filter(|(of, ..)| *of == badge)
            .and_then(|_| decode_u64_value(value))
            .ok_or_else(|| {
                IndexError::Store(
                    version,
                    format!("malformed {:?} row", Table::RoleBadgeOrder),
                )
            })
    }
}

/// The badges (their SBOR) the access rules one transaction writes name, each with the entity that
/// asks for it, in the order that places them in its version.
///
/// # Errors
/// [`IndexError::Substate`] for a rule that does not decode.
pub fn named_badges(
    version: u64,
    receipt: &LedgerTransactionReceipt,
) -> Result<Vec<(Vec<u8>, NodeId)>, IndexError> {
    let refused = |what: String| IndexError::Substate(version, what);
    let named = radixd_ingest::role_badges(receipt).map_err(|_| refused("access rule".into()))?;
    let encoded = named.into_iter().map(|(entity, badge)| {
        let badge = scrypto_encode(&badge).map_err(|e| refused(format!("badge: {e:?}")))?;
        Ok((badge, entity))
    });
    encoded.collect()
}

/// The entities one transaction's access rules name badges for, first seen with them (none
/// unless the index holds them from genesis).
pub(super) fn index_role_badges(
    batch: &mut Batch,
    version: u64,
    receipt: &LedgerTransactionReceipt,
    entries: &mut StretchState<'_>,
) -> Result<(), IndexError> {
    if !entries.badges_known {
        return Ok(());
    }
    let named = named_badges(version, receipt)?;
    for (place, (badge, entity)) in (0u32..).zip(named) {
        let pair = [&badge[..], entity.as_bytes()].concat();
        if entries.key_known(&entries.badges.seen, Table::RoleBadge, &pair, version)? {
            continue;
        }
        let count = entries.asked_for(&badge, version)? + 1;
        batch.put(
            Table::RoleBadge,
            pair.clone(),
            first_seen_value(version, place),
        );
        batch.put(
            Table::RoleBadgeOrder,
            first_seen_order_key(&badge, version, place, entity.as_bytes()),
            u64_value(count),
        );
        entries.badges.seen.insert(pair);
        entries.badges.counts.insert(badge, count);
    }
    Ok(())
}

#[cfg(test)]
#[path = "role_badges_tests.rs"]
mod tests;
