//! How each table's keys and values are laid out, and read back.

mod packages;
pub use packages::{
    blueprint_type_key, blueprint_type_value, code_touch_value, decode_blueprint_type,
    decode_code_touch, decode_package_touch_key, package_touch_key, schema_row_key,
};

mod markers;
pub use markers::{
    MARKERS_FROM, Marker, VaultEvent, decode_marker_version, marker_key, marker_prefix,
};

mod subintents;
pub use subintents::{decode_subintent, subintent_value};

/// The first `N` bytes (a node, a hash), and the rest; `None` when shorter.
fn head<const N: usize>(bytes: &[u8]) -> Option<([u8; N], &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<N>()?;
    Some((*head, rest))
}

/// The version (8, big-endian) that starts `bytes`, and the rest.
fn leading_version(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let (version, rest) = bytes.split_first_chunk::<8>()?;
    Some((u64::from_be_bytes(*version), rest))
}

/// A version (8, big-endian) ‖ what goes with it (a node, a hash).
fn version_then(version: u64, rest: &[u8]) -> Vec<u8> {
    [&version.to_be_bytes()[..], rest].concat()
}

/// [`version_then`] back into (version, node); `None` when malformed.
fn split_version_node(bytes: &[u8]) -> Option<(u64, [u8; 30])> {
    let (version, node) = leading_version(bytes)?;
    Some((version, node.try_into().ok()?))
}

/// The version and the place in its transaction (4, big-endian) that start `bytes`, and the
/// rest.
fn split_sighting(bytes: &[u8]) -> Option<(u64, u32, &[u8])> {
    let (version, rest) = leading_version(bytes)?;
    let (place, rest) = rest.split_first_chunk::<4>()?;
    Some((version, u32::from_be_bytes(*place), rest))
}

/// A `TxFee` value: the fee paid ‖ the tip paid, in attos.
#[must_use]
pub fn tx_fee_value(fee: [u8; 24], tip: [u8; 24]) -> Vec<u8> {
    [fee, tip].concat()
}

/// A `vault_balance` value: the balance in attos and the version that last wrote it.
#[must_use]
pub fn vault_balance_value(attos: [u8; 24], last_updated: u64) -> Vec<u8> {
    [&attos[..], &last_updated.to_be_bytes()].concat()
}

/// A `vault_balance` value back into (attos, last updated version); `None` when malformed.
#[must_use]
pub fn decode_vault_balance(value: &[u8]) -> Option<([u8; 24], u64)> {
    let (attos, version) = value.split_first_chunk::<24>()?;
    let version: [u8; 8] = version.try_into().ok()?;
    Some((*attos, u64::from_be_bytes(version)))
}

/// A versioned key: the prefix ‖ the version (8, big-endian). The layout of `VaultHistory`
/// (vault ‖ version), `EntityTx`, `LockerTouch`, `ResourceSupply` and the count tables.
#[must_use]
pub fn versioned_key(prefix: &[u8], version: u64) -> Vec<u8> {
    [prefix, &version.to_be_bytes()].concat()
}

/// The version of a [`versioned_key`] under `prefix`; `None` when the key is not exactly
/// `prefix` ‖ 8 bytes.
#[must_use]
pub fn decode_versioned_key(key: &[u8], prefix: &[u8]) -> Option<u64> {
    let version: [u8; 8] = key.strip_prefix(prefix)?.try_into().ok()?;
    Some(u64::from_be_bytes(version))
}

/// A versioned key back into (prefix, version); `None` when it is shorter than a version. For
/// the tables whose prefix has no fixed length ([`map_entry_key`]).
#[must_use]
pub fn split_versioned_key(key: &[u8]) -> Option<(&[u8], u64)> {
    let (prefix, version) = key.split_last_chunk::<8>()?;
    Some((prefix, u64::from_be_bytes(*version)))
}

/// A `Round` or `TxFee` key: the version (8, big-endian). Also where a version's rows start in
/// `HistoryByVersion`.
#[must_use]
pub fn version_key(version: u64) -> Vec<u8> {
    u64_value(version)
}

/// A [`version_key`] back; `None` when it is not 8 bytes.
#[must_use]
pub fn decode_version_key(key: &[u8]) -> Option<u64> {
    decode_u64_value(key)
}

