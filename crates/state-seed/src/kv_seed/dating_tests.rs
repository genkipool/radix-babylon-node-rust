#![allow(clippy::unwrap_used, reason = "test")]

use super::Dating;
use crate::pending::Spill;

#[test]
fn a_dating_comes_back_from_its_bytes_and_bad_bytes_are_refused() {
    for last in [None, Some(7)] {
        for first in [None, Some((3, 9))] {
            let d = Dating {
                leaf: 11,
                last,
                first,
            };
            let back = Dating::from_bytes(&d.to_bytes()).unwrap();
            assert_eq!(
                (back.leaf, back.last, back.first),
                (d.leaf, d.last, d.first)
            );
        }
    }
    let leaf = 11u64.to_be_bytes();
    for bad in [
        &leaf[..7],
        &leaf[..],
        &[&leaf[..], &[2]].concat()[..],
        &[&leaf[..], &[1, 0]].concat()[..],
        &[&leaf[..], &[0]].concat()[..],
        &[&leaf[..], &[0, 2]].concat()[..],
        &[&leaf[..], &[0, 1, 0, 0]].concat()[..],
    ] {
        assert!(Dating::from_bytes(bad).is_none(), "{bad:?}");
    }
}
