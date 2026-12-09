//! The indexer's tables in RocksDB. A [`Batch`] holds everything one stretch of the ledger
//! changes, and is written in one atomic RocksDB write together with the cursor; every write is
//! absolute (a key set to a value, never "add to"), so replaying a stretch leaves the tables
//! identical, and a stretch already behind the cursor is skipped.

mod batch;
mod store;

pub use batch::{
    Batch, CREATION_ORDER_UNKNOWN, Table, decode_entity_vault, decode_nf_entry, decode_nf_location,
    decode_nf_order_value, decode_vault_balance, entity_vault_value, nf_entry_value,
    nf_location_value, nf_order_key, nf_order_value, vault_balance_value, vault_history_key,
};
pub use store::{Applied, Row, Store, StoreError};
