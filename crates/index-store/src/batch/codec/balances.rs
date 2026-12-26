//! The rows of what vaults hold, and of who holds each resource.

use super::{decode_u64_value, head, leading_version};

/// A `vault_balance` value: the balance in attos and the version that last wrote it.
#[must_use]
pub fn vault_balance_value(attos: [u8; 24], last_updated: u64) -> Vec<u8> {
    [&attos[..], &last_updated.to_be_bytes()].concat()
}

/// A `vault_balance` value back into (attos, last updated version); `None` when malformed.
#[must_use]
pub fn decode_vault_balance(value: &[u8]) -> Option<([u8; 24], u64)> {
    let (attos, version) = value.split_first_chunk::<24>()?;
    let version: [u8; 8] = version.try_into().ok()?;
    Some((*attos, u64::from_be_bytes(version)))
}

/// What a holder has of a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holding {
    /// How much, in attos (little-endian): the sum of its vaults of that resource.
    pub attos: [u8; 24],
    /// The version that last wrote one of those vaults.
    pub updated: u64,
    /// The version the holder's global entity was created at: its place among equal balances.
    pub created: u64,
}

/// A `Holding` key: holder (30) ‖ resource (30).
#[must_use]
pub fn holding_key(holder: &[u8], resource: &[u8]) -> Vec<u8> {
    [holder, resource].concat()
}

/// A `Holding` value: attos (24) ‖ last updated (8) ‖ created (8).
#[must_use]
pub fn holding_value(holding: &Holding) -> Vec<u8> {
    let (updated, created) = (holding.updated.to_be_bytes(), holding.created.to_be_bytes());
    [&holding.attos[..], &updated, &created].concat()
}

/// A [`holding_value`] back; `None` when malformed.
#[must_use]
pub fn decode_holding(value: &[u8]) -> Option<Holding> {
    let (attos, rest) = value.split_first_chunk::<24>()?;
    let (updated, created) = leading_version(rest)?;
    Some(Holding {
        attos: *attos,
        updated,
        created: decode_u64_value(created)?,
    })
}

/// An amount as `HolderOrder` keys hold it: big-endian with every bit turned, so the largest
/// comes first. Its own inverse but for the byte order.
fn largest_first(mut attos: [u8; 24]) -> [u8; 24] {
    attos.reverse();
    attos.map(|byte| !byte)
}

/// A `HolderOrder` key: resource (30) ‖ amount, largest first (24) ‖ created (8) ‖ holder (30).
#[must_use]
pub fn holder_order_key(resource: &[u8], attos: [u8; 24], created: u64, holder: &[u8]) -> Vec<u8> {
    let amount = largest_first(attos);
    [resource, &amount, &created.to_be_bytes(), holder].concat()
}

/// What a [`holder_order_key`] is made of: (resource, attos, created, holder).
pub type HolderPlace = ([u8; 30], [u8; 24], u64, [u8; 30]);

/// A [`holder_order_key`] back into its parts; `None` when malformed.
#[must_use]
pub fn decode_holder_order_key(key: &[u8]) -> Option<HolderPlace> {
    let (resource, rest) = head::<30>(key)?;
    let (amount, rest) = rest.split_first_chunk::<24>()?;
    let (created, holder) = leading_version(rest)?;
    let mut attos = amount.map(|byte| !byte);
    attos.reverse();
    Some((resource, attos, created, holder.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holdings_read_back_and_nothing_else_does() {
        let holding = Holding {
            attos: [7; 24],
            updated: 9,
            created: 3,
        };
        let value = holding_value(&holding);
        assert_eq!(decode_holding(&value), Some(holding));
        assert_eq!(decode_holding(&value[1..]), None);
        assert_eq!(decode_holding(&[&value[..], &[0]].concat()), None);
        assert_eq!(holding_key(&[1; 30], &[2; 30]), [[1; 30], [2; 30]].concat());
    }

    #[test]
    fn holders_sort_by_amount_downwards_then_age_then_address() {
        let attos = |n: i128| {
            let mut out = [0; 24];
            out[..16].copy_from_slice(&n.to_le_bytes());
            out
        };
        let rows = [
            (1 << 100, 9, [9; 30]),
            (256, 5, [1; 30]),
            (255, 2, [8; 30]),
            (255, 3, [1; 30]),
            (255, 3, [2; 30]),
            (1, 1, [0; 30]),
        ];
        let keys: Vec<_> = rows
            .iter()
            .map(|(n, created, holder)| holder_order_key(&[5; 30], attos(*n), *created, holder))
            .collect();
        assert!(keys.is_sorted());
        for (key, (n, created, holder)) in keys.iter().zip(rows) {
            let told = decode_holder_order_key(key);
            assert_eq!(told, Some(([5; 30], attos(n), created, holder)));
            assert_eq!(decode_holder_order_key(&key[..91]), None);
        }
        assert_eq!(decode_holder_order_key(&[5; 30]), None);
    }
}
