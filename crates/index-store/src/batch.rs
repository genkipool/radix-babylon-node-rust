//! What a stretch of the ledger writes, built without touching the database.

/// The tables (one RocksDB column family each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    /// entity (30 bytes) ‖ state version (8, big-endian) → nothing: the transactions that
    /// changed an entity's balances, in ledger order.
    EntityTx,
    /// state version (8, big-endian) → fee paid ‖ tip paid (attos, 24 bytes little-endian each).
    TxFee,
    /// vault (30 bytes) → its balance after the last transaction that wrote it (attos, 24 bytes
    /// little-endian) ‖ that transaction's state version (8, big-endian): the Gateway's
    /// `last_updated_at_state_version`. See [`vault_balance_value`].
    VaultBalance,
    /// owner (30) ‖ resource (30) ‖ vault (30) → the state version the vault was created at
    /// (8, big-endian) ‖ its place among the vaults that transaction created (4): which vaults
    /// hold what for whom, and the Gateway's "first seen" order. See [`entity_vault_value`].
    EntityVault,
    /// node (30) → parent node (30) ‖ partition (1): who owns each node.
    Parent,
    /// vault (30) → resource (30).
    VaultResource,
    /// `epoch_start` → state version (8 bytes, big-endian) ‖ state, transaction and receipt roots
    /// (32 each): where stream verification restarts after a restart.
    Checkpoint,
    /// state version (8, big-endian) of a round update → epoch (8) ‖ round (8) ‖ proposer
    /// timestamp in ms (8, signed), big-endian: every round the index has taken, so an earlier
    /// version's ledger state can be told (the last row at or before it).
    Round,
    /// non-fungible vault (30) ‖ id (its SBOR, as the vault's id index keys it) → the state
    /// version the id first entered that vault (8, big-endian) ‖ its place among the ids first
    /// seen in that transaction (4) ‖ whether the vault holds it now (1). An id that leaves
    /// keeps its row, and its place when it comes back, as the Gateway's vault entry
    /// definitions do. See [`nf_entry_value`].
    NfEntry,
    /// non-fungible vault (30) ‖ first-seen version (8) ‖ place (4) → held (1) ‖ id: a vault's
    /// ids in the Gateway's order (newest first, read backwards). See [`nf_order_key`].
    NfOrder,
    /// vault (30) ‖ state version (8, big-endian) → its balance after that transaction (attos,
    /// 24 bytes little-endian), or nothing when the transaction deleted it: each vault's
    /// balances over time, for reads at an earlier version. A seed writes each vault's balance
    /// at its last write. See [`vault_history_key`].
    VaultHistory,
    /// state version (8, big-endian) ‖ vault (30) → nothing: the `vault_history` rows the
    /// indexer wrote, by version, so the ones that fall out of the kept window are found
    /// without reading every vault. A seed's rows are not listed.
    HistoryByVersion,
    /// non-fungible resource (30) ‖ id (its SBOR, as the resource's data and the vaults key it)
    /// → where the id is: the state version it last entered a vault (8, big-endian) ‖ that
    /// vault (30), or the version it was burned at alone. See [`nf_location_value`].
    NfLocation,
    /// non-fungible resource (30) ‖ id (its SBOR) → the state version it was minted at (8,
    /// big-endian) ‖ its place among the ids that transaction minted, in the receipt's order
    /// (4). See [`nf_mint_value`].
    NfMint,
    /// non-fungible resource (30) ‖ mint version (8) ‖ place (4) ‖ id → how many ids the
    /// resource had minted with this one (8, big-endian): its ids in the Gateway's order
    /// (oldest first), and its total minted at any version (the last row at or before it).
    /// See [`nf_mint_order_key`].
    NfMintOrder,
    /// non-fungible resource (30) ‖ id (its SBOR) ‖ state version (8, big-endian) → the id's
    /// data after that transaction: 1 ‖ its payload (SBOR with its prefix), or 0 when the
    /// entry was emptied (burned). See [`nf_data_key`] and [`nf_data_value`].
    NfData,
    /// node (30) ‖ schema hash (32) → the schema (`VersionedScryptoSchema` SBOR): the schemas
    /// nodes store, for the data types that name them.
    Schema,
    /// package (30) ‖ blueprint name ‖ 0 ‖ type name → the type's schema hash (32) ‖ its local
    /// type id (SBOR): the types blueprint interfaces name. See [`blueprint_type_key`].
    BlueprintType,
    /// non-fungible resource (30) → its data type (`GenericSubstitution` SBOR).
    NfDataType,
    /// non-fungible resource (30) → its id type (`NonFungibleIdType` SBOR).
    NfIdType,
    /// key-value store (30) ‖ key (its SBOR, prefix-free) ‖ state version (8, big-endian) → the
    /// entry after that transaction. See [`kv_entry_value`].
    KvEntry,
    /// key-value store (30) ‖ key → the version the key was first seen at (8) ‖ its place among
    /// that transaction's new keys (4); see [`MINT_PLACE_UNKNOWN`].
    KvKey,
    /// key-value store (30) ‖ first seen (8) ‖ place (4) ‖ key → empty: the store's keys in the
    /// order they were first seen.
    KvKeyOrder,
    /// key-value store (30) ‖ state version (8) → the store's count of entries holding a value
    /// after that transaction (8, big-endian).
    KvCount,
    /// key-value store (30) → its key and value types (`(GenericSubstitution,
    /// GenericSubstitution)` SBOR).
    KvType,
    /// global entity (30) ‖ metadata key (the name's SBOR, prefix-free) ‖ state version (8,
    /// big-endian) → the entry after that transaction: a [`kv_entry_value`] holding the
    /// `MetadataValue` SBOR (without its version wrapper).
    MetadataEntry,
    /// global entity (30) ‖ metadata key → the version the key was first seen at (8) ‖ its
    /// place among that transaction's new keys (4): the Gateway's entry definition.
    MetadataKey,
    /// global entity (30) ‖ first seen (8) ‖ place (4) ‖ metadata key → empty: the entity's
    /// keys in the order they were first seen (the Gateway's definition order).
    MetadataKeyOrder,
    /// global entity (30) ‖ state version (8) → the entity's count of metadata entries holding
    /// a value after that transaction (8, big-endian): the Gateway's totals excluding deleted.
    MetadataCount,
    /// global entity (30) → the state version it was created at (8, big-endian): which
    /// entities exist at a version (the Gateway's entity lookup). A seed dates an entity by
    /// its `TypeInfo`'s leaf, written when it was created.
    GlobalEntity,
    /// global entity (30) ‖ partition (1) ‖ substate key (a field's index, or a map key's
    /// SBOR) ‖ state version (8, big-endian) → the substate as stored after that transaction,
    /// or nothing when it was deleted: the substates entity details read (see
    /// `radixd_ingest::kept`). A seed writes each at its leaf's version. See [`substate_key`].
    Substate,
    /// account (30) ‖ resource (its `ResourceAddress` SBOR) → the state version of the
    /// preference's last write (8, big-endian) ‖ its place among that transaction's writes to
    /// accounts' preferences (4); see [`MINT_PLACE_UNKNOWN`]. Values in
    /// [`Table::ResourcePreferenceEntry`].
    ResourcePreference,
    /// account (30) ‖ write version (8) ‖ place (4) ‖ resource → empty: every write to an
    /// account's resource preferences, the Gateway's order (its last write first, read
    /// backwards; an earlier write of the same resource is passed over).
    ResourcePreferenceOrder,
    /// account (30) ‖ resource ‖ state version (8, big-endian) → the entry after that
    /// transaction: a [`kv_entry_value`] holding the `ResourcePreference` SBOR (without its
    /// version wrapper).
    ResourcePreferenceEntry,
    /// account (30) ‖ badge (its `ResourceOrNonFungible` SBOR) → as
    /// [`Table::ResourcePreference`], for the account's authorized depositors.
    AuthorizedDepositor,
    /// account (30) ‖ write version (8) ‖ place (4) ‖ badge → empty: as
    /// [`Table::ResourcePreferenceOrder`].
    AuthorizedDepositorOrder,
    /// account (30) ‖ badge ‖ state version (8) → the entry after that transaction (a
    /// [`kv_entry_value`] holding `()`).
    AuthorizedDepositorEntry,
    /// locker (30) ‖ account (30) → the state version of the account's first claim in the
    /// locker (8, big-endian) ‖ the key-value store holding its vaults (30): the Gateway's
    /// `account_locker_entry_definition`.
    LockerEntry,
    /// node (30): a locker entry's key-value store or one of its vaults → locker (30) ‖
    /// account (30).
    LockerOf,
    /// locker (30) ‖ account (30) ‖ state version (8) ‖ place among that transaction's writes
    /// to lockers' vaults (4) → resource (30) ‖ vault (30): every write of a vault into a locker
    /// entry, the Gateway's `account_locker_entry_resource_vault_definition` (newest first,
    /// read backwards).
    LockerVault,
    /// locker (30) ‖ account (30) ‖ state version (8) → empty: the versions that wrote the
    /// entry's vaults or changed their balances, the Gateway's
    /// `account_locker_entry_touch_history`.
    LockerTouch,
    /// package (30) ‖ state version (8) ‖ place (4) → the blueprint's key (`BlueprintVersionKey`
    /// SBOR): the blueprints each transaction wrote (definition, dependencies, royalties or
    /// auth template), in the order the receipt first names them. The Gateway's
    /// `package_blueprint_aggregate_history` puts each one first, in that order, so the page
    /// lists them by their last write, newest first, and backwards within a transaction.
    PackageBlueprintTouch,
    /// package (30) ‖ state version (8) ‖ place (4) → code hash (32) ‖ deleted (1): the code
    /// hashes each transaction wrote (VM type or original code), in the order the receipt first
    /// names them (`radixd_ingest::code_touches`). The Gateway's
    /// `package_code_aggregate_history` puts each one first, in that order, and drops a deleted
    /// one, so the page lists them by their last write, newest first.
    PackageCodeTouch,
    /// code hash (32) → original code: each code once, whatever packages hold it (the hash is
    /// the code's). The Gateway's `package_code_history.code`.
    PackageCode,
}

