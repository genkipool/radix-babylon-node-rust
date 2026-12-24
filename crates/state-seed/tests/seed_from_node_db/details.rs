use super::*;
use radixd_index_store::Rows;

#[test]
fn details_substates_are_seeded_as_stored_at_their_leaf() {
    let component = node(EntityType::GlobalGenericComponent, 11);
    let consensus = node(EntityType::GlobalConsensusManager, 12);
    let rule = scrypto_encode("minter").unwrap();
    let v = |n: u8| scrypto_encode(&n).unwrap();
    let extra = vec![
        (db_key(&component, 64, &[0]), v(1)),
        (db_key(&component, 5, &[0]), v(2)),
        (
            db_key(&component, 6, &[&hash(&rule).0[..20], &rule[..]].concat()),
            v(3),
        ),
        // Not kept: a component's collection, a locker's collection at 64, the consensus
        // manager's fields.
        (db_key(&component, 65, &[0]), v(4)),
        (
            db_key(
                &node(EntityType::GlobalAccountLocker, 13),
                64,
                &[&hash(&rule).0[..20], &rule[..]].concat(),
            ),
            v(6),
        ),
        (db_key(&consensus, 64, &[0]), v(5)),
    ];
    // A package's blueprints: definitions and an auth template, keyed by name and version.
    let package = node(EntityType::GlobalPackage, 14);
    let bp = |n: &str| scrypto_encode(n).unwrap();
    let mut extra = extra;
    for (partition, name) in [(65, "B"), (65, "A"), (68, "B")] {
        let k = bp(name);
        extra.push((
            db_key(&package, partition, &[&hash(&k).0[..20], &k[..]].concat()),
            v(7),
        ));
    }
    // Its code: a VM type and the original code, keyed by the code's hash.
    let code = vec![0xc0, 0xde];
    let code_key = scrypto_encode(&hash(&code)).unwrap();
    let code_sort = [&hash(&code_key).0[..20], &code_key[..]].concat();
    extra.push((db_key(&package, 69, &code_sort), v(8)));
    extra.push((db_key(&package, 70, &code_sort), code_entry(&code)));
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
    let report =
        radixd_state_seed::seed_with(&view, &store, 100, radixd_state_seed::DEFAULT_REWRITE_SCAN)
            .unwrap();
    assert_eq!(
        store
            .scan_prefix(Table::PackageCodeTouch, package.as_bytes())
            .unwrap(),
        [(
            radixd_index_store::package_touch_key(package.as_bytes(), 2, 0),
            [&hash(&code).0[..], &[0]].concat()
        )]
    );
    assert_eq!(
        store.scan_prefix(Table::PackageCode, &[]).unwrap(),
        [(hash(&code).0.to_vec(), code.clone())]
    );
    assert_eq!(
        (
            report.code_touches,
            report.code_keys_unconfirmed,
            report.codes_kept,
            report.code_bytes,
            report.codes_missing
        ),
        (1, 1, 1, 2, 0)
    );
    let at = |p: u8, k: &[u8]| radixd_index_store::substate_key(component.as_bytes(), p, k, 2);
    assert_eq!(
        store
            .scan_prefix(Table::Substate, component.as_bytes())
            .unwrap(),
        [
            (at(5, &[0]), v(2)),
            (at(6, &rule), v(3)),
            (at(64, &[0]), v(1))
        ]
    );
    assert!(
        store
            .scan_prefix(Table::Substate, consensus.as_bytes())
            .unwrap()
            .is_empty()
    );
    // Their leaf's receipt does not name them (a rewrite): in key order, and counted.
    let touch = |place| radixd_index_store::package_touch_key(package.as_bytes(), 2, place);
    assert_eq!(
        store
            .scan_prefix(Table::PackageBlueprintTouch, package.as_bytes())
            .unwrap(),
        [(touch(0), bp("A")), (touch(1), bp("B"))]
    );
    assert_eq!(
        (
            report.blueprint_touches,
            report.blueprint_keys_unconfirmed,
            report.blueprint_versions_unverifiable
        ),
        (2, 2, 0)
    );
    assert!(report.details_substates >= 3);
}

/// An original code entry substate holding `code`, as the node stores it.
fn code_entry(code: &[u8]) -> Vec<u8> {
    let e = |d: u8, fields| ScryptoValue::Enum {
        discriminator: d,
        fields,
    };
    let code: ScryptoValue = scrypto_decode(&scrypto_encode(&code.to_vec()).unwrap()).unwrap();
    scrypto_encode(&e(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![e(1, vec![e(0, vec![code])]), e(1, vec![])],
        }],
    ))
    .unwrap()
}
