//! What a stretch of the ledger writes, built without touching the database.

mod codec;
pub use codec::{
    CREATION_ORDER_UNKNOWN, MARKERS_FROM, Marker, PLACE_UNKNOWN, ROUNDS_FROM, SEEDED_AT,
    SUPPLY_FROM_GENESIS, VaultEvent, blueprint_type_key, blueprint_type_value, code_touch_value,
    decode_blueprint_type, decode_code_touch, decode_entity_vault, decode_entity_vault_key,
    decode_first_seen, decode_first_seen_order_key, decode_history_by_version_key, decode_kv_entry,
    decode_locker_entry, decode_locker_vault_key, decode_locker_vault_value, decode_marker_version,
    decode_nf_data, decode_nf_entry, decode_nf_location, decode_nf_order_value,
    decode_node_entry_key, decode_package_touch_key, decode_parent, decode_subintent,
    decode_substate_key, decode_u64_value, decode_vault_balance, decode_version_key,
    decode_versioned_key, entity_vault_key, entity_vault_value, first_seen_order_key,
    first_seen_value, history_by_version_key, kv_entry_value, locker_entry_value, locker_vault_key,
    locker_vault_value, map_entry_key, marker_key, marker_prefix, nf_data_value, nf_entry_value,
    nf_location_value, nf_order_key, nf_order_value, node_entry_key, package_touch_key,
    parent_value, schema_row_key, split_versioned_key, subintent_value, substate_key,
    substate_prefix, tx_fee_value, u64_value, vault_balance_value, version_key, versioned_key,
};

/// The tables (one RocksDB column family each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    /// entity (30 bytes) ‖ state version (8, big-endian) → nothing: the transactions that
    /// changed an entity's balances, or the ids in any of its vaults, in ledger order.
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
    /// [`SUPPLY_FROM_GENESIS`] → empty.
    /// [`SEEDED_AT`], [`MARKERS_FROM`] and [`ROUNDS_FROM`] → state version (8, big-endian).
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
    /// at its last write. See [`versioned_key`].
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
    /// (4). See [`first_seen_value`].
    NfMint,
    /// non-fungible resource (30) ‖ mint version (8) ‖ place (4) ‖ id → how many ids the
    /// resource had minted with this one (8, big-endian): its ids in the Gateway's order
    /// (oldest first), and its total minted at any version (the last row at or before it).
    /// See [`first_seen_order_key`].
    NfMintOrder,
    /// non-fungible resource (30) ‖ id (its SBOR) ‖ state version (8, big-endian) → the id's
    /// data after that transaction: 1 ‖ its payload (SBOR with its prefix), or 0 when the
    /// entry was emptied (burned). See [`map_entry_key`] and [`nf_data_value`].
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
    /// that transaction's new keys (4); see [`PLACE_UNKNOWN`].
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
    /// accounts' preferences (4); see [`PLACE_UNKNOWN`]. Values in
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
    /// resource (30) ‖ state version (8, big-endian) → the resource's attos minted and burned
    /// from genesis through that transaction (32 ‖ 32, little-endian; see
    /// `radixd_ingest::Supply`): the Gateway's `resource_entity_supply_history`.
    ResourceSupply,
    /// subintent hash (32) → the state version whose transaction finalized it (8, big-endian) ‖
    /// that transaction's intent hash (32): the Gateway's `ledger_finalized_subintents`. Only a
    /// transaction that succeeds finalizes its subintents, so each has one row at most. See
    /// [`subintent_value`].
    Subintent,
    /// marker ([`marker_prefix`]) ‖ state version (8, big-endian) → nothing: the transactions
    /// each [`Marker`] is true of, in ledger order.
    TxMarker,
    /// tag (1) ‖ key → value: entries a seed is still checking that no longer fit its memory
    /// budget (see `radixd_state_seed`'s pending maps). Empty outside a seed, and emptied when
    /// the seed ends.
    SeedPending,
}

impl Table {
    pub const ALL: [Self; 48] = [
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
        Self::ResourceSupply,
        Self::Subintent,
        Self::TxMarker,
        Self::SeedPending,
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
            Self::ResourceSupply => "resource_supply",
            Self::Subintent => "subintent",
            Self::TxMarker => "tx_marker",
            Self::SeedPending => "seed_pending",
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
