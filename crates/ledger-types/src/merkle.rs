//! The root of the node's one-shot merkle tree (`compute_merkle_root` over an `AccuTree` started
//! empty): leaves paired left to right, a missing right sibling is the zero hash, a parent is
//! `blake2b_256(left ‖ right)`, and no leaves give the zero hash. One leaf is its own root.

use radix_common::crypto::{Hash, blake2b_256_hash};

/// The merkle root of `leaves`, as the node computes it for a receipt's changes and events.
#[must_use]
pub fn merkle_root(leaves: &[Hash]) -> Hash {
    let zero = Hash([0; Hash::LENGTH]);
    let mut level: Vec<Hash> = leaves.to_vec();
    if level.is_empty() {
        return zero;
    }
    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|pair| {
                let right = pair.get(1).unwrap_or(&zero);
                blake2b_256_hash([&pair[0].0[..], &right.0[..]].concat())
            })
            .collect();
    }
    level[0]
}
