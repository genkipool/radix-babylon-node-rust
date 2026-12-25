//! What every seeded fuzz test shares: a small generator that gives the same inputs on every run,
//! without a dependency, and the number of cases (`RADIXD_FUZZ_CASES`, which the long fuzz runs
//! raise).

/// An xorshift64* generator. Seeded by hand, so a failing input comes back on the next run.
#[derive(Debug, Clone)]
pub struct Rng(pub u64);

impl Rng {
    /// The next 64 random bits. A zero seed stays zero: seed with any other value.
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number in `0..n` (0 when `n` is 0).
    pub fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next_u64() % (n.max(1) as u64)).unwrap_or(0)
    }

    /// One random byte.
    pub fn byte(&mut self) -> u8 {
        self.next_u64().to_le_bytes()[0]
    }

    /// `N` random bytes.
    pub fn bytes<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| self.byte())
    }

    /// Random bytes, fewer than `below` of them (none when `below` is 0 or 1).
    pub fn vec(&mut self, below: usize) -> Vec<u8> {
        let len = self.below(below);
        (0..len).map(|_| self.byte()).collect()
    }

    /// One item of a list that is not empty.
    ///
    /// # Panics
    /// When `from` is empty.
    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

/// How many cases a fuzz test runs: `RADIXD_FUZZ_CASES` when set to a number, else `default`.
#[must_use]
pub fn cases(default: usize) -> usize {
    cases_from(std::env::var("RADIXD_FUZZ_CASES").ok().as_deref(), default)
}

fn cases_from(value: Option<&str>, default: usize) -> usize {
    value.and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// The usual number of cases: enough to find shallow bugs on every `cargo test`.
pub const CASES: usize = 20_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers_and_they_stay_in_range() {
        let (mut a, mut b) = (Rng(0x5eed), Rng(0x5eed));
        let first: Vec<u64> = (0..4).map(|_| a.next_u64()).collect();
        assert_eq!(first, (0..4).map(|_| b.next_u64()).collect::<Vec<_>>());
        // xorshift64*, worked out by hand: the inputs every seeded test saw before stay the same.
        assert_eq!(first[..2], [0x970d_7842_0bec_184a, 0xc7e2_c283_945e_48d8]);
        assert!(first.windows(2).all(|w| w[0] != w[1]));
        for n in [1, 2, 7, 1000] {
            assert!((0..200).all(|_| a.below(n) < n));
        }
        assert_eq!(a.below(0), 0);
        let seen: std::collections::BTreeSet<u8> =
            (0..2000).map(|_| a.pick(&[3u8, 5, 9])).collect();
        assert_eq!(seen, [3, 5, 9].into());
        assert!((0..200).map(|_| a.byte()).any(|x| x > 127));
        let lengths: std::collections::BTreeSet<usize> = (0..500).map(|_| a.vec(4).len()).collect();
        assert_eq!(lengths, [0, 1, 2, 3].into());
        assert!(a.vec(0).is_empty());
        let mut c = Rng(0x5eed);
        assert_eq!(c.bytes::<2>(), [0x4a, 0xd8]);
    }

    #[test]
    fn the_number_of_cases_comes_from_the_variable_when_it_is_a_number() {
        assert_eq!(cases_from(Some("5"), 7), 5);
        assert_eq!(cases_from(Some("many"), 7), 7);
        assert_eq!(cases_from(None, 7), 7);
        let set = std::env::var("RADIXD_FUZZ_CASES").ok();
        assert_eq!(cases(7), cases_from(set.as_deref(), 7));
    }
}