impl Table {
    pub const ALL: [Self; 44] = [
        Self::EntityTx,
        Self::TxFee,
        Self::VaultBalance,
        Self::EntityVault,
        Self::Parent,
        Self::VaultResource,
        Self::Checkpoint,
        Self::Round,
        Self::NfEntry,
        Self::NfOrder,
        Self::VaultHistory,
        Self::HistoryByVersion,
        Self::NfLocation,
        Self::NfMint,
        Self::NfMintOrder,
        Self::NfData,
        Self::Schema,
        Self::BlueprintType,
        Self::NfDataType,
        Self::NfIdType,
        Self::KvEntry,
        Self::KvKey,
        Self::KvKeyOrder,
        Self::KvCount,
        Self::KvType,
        Self::MetadataEntry,
        Self::MetadataKey,
        Self::MetadataKeyOrder,
        Self::MetadataCount,
        Self::GlobalEntity,
        Self::Substate,
        Self::ResourcePreference,
        Self::ResourcePreferenceOrder,
        Self::ResourcePreferenceEntry,
        Self::AuthorizedDepositor,
        Self::AuthorizedDepositorOrder,
        Self::AuthorizedDepositorEntry,
        Self::LockerEntry,
        Self::LockerOf,
        Self::LockerVault,
        Self::LockerTouch,
        Self::PackageBlueprintTouch,
        Self::PackageCodeTouch,
        Self::PackageCode,
    ];

