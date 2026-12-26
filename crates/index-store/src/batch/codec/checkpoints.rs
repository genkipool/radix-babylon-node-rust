//! The keys of the `checkpoint` table: what the index knows of itself.

/// The `checkpoint` key, empty value, set when `resource_supply` holds every resource's totals
/// from genesis: the index was filled from the first transaction, or a seed read every receipt
/// back to genesis. Without it supply rows are not written (a total from part of the ledger would
/// be wrong) and entity details read the supply from the resource's own state.
pub const SUPPLY_FROM_GENESIS: &[u8] = b"supply_from_genesis";

/// The `checkpoint` key that holds the version (8 bytes, big-endian) a seed took the state at.
/// The round row before it may start earlier, but what those earlier versions held is not known.
pub const SEEDED_AT: &[u8] = b"seeded_at";

/// The `checkpoint` key that holds a version (8 bytes, big-endian) no round row is before: the
/// one after the last round pruned. A search of the rounds stops there and does not walk the
/// rows deleted below, which stay as marks until RocksDB compacts them.
pub const ROUNDS_FROM: &[u8] = b"rounds_from";

/// The `checkpoint` key that holds the first version (8 bytes, big-endian) all of whose markers
/// are there: the first a seed wrote, or the pruning kept. `tx_marker` misses transactions before
/// it. An index filled from genesis and never pruned has none.
pub const MARKERS_FROM: &[u8] = b"markers_from";

/// The `checkpoint` key that holds the first epoch (8 bytes, big-endian) `validator_epoch` holds
/// every active validator of, as it holds every one after: 0 when from genesis. Totals start
/// there, so only a difference between two epochs from it on is a true count. None until the
/// index sees an epoch change.
pub const UPTIME_FROM: &[u8] = b"uptime_from";

/// The `checkpoint` key, empty value, set when `role_badge` holds every entity whose access rules
/// ever asked for each badge: the index was filled from the first transaction. Without it those
/// rows are not written (a list of some of the entities, with a count of them, would be wrong).
pub const BADGES_FROM_GENESIS: &[u8] = b"badges_from_genesis";

/// The `checkpoint` key, empty value, set when `holding` and `holder_order` hold every holder of
/// every resource. Without it those rows are not written: sums that miss earlier deposits would be
/// wrong.
pub const HOLDERS_KNOWN: &[u8] = b"holders_known";

/// The `checkpoint` key, empty value, set when `implicit_badge` holds everything transactions made
/// known since genesis. Without it those rows are not written: a badge of an earlier signer would
/// look like nobody's.
pub const IMPLICIT_FROM_GENESIS: &[u8] = b"implicit_from_genesis";
