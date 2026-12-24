#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;

use super::{decode_versioned, unversioned};
use crate::NotAnEntry;

/// `Enum { version, [7u8; fields] }`.
fn wrapped(version: u8, fields: usize) -> Vec<u8> {
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: version,
        fields: vec![ScryptoValue::U8 { value: 7 }; fields],
    })
    .unwrap()
}

#[test]
fn only_a_first_version_payload_with_one_value_is_read() {
    assert_eq!(unversioned(&wrapped(0, 1)), Ok(vec![0x5c, 0x07, 7]));
    assert_eq!(decode_versioned::<u8>(&wrapped(0, 1)), Ok(7));
    // A second version, no value, two values, a bare value, a cut payload.
    let mut cut = wrapped(0, 1);
    cut.pop();
    let bare = scrypto_encode(&7u8).unwrap();
    for bad in [wrapped(1, 1), wrapped(0, 0), wrapped(0, 2), bare, cut] {
        assert_eq!(unversioned(&bad), Err(NotAnEntry), "{bad:?}");
        assert_eq!(decode_versioned::<u8>(&bad), Err(NotAnEntry), "{bad:?}");
    }
    // The right shape around a value of another type.
    assert_eq!(decode_versioned::<String>(&wrapped(0, 1)), Err(NotAnEntry));
}
