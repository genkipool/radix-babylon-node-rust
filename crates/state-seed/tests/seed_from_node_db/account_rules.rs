use radix_engine_interface::blueprints::account::ResourcePreference;
use radix_engine_interface::blueprints::resource::ResourceOrNonFungible;
use radixd_ingest::{AUTHORIZED_DEPOSITORS_PARTITION, RESOURCE_PREFERENCES_PARTITION};

use super::*;

/// An account's rule entry as the engine stores it: `KeyValueEntrySubstate::V1` holding
/// `V1(value)`, unlocked.
fn stored(value: &ScryptoValue) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let some = ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![value.clone()],
        }],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![some, unit(0)],
        }],
    })
    .unwrap()
}

fn sort(key: &[u8]) -> Vec<u8> {
    [&hash(key).0[..20], key].concat()
}

/// The seeded entry rows of `table` under `account`: key, version, value.
fn entry_rows(
    store: &Store,
    table: Table,
    account: &NodeId,
) -> Vec<(Vec<u8>, u64, Option<Vec<u8>>)> {
    store
        .scan_prefix(table, account.as_bytes())
        .unwrap()
        .into_iter()
        .map(|(k, v)| {
            let (value, _) = radixd_index_store::decode_kv_entry(&v).unwrap();
            let (key, version) = k[30..].split_at(k.len() - 38);
            (
                key.to_vec(),
                u64::from_be_bytes(version.try_into().unwrap()),
                value.map(<[u8]>::to_vec),
            )
        })
        .collect()
}

#[test]
fn an_accounts_resource_preferences_and_depositors_are_seeded() {
    let account = node(EntityType::GlobalAccount, 3);
    let xrd =
        ResourceAddress::try_from(node(EntityType::GlobalFungibleResourceManager, 1).0).unwrap();
    let preference_key = scrypto_encode(&xrd).unwrap();
    let preference =
        scrypto_decode::<ScryptoValue>(&scrypto_encode(&ResourcePreference::Disallowed).unwrap())
            .unwrap();
    let depositor_key = scrypto_encode(&ResourceOrNonFungible::Resource(xrd)).unwrap();
    let unit = ScryptoValue::Tuple { fields: vec![] };
    // A component's partition of the same number holds no rule.
    let component = node(EntityType::GlobalGenericComponent, 11);
    let extra = vec![
        (
            db_key(
                &account,
                RESOURCE_PREFERENCES_PARTITION,
                &sort(&preference_key),
            ),
            stored(&preference),
        ),
        (
            db_key(
                &account,
                AUTHORIZED_DEPOSITORS_PARTITION,
                &sort(&depositor_key),
            ),
            stored(&unit),
        ),
        (
            db_key(
                &component,
                RESOURCE_PREFERENCES_PARTITION,
                &sort(&preference_key),
            ),
            stored(&preference),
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
    // No receipt writes them: left at their leaf (2), their first sighting unknown.
    for dated in [&report.resource_preferences, &report.authorized_depositors] {
        assert_eq!(
            (
                dated.entries,
                dated.counts,
                dated.versions_unverifiable,
                dated.first_seen_unknown
            ),
            (1, 0, 1, 1)
        );
    }
    assert_eq!(
        entry_rows(&store, Table::ResourcePreferenceEntry, &account),
        [(
            preference_key,
            2,
            Some(scrypto_encode(&preference).unwrap())
        )]
    );
    assert_eq!(
        entry_rows(&store, Table::AuthorizedDepositorEntry, &account),
        [(depositor_key, 2, Some(scrypto_encode(&unit).unwrap()))]
    );
    assert_eq!(
        entry_rows(&store, Table::ResourcePreferenceEntry, &component),
        []
    );
}
