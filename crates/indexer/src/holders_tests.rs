//! `holding` and `holder_order`, against sums made from the vaults themselves.
#![allow(clippy::unwrap_used, reason = "test")]

use radixd_index_store::{decode_holder_order_key, decode_vault_balance};
use radixd_ingest::Parent;
use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
use radixd_ledger_types::test_support::test_node;

use super::super::tests::{balance, balance_field};
use super::*;

/// (holder, resource) → (attos, last updated).
type Held = BTreeMap<(NodeId, NodeId), (Decimal, u64)>;

fn node(bytes: &[u8]) -> NodeId {
    NodeId(bytes.try_into().unwrap())
}

fn amount(attos: [u8; 24]) -> Decimal {
    Decimal::from_attos(I192::from_le_bytes(&attos))
}

/// The rows, checked against each other: a place for each holding, a count for each resource.
fn told(store: &Store) -> Held {
    let mut held = Held::new();
    let mut places = 0;
    for (key, value) in store.scan_prefix(Table::Holding, &[]).unwrap() {
        let row = decode_holding(&value).unwrap();
        let (holder, resource) = key.split_at(30);
        let place = holder_order_key(resource, row.attos, row.created, holder);
        let updated = store.lookup(Table::HolderOrder, &place).unwrap();
        assert_eq!(updated, Some(u64_value(row.updated)));
        held.insert(
            (node(holder), node(resource)),
            (amount(row.attos), row.updated),
        );
    }
    let mut counts = BTreeMap::new();
    for (key, value) in store.scan_prefix(Table::HolderOrder, &[]).unwrap() {
        if let Some((resource, ..)) = decode_holder_order_key(&key) {
            *counts.get_mut(&node(&resource)).unwrap() -= 1;
            places += 1;
        } else {
            // Before its resource's places.
            counts.insert(node(&key), decode_u64_value(&value).unwrap());
        }
    }
    assert_eq!(places, held.len());
    assert!(counts.values().all(|left| *left == 0), "{counts:?}");
    held
}

/// The same from every vault's balance and owners.
fn summed(store: &Store, ancestry: &Ancestry) -> Held {
    let mut held = Held::new();
    for (vault, value) in store.scan_prefix(Table::VaultBalance, &[]).unwrap() {
        let vault = node(&vault);
        if ancestry.is_royalty_vault(&vault) {
            continue;
        }
        let (attos, updated) = decode_vault_balance(&value).unwrap();
        let resource = ancestry.resource_of(&vault).unwrap();
        let owners = [ancestry.global_root(&vault), ancestry.owner(&vault)];
        for holder in owners.into_iter().flatten().collect::<BTreeSet<_>>() {
            let (sum, last) = held
                .entry((holder, resource))
                .or_insert((Decimal::ZERO, updated));
            *sum = sum.checked_add(amount(attos)).unwrap();
            *last = updated.max(*last);
        }
    }
    held.retain(|_, (sum, _)| !sum.is_zero());
    held
}

/// Mainnet's genesis, in one stretch and in one for each transaction.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn genesis_holders_are_the_sums_of_their_vaults() {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let receipts: Vec<_> = page
        .transactions
        .iter()
        .map(|t| {
            let receipt = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
            (t.state_version, receipt)
        })
        .collect();
    let mut rows = Vec::new();
    for size in [receipts.len(), 1] {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let mut ancestry = Ancestry::default();
        for stretch in receipts.chunks(size) {
            index_and_commit(&store, stretch, &mut ancestry).unwrap();
        }
        let held = told(&store);
        assert_eq!(held, summed(&store, &ancestry));
        assert!(held.len() > 1000, "{}", held.len());
        rows.push([Table::Holding, Table::HolderOrder].map(|t| store.scan_prefix(t, &[]).unwrap()));
    }
    assert_eq!(rows[0], rows[1]);
}

const ACCOUNT: EntityType = EntityType::GlobalAccount;
const VAULT: EntityType = EntityType::InternalFungibleVault;

