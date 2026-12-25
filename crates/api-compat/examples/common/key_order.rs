//! The order an index holds an entity's keys in, for the labs that print it.

use radixd_index_store::{
    PLACE_UNKNOWN, Rows, Store, Table, decode_first_seen, decode_first_seen_order_key,
};

/// One key in the stored order.
pub(crate) struct OrderedKey {
    pub(crate) key: Vec<u8>,
    pub(crate) first_seen: u64,
    pub(crate) place: u32,
    /// `known`, or `unknown` when its first sighting was not found.
    pub(crate) known: &'static str,
}

/// `entity`'s keys in the `order` table, newest first, looked up in the `keys` table.
pub(crate) fn key_order(
    store: &Store,
    (order, keys): (Table, Table),
    entity: &[u8],
) -> Result<Vec<OrderedKey>, String> {
    let rows = store
        .scan_prefix_rev(order, entity, None, usize::MAX)
        .map_err(|e| format!("{e:?}"))?;
    let mut out = Vec::with_capacity(rows.len());
    for (row, _) in rows {
        let (_, first_seen, place, key) =
            decode_first_seen_order_key(&row).ok_or("a malformed order row")?;
        let stored = store
            .lookup(keys, &[entity, key].concat())
            .map_err(|e| format!("{e:?}"))?
            .and_then(|v| decode_first_seen(&v));
        out.push(OrderedKey {
            key: key.to_vec(),
            first_seen,
            place,
            known: match stored {
                Some((_, p)) if p != PLACE_UNKNOWN => "known",
                _ => "unknown",
            },
        });
    }
    Ok(out)
}
