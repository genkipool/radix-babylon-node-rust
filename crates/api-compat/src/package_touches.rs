//! What a package's rows in `package_blueprint_touch` and `package_code_touch` say at a version.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::hash::Hash;

use radix_common::prelude::NodeId;
use radixd_index_store::{Rows, Table, View, decode_package_touch_key};

use crate::nf_data::DataError;

/// Each item of `package` that `table` names at or before `at`, with what its last row says of
/// it: in the Gateway's order, newest last write first, and within a transaction from the last
/// named to the first. `item` splits a row's value into the item and what it says.
///
/// # Errors
/// The store's, or a malformed row.
pub(crate) fn last_touches<K: Eq + Hash, V>(
    store: &View<'_>,
    (table, package): (Table, &NodeId),
    at: u64,
    item: impl Fn(&[u8]) -> Option<(K, V)>,
) -> Result<Vec<(K, V)>, DataError> {
    let mut last: HashMap<K, ((u64, u32), V)> = HashMap::new();
    for (row, value) in store.scan_prefix(table, package.as_bytes())? {
        let (_, version, place) = decode_package_touch_key(&row).ok_or(DataError::Malformed)?;
        if version > at {
            // Rows come in version order: none further is at or before `at`.
            break;
        }
        let (key, says) = item(&value).ok_or(DataError::Malformed)?;
        last.insert(key, ((version, place), says));
    }
    let mut items: Vec<_> = last.into_iter().collect();
    items.sort_by_key(|(_, (written, _))| Reverse(*written));
    Ok(items.into_iter().map(|(k, (_, says))| (k, says)).collect())
}