/// A value that is one number (8, big-endian): a count (`KvCount`, `MetadataCount`,
/// `NfMintOrder`) or a version (`GlobalEntity`).
#[must_use]
pub fn u64_value(n: u64) -> Vec<u8> {
    n.to_be_bytes().to_vec()
}

/// A [`u64_value`] back; `None` when it is not 8 bytes.
#[must_use]
pub fn decode_u64_value(value: &[u8]) -> Option<u64> {
    value.try_into().ok().map(u64::from_be_bytes)
}

/// An `nf_location` value: in `vault` since `version`, or burned at `version` (`None`).
#[must_use]
pub fn nf_location_value(version: u64, vault: Option<&[u8]>) -> Vec<u8> {
    [&version.to_be_bytes()[..], vault.unwrap_or_default()].concat()
}

/// An `nf_location` value back into (version, vault; `None` when burned); `None` when
/// malformed.
#[must_use]
pub fn decode_nf_location(value: &[u8]) -> Option<(u64, Option<[u8; 30]>)> {
    let (version, vault) = leading_version(value)?;
    let vault = match vault.len() {
        0 => None,
        30 => Some(vault.try_into().ok()?),
        _ => return None,
    };
    Some((version, vault))
}

/// A first-sighting value: first seen at `version`, `place` among that transaction's (the `NfMint`,
/// `KvKey`, `MetadataKey`, account rule and locker first-seen rows).
#[must_use]
pub fn first_seen_value(version: u64, place: u32) -> Vec<u8> {
    [&version.to_be_bytes()[..], &place.to_be_bytes()].concat()
}

/// A first-sighting value back into (version, place); `None` when malformed.
#[must_use]
pub fn decode_first_seen(value: &[u8]) -> Option<(u64, u32)> {
    match split_sighting(value)? {
        (version, place, []) => Some((version, place)),
        _ => None,
    }
}

/// A first-sighting order key: the owner (resource, store or entity) ‖ the version it was first
/// seen at ‖ the place ‖ the key or id (`NfMintOrder`, `KvKeyOrder`, `MetadataKeyOrder`, …).
#[must_use]
pub fn first_seen_order_key(owner: &[u8], version: u64, place: u32, key: &[u8]) -> Vec<u8> {
    [owner, &version.to_be_bytes(), &place.to_be_bytes(), key].concat()
}

/// A first-sighting order key back into (owner, version, place, key); `None` when malformed.
#[must_use]
pub fn decode_first_seen_order_key(key: &[u8]) -> Option<([u8; 30], u64, u32, &[u8])> {
    let (owner, rest) = key.split_first_chunk::<30>()?;
    let (version, place, entry) = split_sighting(rest)?;
    Some((*owner, version, place, entry))
}

/// A versioned map entry key: the node ‖ the entry's key ‖ the version it was written at
/// (`NfData`, `KvEntry`, `MetadataEntry`, the account rule entries). Keys are prefix-free SBOR,
/// so one key's rows never mix with another's.
#[must_use]
pub fn map_entry_key(node: &[u8], key: &[u8], version: u64) -> Vec<u8> {
    [node, key, &version.to_be_bytes()].concat()
}

/// An `nf_data` value: the payload, or `None` when the entry was emptied.
#[must_use]
pub fn nf_data_value(payload: Option<&[u8]>) -> Vec<u8> {
    match payload {
        Some(p) => [&[1u8][..], p].concat(),
        None => vec![0],
    }
}

/// An `nf_data` value back: `Some(None)` for an emptied entry, `None` when malformed.
#[must_use]
pub fn decode_nf_data(value: &[u8]) -> Option<Option<&[u8]>> {
    match value.split_first()? {
        (1, payload) => Some(Some(payload)),
        (0, []) => Some(None),
        _ => None,
    }
}

/// A `kv_entry` value: a flags byte (1: holds a value, 2: locked), then the value.
#[must_use]
pub fn kv_entry_value(value: Option<&[u8]>, locked: bool) -> Vec<u8> {
    let flags = u8::from(value.is_some()) + 2 * u8::from(locked);
    [&[flags][..], value.unwrap_or_default()].concat()
}

