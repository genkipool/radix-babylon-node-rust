use radixd_index_store::Rows;
use radixd_ingest::ACCOUNT_CLAIMS_PARTITION;

use super::*;

/// A key-value entry as the engine stores it: `KeyValueEntrySubstate::V1` holding `value`,
/// wrapped in `V1` when `versioned` (an account locker's claims are), unlocked.
fn stored(value: ScryptoValue, versioned: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let payload = if versioned {
        ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![value],
        }
    } else {
        value
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![
                ScryptoValue::Enum {
                    discriminator: 1,
                    fields: vec![payload],
                },
                unit(0),
            ],
        }],
    })
    .unwrap()
}

fn as_value<T: ScryptoEncode>(v: &T) -> ScryptoValue {
    scrypto_decode(&scrypto_encode(v).unwrap()).unwrap()
}

fn sort(key: &[u8]) -> Vec<u8> {
    [&hash(key).0[..20], key].concat()
}

#[test]
fn a_lockers_claims_are_seeded_with_their_stores_vaults() {
    let locker = node(EntityType::GlobalAccountLocker, 21);
    let (account, other_account) = (
        node(EntityType::GlobalAccount, 3),
        node(EntityType::GlobalAccount, 22),
    );
    let kv = node(EntityType::InternalKeyValueStore, 23);
    let resource = node(EntityType::GlobalFungibleResourceManager, 1);
    let vault = node(EntityType::InternalFungibleVault, 24);
    let claim_key = |a: &NodeId| scrypto_encode(&Reference(*a)).unwrap();
    let resource_key = scrypto_encode(&Reference(resource)).unwrap();
    // A component's partition of the same number holds no claim.
    let component = node(EntityType::GlobalGenericComponent, 25);
    let extra = vec![
        (
            db_key(
                &locker,
                ACCOUNT_CLAIMS_PARTITION,
                &sort(&claim_key(&account)),
            ),
            stored(as_value(&Own(kv)), true),
        ),
        // A claim whose value owns nothing is no claim.
        (
            db_key(
                &locker,
                ACCOUNT_CLAIMS_PARTITION,
                &sort(&claim_key(&other_account)),
            ),
            stored(ScryptoValue::U8 { value: 1 }, true),
        ),
        (
            db_key(
                &component,
                ACCOUNT_CLAIMS_PARTITION,
                &sort(&claim_key(&account)),
            ),
            stored(as_value(&Own(kv)), true),
        ),
        // The claimed store: the resource's vault.
        (
            db_key(&kv, 64, &sort(&resource_key)),
            stored(as_value(&Own(vault)), false),
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let _node = write_node_full(
        &dir.path().join("node"),
        Some(3),
        false,
        &extra,
        &History::default(),
    );
    let view = NodeDb::open_secondary(&dir.path().join("node"), &dir.path().join("sec")).unwrap();
    let store = Store::open(&dir.path().join("index"), true).unwrap();
    let report = seed(&view, &store, 100).unwrap();
    assert_eq!(
        (
            report.locker_entries,
            report.locker_vaults,
            report.locker_touches
        ),
        (1, 1, 1)
    );
    // No receipt writes them: all at their leaf (2).
    let leaf = 2u64;
    let pair = [locker.as_bytes(), account.as_bytes()].concat();
    assert_eq!(
        store.scan_prefix(Table::LockerEntry, &[]).unwrap(),
        [(
            pair.clone(),
            [&leaf.to_be_bytes()[..], kv.as_bytes()].concat()
        )]
    );
    for n in [kv, vault] {
        assert_eq!(
            store.lookup(Table::LockerOf, n.as_bytes()).unwrap(),
            Some(pair.clone())
        );
    }
    assert_eq!(
        store.scan_prefix(Table::LockerVault, &[]).unwrap(),
        [(
            [
                &pair[..],
                &leaf.to_be_bytes(),
                &radixd_index_store::PLACE_UNKNOWN.to_be_bytes()
            ]
            .concat(),
            [resource.as_bytes(), vault.as_bytes()].concat()
        )]
    );
    assert_eq!(
        store.scan_prefix(Table::LockerTouch, &[]).unwrap(),
        [([&pair[..], &leaf.to_be_bytes()].concat(), Vec::new())]
    );
}
