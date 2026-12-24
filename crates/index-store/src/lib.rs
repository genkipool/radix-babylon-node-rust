//! The indexer's tables in RocksDB. A [`Batch`] holds everything one stretch of the ledger
//! changes, and is written in one atomic RocksDB write together with the cursor; every write is
//! absolute (a key set to a value, never "add to"), so replaying a stretch leaves the tables
//! identical, and a stretch already behind the cursor is skipped.
#![warn(missing_docs)]

mod batch;
mod store;

pub use batch::{
    Batch, CREATION_ORDER_UNKNOWN, PLACE_UNKNOWN, SUPPLY_FROM_GENESIS, Table, blueprint_type_key,
    decode_entity_vault, decode_first_seen, decode_first_seen_order_key, decode_kv_entry,
    decode_locker_entry, decode_locker_vault_key, decode_locker_vault_value, decode_nf_data,
    decode_nf_entry, decode_nf_location, decode_nf_order_value, decode_parent, decode_u64_value,
    decode_vault_balance, decode_versioned_key, entity_vault_value, first_seen_order_key,
    first_seen_value, kv_entry_value, locker_entry_value, locker_vault_key, locker_vault_value,
    map_entry_key, nf_data_value, nf_entry_value, nf_location_value, nf_order_key, nf_order_value,
    package_touch_key, parent_value, substate_key, u64_value, vault_balance_value, versioned_key,
};
pub use store::{Applied, Row, Seeker, Store, StoreError};