    /// The column family's name.
    #[must_use]
    pub const fn cf_name(self) -> &'static str {
        match self {
            Self::EntityTx => "entity_tx",
            Self::TxFee => "tx_fee",
            Self::VaultBalance => "vault_balance",
            Self::EntityVault => "entity_vault",
            Self::Parent => "parent",
            Self::VaultResource => "vault_resource",
            Self::Checkpoint => "checkpoint",
            Self::Round => "round",
            Self::NfEntry => "nf_entry",
            Self::NfOrder => "nf_order",
            Self::VaultHistory => "vault_history",
            Self::HistoryByVersion => "history_by_version",
            Self::NfLocation => "nf_location",
            Self::NfMint => "nf_mint",
            Self::NfMintOrder => "nf_mint_order",
            Self::NfData => "nf_data",
            Self::Schema => "schema",
            Self::BlueprintType => "blueprint_type",
            Self::NfDataType => "nf_data_type",
            Self::NfIdType => "nf_id_type",
            Self::KvEntry => "kv_entry",
            Self::KvKey => "kv_key",
            Self::KvKeyOrder => "kv_key_order",
            Self::KvCount => "kv_count",
            Self::KvType => "kv_type",
            Self::MetadataEntry => "metadata_entry",
            Self::MetadataKey => "metadata_key",
            Self::MetadataKeyOrder => "metadata_key_order",
            Self::MetadataCount => "metadata_count",
            Self::GlobalEntity => "global_entity",
            Self::Substate => "substate",
            Self::ResourcePreference => "resource_preference",
            Self::ResourcePreferenceOrder => "resource_preference_order",
            Self::ResourcePreferenceEntry => "resource_preference_entry",
            Self::AuthorizedDepositor => "authorized_depositor",
            Self::AuthorizedDepositorOrder => "authorized_depositor_order",
            Self::AuthorizedDepositorEntry => "authorized_depositor_entry",
            Self::LockerEntry => "locker_entry",
            Self::LockerOf => "locker_of",
            Self::LockerVault => "locker_vault",
            Self::LockerTouch => "locker_touch",
            Self::PackageBlueprintTouch => "package_blueprint_touch",
            Self::PackageCodeTouch => "package_code_touch",
            Self::PackageCode => "package_code",
        }
    }
}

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

    #[must_use]
    pub const fn first(&self) -> u64 {
        self.first
    }

    #[must_use]
    pub const fn last(&self) -> u64 {
        self.last
    }

    #[must_use]
    pub fn puts(&self) -> &[(Table, Vec<u8>, Vec<u8>)] {
        &self.puts
    }

    #[must_use]
    pub fn deletes(&self) -> &[(Table, Vec<u8>)] {
        &self.deletes
    }

    /// Number of writes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.puts.len() + self.deletes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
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

