//! `role_badge` and `role_badge_order` rows from made-up rules (the ingest crate reads real ones).
#![allow(clippy::unwrap_used, reason = "test")]

use std::collections::BTreeMap;

use radix_engine_interface::prelude::{
    AccessRule, BasicRequirement, CompositeRequirement, OwnerRoleEntry, OwnerRoleUpdater,
    ResourceOrNonFungible,
};
use radixd_ledger_types::SubstateChangeAction;
use radixd_ledger_types::test_support::{receipt_with, test_node};

use super::*;

/// Each badge's rows: (version, place, entity, count).
type Told = BTreeMap<Vec<u8>, Vec<(u64, u32, [u8; 30], u64)>>;

fn told(store: &Store) -> Told {
    let mut out = Told::new();
    for (key, value) in store.scan_prefix(Table::RoleBadgeOrder, &[]).unwrap() {
        let (badge, version, place, entity) = decode_role_badge_order_key(&key).unwrap();
        let pair = [badge, &entity[..]].concat();
        assert_eq!(
            store.lookup(Table::RoleBadge, &pair).unwrap(),
            Some(first_seen_value(version, place))
        );
        let count = decode_u64_value(&value).unwrap();
        let rows = out.entry(badge.to_vec()).or_default();
        rows.push((version, place, entity, count));
    }
    let pairs = store.scan_prefix(Table::RoleBadge, &[]).unwrap().len();
    assert_eq!(pairs, out.values().map(Vec::len).sum::<usize>());
    out
}

fn badge(n: u8) -> ResourceOrNonFungible {
    let node = test_node(EntityType::GlobalFungibleResourceManager, n);
    ResourceOrNonFungible::Resource(ResourceAddress::try_from(node.as_bytes()).unwrap())
}

fn sbor(n: u8) -> Vec<u8> {
    scrypto_encode(&badge(n)).unwrap()
}

/// A transaction that gives each entity an owner rule asking for any of some badges.
fn owners(entities: &[(NodeId, &[u8])]) -> LedgerTransactionReceipt {
    receipt_with(entities.iter().map(|(entity, badges)| {
        let any = BasicRequirement::AnyOf(badges.iter().map(|n| badge(*n)).collect());
        let rule = AccessRule::Protected(CompositeRequirement::BasicRequirement(any));
        // `V1 { payload: V1(value), lock_status }`, as the node stores a field.
        let versioned = |fields: Vec<ScryptoValue>| ScryptoValue::Enum {
            discriminator: 0,
            fields,
        };
        let owner = scrypto_encode(&OwnerRoleEntry::new(rule, OwnerRoleUpdater::None)).unwrap();
        let owner: ScryptoValue = scrypto_decode(&owner).unwrap();
        let unlocked = versioned(vec![]);
        let field = versioned(vec![ScryptoValue::Tuple {
            fields: vec![versioned(vec![owner]), unlocked],
        }]);
        let new = scrypto_encode(&field).unwrap();
        (
            *entity,
            radixd_ingest::OWNER_ROLE_PARTITION,
            SubstateKey::Field(0),
            SubstateChangeAction::Create { new },
        )
    }))
}

fn filled(stretches: &[&[(u64, LedgerTransactionReceipt)]]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    for stretch in stretches {
        let batch = stretch_batch(stretch, &mut Ancestry::default(), &store).unwrap();
        store.commit(&batch).unwrap();
    }
    (dir, store)
}

#[test]
fn an_entity_counts_once_for_a_badge_in_one_stretch_or_many() {
    let [a, b, c] = [1, 2, 3].map(|n| test_node(EntityType::GlobalGenericComponent, n));
    let ledger = [
        (1, owners(&[(a, &[1, 2])])),
        (2, owners(&[(a, &[2, 1, 3]), (b, &[1])])),
        (3, owners(&[(c, &[1]), (b, &[1, 2])])),
    ];
    let expected = Told::from([
        (
            sbor(1),
            vec![(1, 0, a.0, 1), (2, 3, b.0, 2), (3, 0, c.0, 3)],
        ),
        (sbor(2), vec![(1, 1, a.0, 1), (3, 2, b.0, 2)]),
        (sbor(3), vec![(2, 2, a.0, 1)]),
    ]);
    let (_dir, whole) = filled(&[&ledger]);
    assert_eq!(told(&whole), expected);
    let (_dir, apart) = filled(&[&ledger[..1], &ledger[1..2], &ledger[2..]]);
    assert_eq!(told(&apart), expected);
}

#[test]
fn an_index_not_filled_from_genesis_writes_none() {
    let a = test_node(EntityType::GlobalGenericComponent, 1);
    let late = [(2, owners(&[(a, &[1])]))];
    let (_dir, store) = filled(&[&late]);
    assert!(told(&store).is_empty());
    let mark = store.lookup(Table::Checkpoint, BADGES_FROM_GENESIS);
    assert_eq!(mark, Ok(None));
}

#[test]
fn a_malformed_count_or_rule_stops_the_stretch() {
    let a = test_node(EntityType::GlobalGenericComponent, 1);
    let (_dir, store) = filled(&[&[(1, owners(&[(a, &[1])]))]]);
    let mut rot = Batch::new(2, 2);
    let key = first_seen_order_key(&sbor(1), 1, 0, a.as_bytes());
    rot.put(Table::RoleBadgeOrder, key, vec![1]);
    store.commit(&rot).unwrap();
    let b = test_node(EntityType::GlobalGenericComponent, 2);
    let next = |receipt| stretch_batch(&[(3, receipt)], &mut Ancestry::default(), &store);
    let err = next(owners(&[(b, &[1])])).unwrap_err();
    assert!(matches!(err, IndexError::Store(3, _)), "{err:?}");
    assert!(next(owners(&[(b, &[2])])).is_ok());
    let broken = receipt_with([(
        b,
        radixd_ingest::OWNER_ROLE_PARTITION,
        SubstateKey::Field(0),
        SubstateChangeAction::Create {
            new: scrypto_encode(&()).unwrap(),
        },
    )]);
    let err = next(broken).unwrap_err();
    assert!(matches!(err, IndexError::Substate(3, _)), "{err:?}");
}
