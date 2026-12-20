//! "The last row of a key at or before a version", for tables keyed prefix ‖ version (8,
//! big-endian), with or without a tail after the version.

use super::{Row, Seeker, Store, StoreError};
use crate::Table;

impl Store {
    /// The last row of `prefix` at or before version `at`: (its version, its value). See
    /// [`Seeker::last_versioned`].
    ///
    /// # Errors
    /// RocksDB's.
    pub fn last_versioned(
        &self,
        table: Table,
        prefix: &[u8],
        at: u64,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        self.seeker(table).last_versioned(prefix, at)
    }
}

impl Seeker<'_> {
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
    pub(super) fn row(&self) -> Result<Option<Row>, StoreError> {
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
#[path = "store_versioned_tests.rs"]
mod tests;
