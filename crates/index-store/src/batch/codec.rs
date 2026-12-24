//! How each table's keys and values are laid out, and read back.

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

/// A value that is one number (8, big-endian): a count (`KvCount`, `MetadataCount`) or a
/// version (`GlobalEntity`).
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
    let (version, vault) = value.split_first_chunk::<8>()?;
    let vault = match vault.len() {
        0 => None,
        30 => Some(vault.try_into().ok()?),
        _ => return None,
    };
    Some((u64::from_be_bytes(*version), vault))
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
    let (version, place) = value.split_first_chunk::<8>()?;
    let place: [u8; 4] = place.try_into().ok()?;
    Some((u64::from_be_bytes(*version), u32::from_be_bytes(place)))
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
    let (version, rest) = rest.split_first_chunk::<8>()?;
    let (place, entry) = rest.split_first_chunk::<4>()?;
    Some((
        *owner,
        u64::from_be_bytes(*version),
        u32::from_be_bytes(*place),
        entry,
    ))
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
    let flags = u8::from(value.is_some()) | (u8::from(locked) << 1);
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

/// A `package_blueprint_touch` or `package_code_touch` key: the package ‖ the state version ‖
/// the place.
#[must_use]
pub fn package_touch_key(package: &[u8], version: u64, place: u32) -> Vec<u8> {
    [
        package,
        &version.to_be_bytes()[..],
        &place.to_be_bytes()[..],
    ]
    .concat()
}

/// A `blueprint_type` key: the package ‖ the blueprint's name ‖ 0 ‖ the type's name.
#[must_use]
pub fn blueprint_type_key(package: &[u8], blueprint: &str, type_name: &str) -> Vec<u8> {
    [package, blueprint.as_bytes(), &[0], type_name.as_bytes()].concat()
}

/// The `checkpoint` key, empty value, set when `resource_supply` holds every resource's totals
/// from genesis: the index was filled from the first transaction, or a seed read every receipt
/// back to genesis. Without it supply rows are not written (a total from part of the ledger would
/// be wrong) and entity details read the supply from the resource's own state.
pub const SUPPLY_FROM_GENESIS: &[u8] = b"supply_from_genesis";

/// A first sighting whose receipt is not there to tell its place among that transaction's.
pub const PLACE_UNKNOWN: u32 = u32::MAX;

/// A vault created in a transaction whose receipt is not there to tell its place.
pub const CREATION_ORDER_UNKNOWN: u32 = u32::MAX;

/// An `entity_vault` value: the version the vault was created at ‖ its place among the vaults
/// that transaction created, in the receipt's order (the Gateway breaks ties of first-seen
/// version by that order, the later first).
#[must_use]
pub fn entity_vault_value(created: u64, order: u32) -> Vec<u8> {
    [&created.to_be_bytes()[..], &order.to_be_bytes()].concat()
}

/// An `entity_vault` value back into (creation version, place); `None` when malformed.
#[must_use]
pub fn decode_entity_vault(value: &[u8]) -> Option<(u64, u32)> {
    let (created, order) = value.split_first_chunk::<8>()?;
    let order: [u8; 4] = order.try_into().ok()?;
    Some((u64::from_be_bytes(*created), u32::from_be_bytes(order)))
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
    let (first_seen, rest) = value.split_first_chunk::<8>()?;
    let (place, rest) = rest.split_first_chunk::<4>()?;
    let [held] = rest else {
        return None;
    };
    Some((
        u64::from_be_bytes(*first_seen),
        u32::from_be_bytes(*place),
        *held != 0,
    ))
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

/// A [`crate::Table::Substate`] key: `node ‖ partition ‖ key ‖ version`.
#[must_use]
pub fn substate_key(node: &[u8], partition: u8, key: &[u8], version: u64) -> Vec<u8> {
    [node, &[partition], key, &version.to_be_bytes()].concat()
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

/// A `LockerEntry` value: the version of the account's first claim ‖ the key-value store
/// holding the entry's vaults.
#[must_use]
pub fn locker_entry_value(defined: u64, store: &[u8]) -> Vec<u8> {
    [&defined.to_be_bytes()[..], store].concat()
}

/// A `LockerEntry` value back into (defining version, store); `None` when malformed.
#[must_use]
pub fn decode_locker_entry(value: &[u8]) -> Option<(u64, [u8; 30])> {
    let (defined, store) = value.split_first_chunk::<8>()?;
    Some((u64::from_be_bytes(*defined), store.try_into().ok()?))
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
    let (version, place) = rest.split_first_chunk::<8>()?;
    let place: [u8; 4] = place.try_into().ok()?;
    Some((
        *entry,
        u64::from_be_bytes(*version),
        u32::from_be_bytes(place),
    ))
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
