//! What the fuzz targets share: every decoder `ingest` runs on one substate's bytes.

use radix_common::prelude::NodeId;
use radixd_ingest as ingest;

/// Runs every byte-level decoder of `ingest` on `value`, the substate `key` of `node` holds.
/// Results are dropped: a target only looks for panics, overflows and runaway allocations.
pub fn all(node: &NodeId, key: &[u8], value: &[u8]) {
    let _ = ingest::fungible_vault_amount(node, value);
    let _ = ingest::vault_resource(node, value);
    let _ = ingest::owned_node(value);
    let _ = ingest::referenced_node(value);
    let _ = ingest::locker_claim(*node, key, value);
    let _ = ingest::unversioned(value);
    let _ = ingest::metadata_entry(value);
    let _ = ingest::metadata_key_name(key);
    let _ = ingest::is_burned_entry(value);
    let _ = ingest::object_info(value);
    let _ = ingest::data_type(value);
    let _ = ingest::kv_types(value);
    let _ = ingest::entry_value(value);
    let _ = ingest::schema_entry(value);
    let _ = ingest::blueprint_type(value, "fuzz");
    let _ = ingest::entry_payload(value);
    let _ = ingest::entry_parts(value);
    let _ = ingest::blueprint_types(value);
    let _ = ingest::blueprint_definition(value);
    let _ = ingest::id_type(value);
    let _ = ingest::code_hash_of_key(key);
    let _ = ingest::original_code(value);
    let _ = ingest::vm_type_name(value);
}
