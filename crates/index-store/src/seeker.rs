//! "The last row of a key at or before a version", for tables keyed prefix ‖ version (8,
//! big-endian), with or without a tail after the version.

use rocksdb::DB;

use crate::{Marker, Row, StoreError, decode_marker_version, marker_key, marker_prefix};

/// One table's reverse lookups over a single iterator: see [`crate::Rows::seeker`].
pub struct Seeker<'a>(pub(crate) rocksdb::DBRawIteratorWithThreadMode<'a, DB>);

impl std::fmt::Debug for Seeker<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seeker")
    }
}

impl Seeker<'_> {
    /// The row with the greatest key at or before `key`, if any: [`crate::Rows::last_at_or_before`].
    ///
    /// # Errors
    /// RocksDB's.
    pub fn last_at_or_before(&mut self, key: &[u8]) -> Result<Option<Row>, StoreError> {
        self.0.seek_for_prev(key);
        self.row()
    }

    /// The last row whose key is `prefix` ‖ a version at or before `at` (8, big-endian) ‖ any
    /// tail: (that version, its value). Of rows at the same version, the one with the greatest
    /// tail. `None` when there is none, or when the row found is not `prefix` ‖ at least 8 bytes.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn last_versioned(
        &mut self,
        prefix: &[u8],
        at: u64,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        let row = match versions_end(prefix, at) {
            Some(end) => self.last_below(&end)?,
            None => self.last()?,
        };
        Ok(row.and_then(|(key, value)| {
            let version = key.strip_prefix(prefix)?.first_chunk::<8>()?;
            Some((u64::from_be_bytes(*version), value))
        }))
    }

    /// The version nearest to `from`, itself included, of a transaction with `marker`: at or after
    /// it if `ascending`, else at or before it. Only for a [`crate::Table::TxMarker`] reader.
    ///
    /// # Errors
    /// RocksDB's.
    pub fn marked(
        &mut self,
        marker: Marker,
        from: u64,
        ascending: bool,
    ) -> Result<Option<u64>, StoreError> {
        let key = marker_key(marker, from);
        if ascending {
            self.0.seek(key);
        } else {
            self.0.seek_for_prev(key);
        }
        match self.0.key() {
            Some(found) => Ok(decode_marker_version(&marker_prefix(marker), found)),
            None => self.0.status().map(|()| None).map_err(StoreError::from),
        }
    }

    /// The row with the greatest key below `end` (not equal to it), if any.
    fn last_below(&mut self, end: &[u8]) -> Result<Option<Row>, StoreError> {
        self.0.seek_for_prev(end);
        if self.0.key() == Some(end) {
            self.0.prev();
        }
        self.row()
    }

    /// The table's last row, if any.
    fn last(&mut self) -> Result<Option<Row>, StoreError> {
        self.0.seek_to_last();
        self.row()
    }

    /// The row the iterator is at; `None` past either end.
    fn row(&self) -> Result<Option<Row>, StoreError> {
        match (self.0.key(), self.0.value()) {
            (Some(k), Some(v)) => Ok(Some((k.to_vec(), v.to_vec()))),
            _ => self.0.status().map(|()| None).map_err(StoreError::from),
        }
    }
}

/// The least key above every key `prefix` ‖ (a version at or before `at`) ‖ any tail; `None`
/// when no key is (only for `at` = `u64::MAX` with a prefix of only 0xff bytes).
fn versions_end(prefix: &[u8], at: u64) -> Option<Vec<u8>> {
    if let Some(next) = at.checked_add(1) {
        return Some([prefix, &next.to_be_bytes()].concat());
    }
    // Every key of the prefix: the prefix with its last byte below 0xff raised by one.
    let keep = prefix.iter().rposition(|b| *b != 0xff)?;
    let mut end = prefix[..=keep].to_vec();
    end[keep] += 1;
    Some(end)
}

#[cfg(test)]
#[path = "seeker_tests.rs"]
mod tests;
