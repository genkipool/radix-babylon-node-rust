//! The seed's bounded reader and writer: a table walked `PIECE` rows at a time, and rows
//! written in atomic chunks of at most `CHUNK` rows or `CHUNK_BYTES` bytes.

use radixd_index_store::{Rows, Store, StoreError, Table};

use crate::SeedFailure;
use crate::rules::SeedRow;

/// Rows written per atomic seed write.
pub(crate) const CHUNK: usize = 50_000;

/// Bytes of keys and values held before they are written: ids' data can be kilobytes each.
pub(crate) const CHUNK_BYTES: usize = 32 << 20;

/// Rows a whole-table pass holds at once (vault balances, locations, creation places): the
/// pass's memory stays bounded however many rows mainnet has.
pub(crate) const PIECE: usize = 1_000_000;

/// A table's rows in key order, `PIECE` at a time.
pub(crate) struct Pieces<'a> {
    pub(crate) store: &'a Store,
    pub(crate) table: Table,
    pub(crate) from: Option<Vec<u8>>,
    pub(crate) size: usize,
}

impl Iterator for Pieces<'_> {
    type Item = Result<Vec<radixd_index_store::Row>, SeedFailure>;

    fn next(&mut self) -> Option<Self::Item> {
        let from = self.from.take()?;
        match self.store.rows_from(self.table, &from, self.size) {
            Err(e) => Some(Err(e.into())),
            Ok(rows) if rows.is_empty() => None,
            Ok(rows) => {
                if rows.len() == self.size {
                    // The smallest key after the piece's last.
                    self.from = rows.last().map(|(k, _)| [&k[..], &[0]].concat());
                }
                Some(Ok(rows))
            }
        }
    }
}

pub(crate) fn pieces(store: &Store, table: Table) -> Pieces<'_> {
    Pieces {
        store,
        table,
        from: Some(Vec::new()),
        size: PIECE,
    }
}

/// Rows written `CHUNK` at a time, or sooner once they hold `CHUNK_BYTES`.
pub(crate) struct Chunked<'a> {
    store: &'a Store,
    rows: Vec<SeedRow>,
    bytes: usize,
}

impl<'a> Chunked<'a> {
    pub(crate) fn new(store: &'a Store) -> Self {
        Chunked {
            store,
            rows: Vec::with_capacity(CHUNK),
            bytes: 0,
        }
    }

    pub(crate) fn push(&mut self, row: SeedRow) -> Result<(), StoreError> {
        self.bytes += row.1.len() + row.2.len();
        self.rows.push(row);
        if self.rows.len() >= CHUNK || self.bytes >= CHUNK_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    pub(crate) fn flush(&mut self) -> Result<(), StoreError> {
        if !self.rows.is_empty() {
            self.store.seed(&self.rows)?;
            self.rows.clear();
            self.bytes = 0;
        }
        Ok(())
    }
}
