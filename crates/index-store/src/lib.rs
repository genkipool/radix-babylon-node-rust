//! The indexer's tables in RocksDB. A [`Batch`] holds everything one stretch of the ledger
//! changes, and is written in one atomic RocksDB write together with the cursor; every write is
//! absolute (a key set to a value, never "add to"), so replaying a stretch leaves the tables
//! identical, and a stretch already behind the cursor is skipped.
#![warn(missing_docs)]

mod batch;
mod rows;
mod seeker;
mod store;

pub use batch::{
    BADGES_FROM_GENESIS, Batch, CREATION_ORDER_UNKNOWN, EPOCHS_PER_ROW, HOLDERS_KNOWN, HolderPlace,
    Holding, IMPLICIT_FROM_GENESIS, MARKERS_FROM, Marker, PLACE_UNKNOWN, ROUNDS_FROM, SEEDED_AT,
    SUPPLY_KNOWN, StandsFor, Table, UPTIME_FROM, Uptime, UptimeRow, VaultEvent, blueprint_type_key,
    blueprint_type_value, code_touch_value, decode_blueprint_type, decode_code_touch,
    decode_entity_vault, decode_entity_vault_key, decode_first_seen, decode_first_seen_order_key,
    decode_history_by_version_key, decode_holder_order_key, decode_holding, decode_implicit_badge,
    decode_kv_entry, decode_locker_entry, decode_locker_vault_key, decode_locker_vault_value,
    decode_marker_version, decode_nf_data, decode_nf_entry, decode_nf_location,
    decode_nf_order_value, decode_node_entry_key, decode_package_touch_key, decode_parent,
    decode_role_badge_key, decode_role_badge_order_key, decode_subintent, decode_substate_key,
    decode_u64_value, decode_uptime_key, decode_vault_balance, decode_version_key,
    decode_versioned_key, entity_vault_key, entity_vault_value, first_seen_order_key,
    first_seen_value, history_by_version_key, holder_order_key, holding_key, holding_value,
    implicit_badge_key, implicit_badge_value, kv_entry_value, locker_entry_value, locker_vault_key,
    locker_vault_value, map_entry_key, marker_key, marker_prefix, nf_data_value, nf_entry_value,
    nf_location_value, nf_order_key, nf_order_value, node_entry_key, package_touch_key,
    parent_value, schema_row_key, split_versioned_key, subintent_value, substate_key,
    substate_prefix, tx_fee_value, u64_value, uptime_key, uptime_row_of, vault_balance_value,
    version_key, versioned_key,
};
pub use rows::{Row, Rows, View};
pub use seeker::Seeker;
pub use store::{Applied, Store, StoreError};