/// A `kv_entry` value back: (value, locked); `None` when malformed.
#[must_use]
pub fn decode_kv_entry(bytes: &[u8]) -> Option<(Option<&[u8]>, bool)> {
    let (&flags, value) = bytes.split_first()?;
    let locked = flags & 2 != 0;
    match flags & !2 {
        1 => Some((Some(value), locked)),
        0 if value.is_empty() => Some((None, locked)),
        _ => None,
    }
}

/// The `checkpoint` key, empty value, set when `resource_supply` holds every resource's totals
/// from genesis: the index was filled from the first transaction, or a seed read every receipt
/// back to genesis. Without it supply rows are not written (a total from part of the ledger would
/// be wrong) and entity details read the supply from the resource's own state.
pub const SUPPLY_FROM_GENESIS: &[u8] = b"supply_from_genesis";

/// The `checkpoint` key that holds the version (8 bytes, big-endian) a seed took the state at.
/// The round row before it may start earlier, but what those earlier versions held is not known.
pub const SEEDED_AT: &[u8] = b"seeded_at";

/// A first sighting whose receipt is not there to tell its place among that transaction's.
pub const PLACE_UNKNOWN: u32 = u32::MAX;

/// A vault created in a transaction whose receipt is not there to tell its place.
pub const CREATION_ORDER_UNKNOWN: u32 = u32::MAX;

/// An `entity_vault` value: the version the vault was created at ‖ its place among the vaults
/// that transaction created, in the receipt's order (the Gateway breaks ties of first-seen
/// version by that order, the later first).
#[must_use]
pub fn entity_vault_value(created: u64, order: u32) -> Vec<u8> {
    first_seen_value(created, order)
}

/// An `entity_vault` value back into (creation version, place); `None` when malformed.
#[must_use]
pub fn decode_entity_vault(value: &[u8]) -> Option<(u64, u32)> {
    decode_first_seen(value)
}

/// An `nf_entry` value: first seen at `first_seen`, `place` among that transaction's, held now
/// or not.
#[must_use]
pub fn nf_entry_value(first_seen: u64, place: u32, held: bool) -> Vec<u8> {
    [
        &first_seen.to_be_bytes()[..],
        &place.to_be_bytes(),
        &[u8::from(held)],
    ]
    .concat()
}

/// An `nf_entry` value back into (first seen, place, held); `None` when malformed.
#[must_use]
pub fn decode_nf_entry(value: &[u8]) -> Option<(u64, u32, bool)> {
    match split_sighting(value)? {
        (first_seen, place, [held]) => Some((first_seen, place, *held != 0)),
        _ => None,
    }
}

/// An `nf_order` key.
#[must_use]
pub fn nf_order_key(vault: &[u8], first_seen: u64, place: u32) -> Vec<u8> {
    [vault, &first_seen.to_be_bytes(), &place.to_be_bytes()].concat()
}

/// An `nf_order` value: held or not, and the id's key.
#[must_use]
pub fn nf_order_value(held: bool, id_key: &[u8]) -> Vec<u8> {
    [&[u8::from(held)][..], id_key].concat()
}

/// An `nf_order` value back into (held, id key); `None` when empty.
#[must_use]
pub fn decode_nf_order_value(value: &[u8]) -> Option<(bool, &[u8])> {
    let (held, id) = value.split_first()?;
    Some((*held != 0, id))
}

/// A [`crate::Table::Substate`] key without its version: `node ‖ partition ‖ key` (an empty
/// `key` gives the whole partition's prefix).
#[must_use]
pub fn substate_prefix(node: &[u8], partition: u8, key: &[u8]) -> Vec<u8> {
    [node, &[partition], key].concat()
}

/// A [`crate::Table::Substate`] key: `node ‖ partition ‖ key ‖ version`.
#[must_use]
pub fn substate_key(node: &[u8], partition: u8, key: &[u8], version: u64) -> Vec<u8> {
    versioned_key(&substate_prefix(node, partition, key), version)
}

/// A `Substate` key back into (node, partition, key, version); `None` when malformed.
#[must_use]
pub fn decode_substate_key(row: &[u8]) -> Option<([u8; 30], u8, &[u8], u64)> {
    let (node, rest) = row.split_first_chunk::<30>()?;
    let (partition, rest) = rest.split_first()?;
    let (key, version) = split_versioned_key(rest)?;
    Some((*node, *partition, key, version))
}

