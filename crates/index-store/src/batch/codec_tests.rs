//! Each layout against the bytes it was written by hand before it had a function, for many
//! random inputs, and each decoder against its encoder.

use super::*;
use radixd_testdata::fuzz::Rng;

#[test]
fn every_layout_matches_its_hand_written_bytes_and_decodes_back() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2_000 {
        let (node, other) = (rng.bytes::<30>(), rng.bytes::<30>());
        let entry = rng.bytes::<60>();
        let key = rng.vec(40);
        let (version, place) = (rng.next_u64(), u32::try_from(rng.next_u64() >> 32).unwrap());

        let (fee, tip) = (rng.bytes::<24>(), rng.bytes::<24>());
        assert_eq!(tx_fee_value(fee, tip), [&fee[..], &tip].concat());

        let versioned = versioned_key(&key, version);
        assert_eq!(versioned, [&key[..], &version.to_be_bytes()].concat());
        assert_eq!(decode_versioned_key(&versioned, &key), Some(version));

        assert_eq!(u64_value(version), version.to_be_bytes().to_vec());
        assert_eq!(decode_u64_value(&u64_value(version)), Some(version));

        let map = map_entry_key(&node, &key, version);
        assert_eq!(map, [&node[..], &key, &version.to_be_bytes()].concat());

        let first = first_seen_value(version, place);
        assert_eq!(
            first,
            [&version.to_be_bytes()[..], &place.to_be_bytes()].concat()
        );
        assert_eq!(decode_first_seen(&first), Some((version, place)));
        let order = first_seen_order_key(&node, version, place, &key);
        assert_eq!(
            decode_first_seen_order_key(&order),
            Some((node, version, place, &key[..]))
        );

        let parent = parent_value(&node, other[0]);
        assert_eq!(parent, [&node[..], &[other[0]]].concat());
        assert_eq!(decode_parent(&parent), Some((node, other[0])));

        let defined = locker_entry_value(version, &other);
        assert_eq!(defined, [&version.to_be_bytes()[..], &other].concat());
        assert_eq!(decode_locker_entry(&defined), Some((version, other)));

        let vault_key = locker_vault_key(&entry, version, place);
        assert_eq!(
            vault_key,
            [&entry[..], &version.to_be_bytes(), &place.to_be_bytes()].concat()
        );
        assert_eq!(
            decode_locker_vault_key(&vault_key),
            Some((entry, version, place))
        );
        let vault = locker_vault_value(&node, &other);
        assert_eq!(vault, [&node[..], &other].concat());
        assert_eq!(decode_locker_vault_value(&vault), Some((node, other)));
    }
}

#[test]
fn node_keyed_layouts_match_their_hand_written_bytes_and_decode_back() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2_000 {
        let (node, other) = (rng.bytes::<30>(), rng.bytes::<30>());
        let key = rng.vec(40);
        let version = rng.next_u64();
        let hash = rng.bytes::<32>();
        assert_eq!(node_entry_key(&node, &key), [&node[..], &key].concat());
        assert_eq!(schema_row_key(&node, &hash), [&node[..], &hash].concat());
        let named = blueprint_type_value(&hash, &key);
        assert_eq!(named, [&hash[..], &key].concat());
        assert_eq!(decode_blueprint_type(&named), Some((hash, &key[..])));

        let third = rng.bytes::<30>();
        let owned = entity_vault_key(&node, &other, &third);
        assert_eq!(owned, [node, other, third].concat());
        assert_eq!(decode_entity_vault_key(&owned), Some((node, other, third)));

        let written = history_by_version_key(version, &node);
        assert_eq!(written, [&version.to_be_bytes()[..], &node].concat());
        assert_eq!(
            decode_history_by_version_key(&written),
            Some((version, node))
        );
    }
}

#[test]
fn package_and_substate_layouts_match_their_hand_written_bytes_and_decode_back() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2_000 {
        let (node, other) = (rng.bytes::<30>(), rng.bytes::<30>());
        let key = rng.vec(40);
        let (version, place) = (rng.next_u64(), u32::try_from(rng.next_u64() >> 32).unwrap());
        let hash = rng.bytes::<32>();
        let deleted = place % 2 == 1;
        let touch = code_touch_value(&hash, deleted);
        assert_eq!(touch, [&hash[..], &[u8::from(deleted)]].concat());
        assert_eq!(decode_code_touch(&touch), Some((hash, deleted)));
        let touch_key = package_touch_key(&node, version, place);
        assert_eq!(
            decode_package_touch_key(&touch_key),
            Some((node, version, place))
        );
        let named = blueprint_type_key(&node, "Shop", "Ticket");
        assert_eq!(named, [&node[..], b"Shop\0Ticket"].concat());

        let substate = substate_key(&node, other[0], &key, version);
        assert_eq!(
            substate,
            [&node[..], &[other[0]], &key, &version.to_be_bytes()].concat()
        );
        assert_eq!(
            substate_prefix(&node, other[0], &key),
            substate[..substate.len() - 8]
        );
        assert_eq!(
            decode_substate_key(&substate),
            Some((node, other[0], &key[..], version))
        );
    }
}

