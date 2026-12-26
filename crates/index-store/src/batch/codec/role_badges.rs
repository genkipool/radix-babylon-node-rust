//! The rows of the badges that access rules ask for.

use super::split_sighting;

/// A `RoleBadgeOrder` key ([`super::first_seen_order_key`] of a badge and an entity) back into (badge,
/// version, place, entity); `None` when malformed.
#[must_use]
pub fn decode_role_badge_order_key(key: &[u8]) -> Option<(&[u8], u64, u32, [u8; 30])> {
    let (badge, rest) = key.split_at_checked(key.len().checked_sub(8 + 4 + 30)?)?;
    let (version, place, entity) = split_sighting(rest)?;
    Some((badge, version, place, entity.try_into().ok()?))
}

/// A `RoleBadge` key back into (badge, entity); `None` when malformed.
#[must_use]
pub fn decode_role_badge_key(key: &[u8]) -> Option<(&[u8], [u8; 30])> {
    let (badge, entity) = key.split_last_chunk::<30>()?;
    Some((badge, *entity))
}
