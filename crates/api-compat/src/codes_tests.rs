#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_index_store::{Batch, Store, Table, package_touch_key, substate_key};

use super::{code_order, codes_page};
use crate::model::LedgerState;

pub(crate) fn package(n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = EntityType::GlobalPackage as u8;
    NodeId(bytes)
}

/// A VM type entry substate (`ScryptoV1`, or `Native`), as the node stores it.
fn vm_entry(native: bool) -> Vec<u8> {
    let e = |d: u8, fields| ScryptoValue::Enum {
        discriminator: d,
        fields,
    };
    let vm = e(u8::from(!native), vec![]);
    scrypto_encode(&e(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![e(1, vec![e(0, vec![vm])]), e(1, vec![])],
        }],
    ))
    .unwrap()
}

/// Touches (package, version, place, hash byte, deleted), each hash's VM type and code.
pub(crate) fn store_with(touches: &[(NodeId, u64, u32, u8, bool)]) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), false).unwrap();
    let mut rows = Batch::new(1, 1);
    for &(p, version, place, b, deleted) in touches {
        rows.put(
            Table::PackageCodeTouch,
            package_touch_key(p.as_bytes(), version, place),
            [&[b; 32][..], &[u8::from(deleted)]].concat(),
        );
        let key = scrypto_encode(&Hash([b; 32])).unwrap();
        rows.put(
            Table::Substate,
            substate_key(p.as_bytes(), 69, &key, version),
            vm_entry(b == 9),
        );
        rows.put(Table::PackageCode, vec![b; 32], vec![b, b]);
    }
    store.commit(&rows).unwrap();
    (dir, store)
}

#[test]
fn a_later_write_moves_a_code_first_and_a_deletion_drops_it() {
    let p = package(1);
    let (_dir, store) = store_with(&[
        (p, 10, 0, 1, false),
        (p, 10, 1, 2, false),
        (p, 10, 2, 3, false),
        (p, 20, 0, 1, false),
        (p, 30, 0, 2, true),
        (package(2), 15, 0, 7, false),
    ]);
    let order = |at| code_order(&store.view(), &p, at).unwrap();
    assert_eq!(order(20), [[1; 32], [3; 32], [2; 32]]);
    assert_eq!(order(19), [[3; 32], [2; 32], [1; 32]]);
    assert_eq!(order(30), [[1; 32], [3; 32]]);
    assert!(order(9).is_empty());
}

#[test]
fn a_page_lists_the_vm_type_and_the_code_and_is_none_when_empty() {
    let p = package(1);
    let (_dir, store) = store_with(&[(p, 10, 0, 9, false), (p, 10, 1, 4, false)]);
    let state = |v| LedgerState {
        network: "mainnet".into(),
        state_version: v,
        proposer_round_timestamp: String::new(),
        epoch: 1,
        round: 1,
    };
    let page = codes_page(&store.view(), (&p, "package_x".into()), state(10), (0, 1))
        .unwrap()
        .unwrap();
    let json = serde_json::to_value(&page).unwrap();
    assert_eq!(json["total_count"], 2);
    assert!(json["next_cursor"].is_string());
    assert_eq!(
        json["items"],
        serde_json::json!([{
            "vm_type": "ScryptoV1",
            "code_hash_hex": "04".repeat(32),
            "code_hex": "0404",
        }])
    );
    let second = codes_page(&store.view(), (&p, "package_x".into()), state(10), (1, 1))
        .unwrap()
        .unwrap();
    assert_eq!(second.items[0].vm_type, "Native");
    assert!(second.next_cursor.is_none());
    assert!(
        codes_page(&store.view(), (&p, "package_x".into()), state(9), (0, 1))
            .unwrap()
            .is_none()
    );
    assert!(
        codes_page(&store.view(), (&p, "package_x".into()), state(10), (2, 1))
            .unwrap()
            .is_none()
    );
}
