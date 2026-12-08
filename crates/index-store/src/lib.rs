//! The indexer's tables in RocksDB. A [`Batch`] holds everything one stretch of the ledger
//! changes, and is written in one atomic RocksDB write together with the cursor; every write is
//! absolute (a key set to a value, never "add to"), so replaying a stretch leaves the tables
//! identical, and a stretch already behind the cursor is skipped.

mod batch;
mod store;

pub use batch::{Batch, Table};
pub use store::{Applied, Row, Store, StoreError};