/// A `Parent` value: the node's direct owner ‖ the partition it is owned from.
#[must_use]
pub fn parent_value(owner: &[u8], partition: u8) -> Vec<u8> {
    [owner, &[partition]].concat()
}

/// A `Parent` value back into (owner, partition); `None` when malformed.
#[must_use]
pub fn decode_parent(value: &[u8]) -> Option<([u8; 30], u8)> {
    let (partition, owner) = value.split_last()?;
    Some((owner.try_into().ok()?, *partition))
}

/// The key of one entry of a node's map, without a version: node ‖ the entry's key. `NfEntry`
/// (vault ‖ id), `NfMint` and `NfLocation` (resource ‖ id), and the first-seen key tables.
#[must_use]
pub fn node_entry_key(node: &[u8], key: &[u8]) -> Vec<u8> {
    [node, key].concat()
}

/// A [`node_entry_key`] back into (node, the entry's key); `None` when shorter than a node.
#[must_use]
pub fn decode_node_entry_key(row: &[u8]) -> Option<([u8; 30], &[u8])> {
    head(row)
}

/// An `EntityVault` key: the vault's global owner ‖ its resource ‖ the vault.
#[must_use]
pub fn entity_vault_key(owner: &[u8], resource: &[u8], vault: &[u8]) -> Vec<u8> {
    [owner, resource, vault].concat()
}

/// An `EntityVault` key back into (owner, resource, vault); `None` when malformed.
#[must_use]
pub fn decode_entity_vault_key(key: &[u8]) -> Option<([u8; 30], [u8; 30], [u8; 30])> {
    let (owner, rest) = head(key)?;
    let (resource, vault) = head(rest)?;
    Some((owner, resource, vault.try_into().ok()?))
}

/// A `HistoryByVersion` key: the version ‖ the vault written then.
#[must_use]
pub fn history_by_version_key(version: u64, vault: &[u8]) -> Vec<u8> {
    version_then(version, vault)
}

/// A `HistoryByVersion` key back into (version, vault); `None` when malformed.
#[must_use]
pub fn decode_history_by_version_key(key: &[u8]) -> Option<(u64, [u8; 30])> {
    split_version_node(key)
}

/// A `LockerEntry` value: the version of the account's first claim ‖ the key-value store
/// holding the entry's vaults.
#[must_use]
pub fn locker_entry_value(defined: u64, store: &[u8]) -> Vec<u8> {
    version_then(defined, store)
}

/// A `LockerEntry` value back into (defining version, store); `None` when malformed.
#[must_use]
pub fn decode_locker_entry(value: &[u8]) -> Option<(u64, [u8; 30])> {
    split_version_node(value)
}

/// A `LockerVault` key: the entry (locker ‖ account) ‖ the version ‖ the place among that
/// transaction's writes to lockers' vaults.
#[must_use]
pub fn locker_vault_key(entry: &[u8], version: u64, place: u32) -> Vec<u8> {
    [entry, &version.to_be_bytes(), &place.to_be_bytes()].concat()
}

/// A `LockerVault` key back into (entry, version, place); `None` when malformed.
#[must_use]
pub fn decode_locker_vault_key(key: &[u8]) -> Option<([u8; 60], u64, u32)> {
    let (entry, rest) = key.split_first_chunk::<60>()?;
    let (version, place) = decode_first_seen(rest)?;
    Some((*entry, version, place))
}

/// A `LockerVault` value: the resource ‖ the vault.
#[must_use]
pub fn locker_vault_value(resource: &[u8], vault: &[u8]) -> Vec<u8> {
    [resource, vault].concat()
}

/// A `LockerVault` value back into (resource, vault); `None` when malformed.
#[must_use]
pub fn decode_locker_vault_value(value: &[u8]) -> Option<([u8; 30], [u8; 30])> {
    let (resource, vault) = value.split_first_chunk::<30>()?;
    Some((*resource, vault.try_into().ok()?))
}

#[cfg(test)]
#[path = "codec_tests.rs"]
mod tests;
