//! What a stretch of the ledger writes, built without touching the database.

/// The tables (one RocksDB column family each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Table {
    /// entity (30 bytes) ‖ state version (8, big-endian) → nothing: the transactions that
    /// changed an entity's balances, in ledger order.
    EntityTx,
    /// state version (8, big-endian) → fee paid ‖ tip paid (attos, 24 bytes little-endian each).
    TxFee,
    /// vault (30 bytes) → its balance after the last transaction that wrote it (attos, 24 bytes).
    VaultBalance,
    /// owner (30) ‖ resource (30) ‖ vault (30) → nothing: which vaults hold what for whom.
    EntityVault,
    /// node (30) → parent node (30) ‖ partition (1): who owns each node.
    Parent,
    /// vault (30) → resource (30).
    VaultResource,
    /// `epoch_start` → state version (8 bytes, big-endian) ‖ state, transaction and receipt roots
    /// (32 each): where stream verification restarts after a restart.
    Checkpoint,
}

impl Table {
    pub const ALL: [Self; 7] = [
        Self::EntityTx,
        Self::TxFee,
        Self::VaultBalance,
        Self::EntityVault,
        Self::Parent,
        Self::VaultResource,
        Self::Checkpoint,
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
        }
    }

    /// Sets a key (the last write of a key in the batch wins, as in RocksDB).
    pub fn put(&mut self, table: Table, key: Vec<u8>, value: Vec<u8>) {
        self.puts.push((table, key, value));
    }

    /// Removes a key.
    pub fn delete(&mut self, table: Table, key: Vec<u8>) {
        self.deletes.push((table, key));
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
