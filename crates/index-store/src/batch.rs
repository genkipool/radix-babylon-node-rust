//! What a stretch of the ledger writes, built without touching the database.

mod codec;
pub use codec::*;

mod table;
pub use table::Table;

/// The writes of the ledger versions `first..=last`, applied all or nothing with the cursor
/// moved to `last`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    first: u64,
    last: u64,
    puts: Vec<(Table, Vec<u8>, Vec<u8>)>,
    deletes: Vec<(Table, Vec<u8>)>,
    /// Every write in the order it was made: a put (`true`) or a delete, by its index in
    /// `puts` or `deletes`. The last write of a key wins, whichever kind it is.
    order: Vec<(bool, usize)>,
}

impl Batch {
    /// An empty batch for versions `first..=last` (`first <= last`; a batch covers at least one
    /// version).
    ///
    /// # Panics
    /// If `first > last`.
    #[must_use]
    pub fn new(first: u64, last: u64) -> Self {
        assert!(first <= last, "a batch covers {first}..={last}");
        Self {
            first,
            last,
            puts: Vec::new(),
            deletes: Vec::new(),
            order: Vec::new(),
        }
    }

    /// Sets a key (the last write of a key in the batch wins, a put or a delete).
    pub fn put(&mut self, table: Table, key: Vec<u8>, value: Vec<u8>) {
        self.order.push((true, self.puts.len()));
        self.puts.push((table, key, value));
    }

    /// Removes a key (the last write of a key in the batch wins, a put or a delete).
    pub fn delete(&mut self, table: Table, key: Vec<u8>) {
        self.order.push((false, self.deletes.len()));
        self.deletes.push((table, key));
    }

    /// Every write in the order it was made: `(table, key, Some(value))` for a put, `None` for
    /// a delete.
    pub fn in_order(&self) -> impl Iterator<Item = (Table, &[u8], Option<&[u8]>)> {
        self.order.iter().filter_map(|&(put, i)| {
            if put {
                self.puts
                    .get(i)
                    .map(|(t, k, v)| (*t, k.as_slice(), Some(v.as_slice())))
            } else {
                self.deletes.get(i).map(|(t, k)| (*t, k.as_slice(), None))
            }
        })
    }

    /// The first version the batch covers.
    #[must_use]
    pub const fn first(&self) -> u64 {
        self.first
    }

    /// The last version the batch covers.
    #[must_use]
    pub const fn last(&self) -> u64 {
        self.last
    }

    /// The rows to write: table, key and value, in the order they were put.
    #[must_use]
    pub fn puts(&self) -> &[(Table, Vec<u8>, Vec<u8>)] {
        &self.puts
    }

    /// The rows to delete: table and key.
    #[must_use]
    pub fn deletes(&self) -> &[(Table, Vec<u8>)] {
        &self.deletes
    }

    /// Number of writes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.puts.len() + self.deletes.len()
    }

    /// Whether it writes and deletes nothing (it still moves the cursor).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