/// A `vault_history` key: the vault ‖ the version its balance was written at.
#[must_use]
pub fn vault_history_key(vault: &[u8], version: u64) -> Vec<u8> {
    [vault, &version.to_be_bytes()].concat()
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

/// An `nf_mint` value: minted at `version`, `place` among that transaction's mints.
#[must_use]
pub fn nf_mint_value(version: u64, place: u32) -> Vec<u8> {
    [&version.to_be_bytes()[..], &place.to_be_bytes()].concat()
}

/// An `nf_mint` value back into (version, place); `None` when malformed.
#[must_use]
pub fn decode_nf_mint(value: &[u8]) -> Option<(u64, u32)> {
    let (version, place) = value.split_first_chunk::<8>()?;
    let place: [u8; 4] = place.try_into().ok()?;
    Some((u64::from_be_bytes(*version), u32::from_be_bytes(place)))
}

/// An `nf_mint_order` key: the resource ‖ the mint version ‖ the place ‖ the id.
#[must_use]
pub fn nf_mint_order_key(resource: &[u8], version: u64, place: u32, id: &[u8]) -> Vec<u8> {
    [resource, &version.to_be_bytes(), &place.to_be_bytes(), id].concat()
}

/// An `nf_mint_order` key back into (resource, version, place, id); `None` when malformed.
#[must_use]
pub fn decode_nf_mint_order_key(key: &[u8]) -> Option<([u8; 30], u64, u32, &[u8])> {
    let (resource, rest) = key.split_first_chunk::<30>()?;
    let (version, rest) = rest.split_first_chunk::<8>()?;
    let (place, id) = rest.split_first_chunk::<4>()?;
    Some((
        *resource,
        u64::from_be_bytes(*version),
        u32::from_be_bytes(*place),
        id,
    ))
}

/// An `nf_data` key: the resource ‖ the id ‖ the version the data was written at (ids are
/// prefix-free SBOR, so one id's rows never mix with another's).
#[must_use]
pub fn nf_data_key(resource: &[u8], id: &[u8], version: u64) -> Vec<u8> {
    [resource, id, &version.to_be_bytes()].concat()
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
pub fn package_blueprint_touch_key(package: &[u8], version: u64, place: u32) -> Vec<u8> {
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

/// A mint whose receipt is not there to tell its place among that transaction's mints.
pub const MINT_PLACE_UNKNOWN: u32 = u32::MAX;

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

/// A [`Table::Substate`] key: `node ‖ partition ‖ key ‖ version`.
#[must_use]
pub fn substate_key(node: &[u8], partition: u8, key: &[u8], version: u64) -> Vec<u8> {
    [node, &[partition], key, &version.to_be_bytes()].concat()
}