#[test]
fn vault_and_id_layouts_match_their_hand_written_bytes_and_decode_back() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..2_000 {
        let vault = rng.bytes::<30>();
        let key = rng.vec(40);
        let (version, place) = (rng.next_u64(), u32::try_from(rng.next_u64() >> 32).unwrap());
        let sighting = [&version.to_be_bytes()[..], &place.to_be_bytes()].concat();

        let owned = entity_vault_value(version, place);
        assert_eq!(owned, sighting);
        assert_eq!(decode_entity_vault(&owned), Some((version, place)));

        let here = nf_location_value(version, Some(&vault));
        assert_eq!(here, [&version.to_be_bytes()[..], &vault].concat());
        assert_eq!(decode_nf_location(&here), Some((version, Some(vault))));
        let burned = nf_location_value(version, None);
        assert_eq!(burned, version.to_be_bytes());
        assert_eq!(decode_nf_location(&burned), Some((version, None)));

        for held in [false, true] {
            let flag = [u8::from(held)];
            let entry = nf_entry_value(version, place, held);
            assert_eq!(entry, [&sighting[..], &flag].concat());
            assert_eq!(decode_nf_entry(&entry), Some((version, place, held)));
            let order = nf_order_value(held, &key);
            assert_eq!(order, [&flag[..], &key].concat());
            assert_eq!(decode_nf_order_value(&order), Some((held, &key[..])));
        }
        assert_eq!(
            nf_order_key(&vault, version, place),
            [&vault[..], &sighting].concat()
        );
    }
    // A vault cut short, a sighting with no flag and one with a byte too many.
    assert_eq!(decode_nf_location(&[0; 8 + 29]), None);
    assert_eq!(decode_nf_entry(&[0; 12]), None);
    assert_eq!(decode_nf_entry(&[0; 14]), None);
}

#[test]
fn malformed_rows_decode_to_none() {
    let key = versioned_key(b"node", 7);
    assert_eq!(decode_versioned_key(&key, b"nope"), None);
    assert_eq!(decode_versioned_key(&key[..key.len() - 1], b"node"), None);
    assert_eq!(
        decode_versioned_key(&[&key[..], &[0]].concat(), b"node"),
        None
    );
    assert_eq!(decode_u64_value(&[0; 7]), None);
    assert_eq!(decode_u64_value(&[0; 9]), None);
    assert_eq!(decode_parent(&[]), None);
    assert_eq!(decode_parent(&[0; 30]), None);
    assert_eq!(decode_parent(&[0; 32]), None);
    assert_eq!(decode_locker_entry(&[0; 37]), None);
    assert_eq!(decode_locker_entry(&[0; 39]), None);
    assert_eq!(decode_locker_vault_key(&[0; 71]), None);
    assert_eq!(decode_locker_vault_key(&[0; 73]), None);
    assert_eq!(decode_locker_vault_value(&[0; 59]), None);
    assert_eq!(decode_locker_vault_value(&[0; 61]), None);
}

#[test]
fn malformed_package_and_node_rows_decode_to_none() {
    assert_eq!(decode_blueprint_type(&[0; 31]), None);
    assert_eq!(decode_entity_vault_key(&[0; 89]), None);
    assert_eq!(decode_entity_vault_key(&[0; 91]), None);
    assert_eq!(decode_history_by_version_key(&[0; 37]), None);
    assert_eq!(decode_history_by_version_key(&[0; 39]), None);
    assert_eq!(decode_code_touch(&[0; 32]), None);
    assert_eq!(decode_code_touch(&[0; 34]), None);
    assert_eq!(decode_code_touch(&[2; 33]), None);
    assert_eq!(decode_package_touch_key(&[0; 41]), None);
    assert_eq!(decode_package_touch_key(&[0; 43]), None);
    assert_eq!(decode_substate_key(&[0; 38]), None);
}

#[test]
fn malformed_sightings_decode_to_none() {
    assert_eq!(decode_first_seen(&[0; 11]), None);
    assert_eq!(decode_first_seen(&[0; 13]), None);
    assert_eq!(decode_nf_entry(&[0; 12]), None);
    assert_eq!(decode_nf_entry(&[0; 14]), None);
}

#[test]
fn a_node_entry_key_and_a_versioned_key_come_apart_where_they_were_joined() {
    let (node, key) = ([3u8; 30], [5u8, 6]);
    let entry = node_entry_key(&node, &key);
    assert_eq!(decode_node_entry_key(&entry), Some((node, &key[..])));
    assert_eq!(decode_node_entry_key(&node), Some((node, &[][..])));
    assert_eq!(decode_node_entry_key(&node[1..]), None);
    let row = map_entry_key(&node, &key, 9);
    assert_eq!(split_versioned_key(&row), Some((&entry[..], 9)));
    assert_eq!(split_versioned_key(&version_key(9)), Some((&[][..], 9)));
    assert_eq!(split_versioned_key(&[0; 7]), None);
    assert_eq!(version_key(258), [0, 0, 0, 0, 0, 0, 1, 2]);
    assert_eq!(decode_version_key(&version_key(258)), Some(258));
    assert_eq!(decode_version_key(&[0; 7]), None);
    assert_eq!(decode_version_key(&[0; 9]), None);
}

