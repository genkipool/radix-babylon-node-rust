//! The `TxMarker` table's keys.

use super::leading_version;

/// The `checkpoint` key that holds the first version (8 bytes, big-endian) all of whose markers
/// are there: the first a seed wrote, or the pruning kept. `tx_marker` misses transactions before
/// it. An index filled from genesis and never pruned has none.
pub const MARKERS_FROM: &[u8] = b"markers_from";

/// A node's id.
type Node = [u8; 30];

/// What a `TxMarker` row says of its transaction. `/stream/transactions` crosses the versions
/// each of its filters' markers list. The Gateway's `ledger_transaction_markers`, less what no
/// filter can ask for; a round update that ends no epoch has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Marker {
    /// A user sent it.
    User,
    /// It ended its epoch.
    EpochChange,
    /// Genesis or a protocol update.
    System,
    /// A user's, committed as a failure.
    Failed,
    /// It wrote or deleted a substate of this global entity, or of a node the entity owns.
    Affected(Node),
    /// This global entity, or a node it owns, emitted an event.
    Emitter(Node),
    /// Its manifest asks this account to deposit.
    DepositedInto(Node),
    /// Its manifest withdraws from this account.
    WithdrawnFrom(Node),
    /// Its manifest asks an account for a proof of this resource.
    Badge(Node),
    /// Its manifest names this resource.
    Resource(Node),
    /// Its manifest makes a call only this account's owner may make.
    OwnerCall(Node),
    /// It changed some entity's balance of this resource, fees apart.
    BalanceChange(Node),
    /// Its manifest is of this class (the class's code).
    Class(u8),
    /// This is its manifest's most specific class.
    MostSpecificClass(u8),
    /// A vault emitted a deposit or withdrawal event: of any vault, or only of those this
    /// global entity owns, those holding this resource, or both.
    VaultEvent {
        /// Which of the two events.
        event: VaultEvent,
        /// The vault's global owner.
        emitter: Option<Node>,
        /// What the vault holds.
        resource: Option<Node>,
    },
}

/// The vault events `/stream/transactions` filters by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VaultEvent {
    /// Something left the vault.
    Withdrawal,
    /// Something entered it.
    Deposit,
}

/// What every key of a marker's rows starts with: a tag (1) ‖ its operands, whose length the tag
/// fixes, so no marker's prefix starts another's.
#[must_use]
pub fn marker_prefix(marker: Marker) -> Vec<u8> {
    let of = |tag: u8, operand: &[u8]| [&[tag], operand].concat();
    match marker {
        Marker::User => of(0, &[]),
        Marker::EpochChange => of(1, &[]),
        Marker::System => of(2, &[]),
        Marker::Failed => of(3, &[]),
        Marker::Affected(entity) => of(4, &entity),
        Marker::Emitter(entity) => of(5, &entity),
        Marker::DepositedInto(account) => of(6, &account),
        Marker::WithdrawnFrom(account) => of(7, &account),
        Marker::Badge(resource) => of(8, &resource),
        Marker::Resource(resource) => of(9, &resource),
        Marker::OwnerCall(account) => of(10, &account),
        Marker::BalanceChange(resource) => of(11, &resource),
        Marker::Class(class) => of(12, &[class]),
        Marker::MostSpecificClass(class) => of(13, &[class]),
        Marker::VaultEvent {
            event,
            emitter,
            resource,
        } => {
            let first = match event {
                VaultEvent::Withdrawal => 14,
                VaultEvent::Deposit => 18,
            };
            let shape = u8::from(emitter.is_some()) + 2 * u8::from(resource.is_some());
            let operands = [emitter, resource]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            of(first + shape, &operands.concat())
        }
    }
}

/// A `TxMarker` key: [`marker_prefix`] ‖ state version (8, big-endian).
#[must_use]
pub fn marker_key(marker: Marker, version: u64) -> Vec<u8> {
    let mut key = marker_prefix(marker);
    key.extend_from_slice(&version.to_be_bytes());
    key
}

/// The version of a `TxMarker` key that starts with `prefix` ([`marker_prefix`]); `None` when it
/// is not one of that marker's.
#[must_use]
pub fn decode_marker_version(prefix: &[u8], key: &[u8]) -> Option<u64> {
    let (version, rest) = leading_version(key.strip_prefix(prefix)?)?;
    rest.is_empty().then_some(version)
}
