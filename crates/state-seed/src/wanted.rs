//! Which keys some row waits on, asked for every write of the ledger.

use std::hash::{DefaultHasher, Hash, Hasher};

/// Bits of [`Wanted`]: 16 MiB, for which two million keys pass one in 70,000 others.
const WANTED_BITS: u64 = 1 << 27;

/// Bits each key sets.
const PROBES: u64 = 4;

/// Which keys some row waits on, as a Bloom filter of a fixed size: nearly every write of the
/// ledger dates nothing, and the threads drop it here instead of handing it on to be looked up,
/// one after another, in the pending maps (which decide: a key let through by chance finds none).
pub(crate) struct Wanted(Vec<u64>);

impl Wanted {
    pub(crate) fn new() -> Self {
        Self(vec![0; usize::try_from(WANTED_BITS / 64).unwrap_or(0)])
    }

    /// Each probe's word and bit.
    fn places(key: &[u8]) -> impl Iterator<Item = (usize, u64)> {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let hash = hasher.finish();
        let step = hash.rotate_left(32) | 1;
        (0..PROBES).map(move |i| {
            let bit = hash.wrapping_add(i.wrapping_mul(step)) % WANTED_BITS;
            (usize::try_from(bit / 64).unwrap_or(0), 1 << (bit % 64))
        })
    }

    pub(crate) fn add(&mut self, key: &[u8]) {
        for (word, bit) in Self::places(key) {
            self.0
                .get_mut(word)
                .into_iter()
                .for_each(|word| *word |= bit);
        }
    }

    /// Whether a row may wait on `key`; never `false` for one that does.
    pub(crate) fn has(&self, key: &[u8]) -> bool {
        Self::places(key).all(|(word, bit)| self.0.get(word).is_some_and(|word| word & bit != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::Wanted;

    #[test]
    fn every_key_added_is_wanted_and_hardly_any_other() {
        let mut wanted = Wanted::new();
        let key = |n: u64| n.to_be_bytes();
        assert!(!wanted.has(&key(0)));
        for n in 0..200_000 {
            wanted.add(&key(n));
        }
        assert!((0..200_000).all(|n| wanted.has(&key(n))));
        let by_chance = (200_000..400_000).filter(|n| wanted.has(&key(*n))).count();
        assert!(by_chance < 10, "{by_chance}");
    }
}
