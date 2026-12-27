//! The ledger's epoch-scoped accumulators (`EpochAwareAccuTreeFactory` in the node): within an
//! epoch the tree's leaves are the previous epoch's root, then one hash per transaction after the
//! epoch-change transaction; the root after each transaction is what the signed proofs carry
//! (`receipt_root` over consensus receipt hashes, `transaction_root` over ledger transaction
//! hashes). Kept as a frontier, so each append and each root is O(log n) and memory stays small.

use radix_common::crypto::{Hash, blake2b_256_hash};

const ZERO: Hash = Hash([0; Hash::LENGTH]);

fn merge(left: &Hash, right: &Hash) -> Hash {
    blake2b_256_hash([&left.0[..], &right.0[..]].concat())
}

/// One epoch's tree, appended to one leaf at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochAccumulator {
    leaves: u64,
    /// The root of a complete left subtree waiting for its right sibling, per level.
    frontier: Vec<Hash>,
}

impl EpochAccumulator {
    /// A new epoch: its first leaf is the root the previous epoch ended with (zero before
    /// genesis).
    #[must_use]
    pub fn new(previous_epoch_root: Hash) -> Self {
        let mut tree = Self {
            leaves: 0,
            frontier: Vec::new(),
        };
        tree.add_leaf(previous_epoch_root);
        tree
    }

    /// Appends a leaf and returns the root after it.
    pub fn add_leaf(&mut self, leaf: Hash) -> Hash {
        let mut node = leaf;
        let mut level = 0;
        while (self.leaves >> level) & 1 == 1 {
            node = merge(&self.frontier[level], &node);
            level = level.saturating_add(1);
        }
        if level == self.frontier.len() {
            self.frontier.push(node);
        } else {
            self.frontier[level] = node;
        }
        self.leaves = self.leaves.saturating_add(1);
        self.root()
    }

    /// The root now: the tree is as high as its leaves need, and a missing right sibling is the
    /// zero hash at every level.
    #[must_use]
    pub fn root(&self) -> Hash {
        // `new` gives every tree its first leaf; were there none, the frontier is empty: zero.
        let n = self.leaves;
        let height = u64::BITS.saturating_sub(n.saturating_sub(1).leading_zeros());
        let mut right: Option<Hash> = None;
        for (level, left) in self.frontier.iter().enumerate().take(height as usize) {
            right = if (n >> level) & 1 == 1 {
                Some(merge(left, right.as_ref().unwrap_or(&ZERO)))
            } else {
                right.map(|r| merge(&r, &ZERO))
            };
        }
        // No partial right side: the leaves fill a whole tree, whose root waits one level up.
        right.unwrap_or_else(|| self.frontier.get(height as usize).copied().unwrap_or(ZERO))
    }
}
