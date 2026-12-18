//! The indexer's tables in RocksDB. A [`Batch`] holds everything one stretch of the ledger
//! changes, and is written in one atomic RocksDB write together with the cursor; every write is
//! absolute (a key set to a value, never "add to"), so replaying a stretch leaves the tables
//! identical, and a stretch already behind the cursor is skipped.

mod batch;
mod store;

pub use batch::{
    Batch, CREATION_ORDER_UNKNOWN, MINT_PLACE_UNKNOWN, SUPPLY_FROM_GENESIS, Table,
    blueprint_type_key, decode_entity_vault, decode_kv_entry, decode_nf_data, decode_nf_entry,
    decode_nf_location, decode_nf_mint, decode_nf_mint_order_key, decode_nf_order_value,
    decode_vault_balance, entity_vault_value, kv_entry_value, nf_data_key, nf_data_value,
    nf_entry_value, nf_location_value, nf_mint_order_key, nf_mint_value, nf_order_key,
    nf_order_value, package_blueprint_touch_key, substate_key, vault_balance_value,
    vault_history_key,
};
pub use store::{Applied, MEMTABLE_BUDGET, Row, Seeker, Store, StoreError, WAL_BUDGET};