#[test]
fn balances_and_id_data_match_their_hand_written_bytes_and_decode_back() {
    let balance = vault_balance_value([7; 24], 0x0102);
    assert_eq!(balance, [&[7; 24][..], &[0, 0, 0, 0, 0, 0, 1, 2]].concat());
    assert_eq!(decode_vault_balance(&balance), Some(([7; 24], 0x0102)));
    assert_eq!(decode_vault_balance(&balance[..31]), None);
    assert_eq!(decode_vault_balance(&[&balance[..], &[0]].concat()), None);

    assert_eq!(nf_data_value(Some(&[9, 8])), [1, 9, 8]);
    assert_eq!(nf_data_value(None), [0]);
    assert_eq!(decode_nf_data(&[1, 9, 8]), Some(Some(&[9, 8][..])));
    assert_eq!(decode_nf_data(&[1]), Some(Some(&[][..])));
    assert_eq!(decode_nf_data(&[0]), Some(None));
    for malformed in [&[][..], &[0, 9], &[2, 9]] {
        assert_eq!(decode_nf_data(malformed), None);
    }
}

#[test]
fn a_subintent_row_matches_its_hand_written_bytes_and_decodes_back() {
    let row = subintent_value(0x0102, &[7; 32]);
    assert_eq!(row, [&[0, 0, 0, 0, 0, 0, 1, 2][..], &[7; 32]].concat());
    assert_eq!(decode_subintent(&row), Some((0x0102, [7; 32])));
    assert_eq!(decode_subintent(&row[..39]), None);
    assert_eq!(decode_subintent(&[&row[..], &[0]].concat()), None);
    assert_eq!(decode_subintent(&[0; 7]), None);
}

#[test]
fn a_marker_key_matches_its_hand_written_bytes_and_none_starts_another_s() {
    let (a, b) = ([7; 30], [8; 30]);
    let vault = |event, emitter, resource| Marker::VaultEvent {
        event,
        emitter,
        resource,
    };
    let (out, into) = (VaultEvent::Withdrawal, VaultEvent::Deposit);
    let expected: Vec<(Marker, Vec<u8>)> = vec![
        (Marker::User, vec![0]),
        (Marker::EpochChange, vec![1]),
        (Marker::System, vec![2]),
        (Marker::Failed, vec![3]),
        (Marker::Affected(a), [&[4][..], &a].concat()),
        (Marker::Emitter(a), [&[5][..], &a].concat()),
        (Marker::DepositedInto(a), [&[6][..], &a].concat()),
        (Marker::WithdrawnFrom(a), [&[7][..], &a].concat()),
        (Marker::Badge(a), [&[8][..], &a].concat()),
        (Marker::Resource(a), [&[9][..], &a].concat()),
        (Marker::OwnerCall(a), [&[10][..], &a].concat()),
        (Marker::BalanceChange(a), [&[11][..], &a].concat()),
        (Marker::Class(1), vec![12, 1]),
        (Marker::MostSpecificClass(1), vec![13, 1]),
        (vault(out, None, None), vec![14]),
        (vault(out, Some(a), None), [&[15][..], &a].concat()),
        (vault(out, None, Some(b)), [&[16][..], &b].concat()),
        (vault(out, Some(a), Some(b)), [&[17][..], &a, &b].concat()),
        (vault(into, None, None), vec![18]),
        (vault(into, Some(a), None), [&[19][..], &a].concat()),
        (vault(into, None, Some(b)), [&[20][..], &b].concat()),
        (vault(into, Some(a), Some(b)), [&[21][..], &a, &b].concat()),
    ];
    for (i, (marker, prefix)) in expected.iter().enumerate() {
        assert_eq!(&marker_prefix(*marker), prefix);
        let key = marker_key(*marker, 0x0102);
        assert_eq!(key, [&prefix[..], &[0, 0, 0, 0, 0, 0, 1, 2]].concat());
        assert_eq!(decode_marker_version(prefix, &key), Some(0x0102));
        assert_eq!(decode_marker_version(prefix, &key[..key.len() - 1]), None);
        assert_eq!(
            decode_marker_version(prefix, &[&key[..], &[0]].concat()),
            None
        );
        for (j, (_, other)) in expected.iter().enumerate() {
            assert_eq!(key.starts_with(other), i == j);
        }
    }
}

#[test]
fn a_role_badge_key_gives_its_badge_and_entity_back() {
    let entity = [7; 30];
    let key = [&[92, 1][..], &entity].concat();
    assert_eq!(decode_role_badge_key(&key), Some((&[92, 1][..], entity)));
    assert_eq!(decode_role_badge_key(&entity[1..]), None);
}
