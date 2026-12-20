//! Each layout against the bytes it was written by hand before it had a function, for many
//! random inputs, and each decoder against its encoder.

use super::*;

/// A small xorshift: the same inputs every run, without a dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| self.next().to_le_bytes()[0])
    }

    fn tail(&mut self) -> Vec<u8> {
        let len = usize::try_from(self.next() % 40).unwrap();
        (0..len).map(|_| self.next().to_le_bytes()[0]).collect()
    }
}

#[test]
fn every_layout_matches_its_hand_written_bytes_and_decodes_back() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2_000 {
        let (node, other) = (rng.bytes::<30>(), rng.bytes::<30>());
        let entry = rng.bytes::<60>();
        let key = rng.tail();
        let (version, place) = (rng.next(), u32::try_from(rng.next() >> 32).unwrap());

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
    assert_eq!(decode_locker_entry(&[0; 37]), None);
    assert_eq!(decode_locker_entry(&[0; 39]), None);
    assert_eq!(decode_locker_vault_key(&[0; 71]), None);
    assert_eq!(decode_locker_vault_key(&[0; 73]), None);
    assert_eq!(decode_locker_vault_value(&[0; 59]), None);
    assert_eq!(decode_locker_vault_value(&[0; 61]), None);
}