/// A component's vaults: its own, its royalties, and one of an internal component it keeps in a
/// key-value store. The latter holds for itself and for the global one.
#[test]
fn an_inner_owner_holds_too_and_royalties_do_not_count() {
    let global = test_node(EntityType::GlobalGenericComponent, 1);
    let kv = test_node(EntityType::InternalKeyValueStore, 2);
    let inner = test_node(EntityType::InternalGenericComponent, 3);
    let other = test_node(ACCOUNT, 4);
    let resource = test_node(EntityType::GlobalFungibleResourceManager, 5);
    let vaults = [6, 7, 8, 9].map(|n| test_node(VAULT, n));
    let [own, royalties, innermost, others] = vaults;
    let seeded = || {
        let mut ancestry = Ancestry::default();
        let mut owned = |vault, node, partition| {
            let partition = PartitionNumber(partition);
            ancestry.seed_vault(vault, Parent { node, partition }, resource);
        };
        owned(own, global, 64);
        owned(royalties, global, 3);
        owned(others, other, 64);
        // In a key-value store of the internal component.
        owned(innermost, kv, 64);
        for (child, node) in [(kv, inner), (inner, global)] {
            let partition = PartitionNumber(64);
            ancestry.restore_parent(child, Parent { node, partition });
        }
        ancestry
    };
    let new = |vault, n: u32| {
        balance(
            vault,
            Create {
                new: balance_field(n.into()),
            },
        )
    };
    let moved = |vault, from: u32, to: u32| {
        let (new, previous) = (balance_field(to.into()), balance_field(from.into()));
        balance(vault, Update { new, previous })
    };
    let previous = balance_field(0.into());
    let receipts = [
        (1, new(own, 10)),
        (2, new(royalties, 100)),
        (3, new(innermost, 5)),
        (4, new(others, 0)),
        (5, moved(others, 0, 15)),
        // Written again with nothing changed: the Gateway dates it anew.
        (6, moved(own, 10, 10)),
        (7, moved(others, 15, 0)),
        (8, moved(innermost, 5, 0)),
        // Not looked at: the date stays.
        (9, balance(innermost, Delete { previous })),
    ];
    let after = |count: usize, size: usize| {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), false).unwrap();
        let mut ancestry = seeded();
        for stretch in receipts[..count].chunks(size) {
            index_and_commit(&store, stretch, &mut ancestry).unwrap();
        }
        if count < 9 {
            assert_eq!(told(&store), summed(&store, &ancestry));
        }
        told(&store)
    };
    for size in [1, 3, 9] {
        let held = |holder, n: u32, updated| ((holder, resource), (n.into(), updated));
        let six = [held(global, 15, 6), held(inner, 5, 3), held(other, 15, 5)];
        assert_eq!(after(6, size), Held::from(six));
        for count in [8, 9] {
            assert_eq!(after(count, size), Held::from([held(global, 10, 8)]));
        }
    }
    // More taken than there was.
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let wrong = [(1, moved(others, 3, 1))];
    let refused = stretch_batch(&wrong, &mut seeded(), &store).map(|_| ());
    assert_eq!(refused, Err(IndexError::Holding(1, other)));
}

/// Indexes `receipt` at version 20 over an index that knows its holders and has `row`.
fn over(
    row: Option<(Table, Vec<u8>, Vec<u8>)>,
    receipt: LedgerTransactionReceipt,
    ancestry: &mut Ancestry,
) -> Result<(), IndexError> {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut before = Batch::new(1, 1);
    before.put(Table::Checkpoint, HOLDERS_KNOWN.to_vec(), Vec::new());
    if let Some((table, key, value)) = row {
        before.put(table, key, value);
    }
    store.commit(&before).unwrap();
    stretch_batch(&[(20, receipt)], ancestry, &store).map(|_| ())
}

fn from_to(vault: NodeId, from: u32, to: u32) -> LedgerTransactionReceipt {
    let (new, previous) = (balance_field(to.into()), balance_field(from.into()));
    balance(vault, Update { new, previous })
}

/// Simulated: a real index never holds such rows.
#[test]
fn a_row_that_does_not_read_stops_the_stretch() {
    let holder = test_node(ACCOUNT, 1);
    let resource = test_node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = test_node(VAULT, 3);
    let refused = |row, receipt| {
        let mut ancestry = Ancestry::default();
        let partition = PartitionNumber(64);
        ancestry.seed_vault(
            vault,
            Parent {
                node: holder,
                partition,
            },
            resource,
        );
        over(row, receipt, &mut ancestry)
    };
    let malformed = |table: &str| Err(IndexError::Store(20, format!("malformed {table} row")));
    let pair = holding_key(holder.as_bytes(), resource.as_bytes());
    let bad = vec![1, 2, 3];
    assert_eq!(
        refused(
            Some((Table::Holding, pair.clone(), bad.clone())),
            from_to(vault, 0, 15)
        ),
        malformed("Holding")
    );
    let created = (Table::GlobalEntity, holder.as_bytes().to_vec(), bad);
    assert_eq!(
        refused(Some(created), from_to(vault, 0, 15)),
        malformed("GlobalEntity")
    );
    // A holder of a resource that no one is counted to hold.
    let held = Holding {
        attos: attos(15.into()),
        updated: 1,
        created: 1,
    };
    let uncounted = (Table::Holding, pair, holding_value(&held));
    assert_eq!(
        refused(Some(uncounted), from_to(vault, 15, 0)),
        malformed("HolderOrder")
    );
    assert_eq!(refused(None, from_to(vault, 0, 15)), Ok(()));
}

#[test]
fn a_vault_of_no_known_owner_or_resource_stops_the_stretch() {
    let vault = test_node(VAULT, 3);
    let mut ancestry = Ancestry::default();
    assert_eq!(
        over(None, from_to(vault, 1, 2), &mut ancestry),
        Err(IndexError::Changes(20, ChangeError::UnknownOwner(vault)))
    );
    let partition = PartitionNumber(64);
    let node = test_node(ACCOUNT, 1);
    ancestry.restore_parent(vault, Parent { node, partition });
    assert_eq!(
        over(None, from_to(vault, 1, 2), &mut ancestry),
        Err(IndexError::Changes(20, ChangeError::UnknownResource(vault)))
    );
}
