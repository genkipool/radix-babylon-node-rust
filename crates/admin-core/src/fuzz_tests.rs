//! Fuzzing of the admin socket's request line (plan §4.3): valid requests, mutated byte by byte,
//! never make `parse_request` panic, and whatever it accepts is one of the known requests with
//! exactly its fields, so it reads back the same once written again. Deterministic (fixed
//! seeds); `RADIXD_FUZZ_CASES` raises the number of cases.

use super::*;

/// xorshift64*: small, fast and the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap_or(0)
    }
}

fn cases() -> usize {
    std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000)
}

const SEEDS: &[&str] = &[
    r#"{"method":"status"}"#,
    r#"{"method":"node_restart"}"#,
    r#"{"method":"config_set","key":"metrics.enabled","value":"true"}"#,
];
const PIECES: &[&str] = &[
    "\"", "{", "}", ",", ":", "\\", "\\u0000", "method", "key", "value", "null", "é", "\n",
];

fn mutated(rng: &mut Rng, seed: &str) -> String {
    let mut chars: Vec<char> = seed.chars().collect();
    for _ in 0..=rng.below(4) {
        let at = rng.below(chars.len() + 1);
        if rng.below(2) == 0 || at == chars.len() {
            chars.splice(at..at, PIECES[rng.below(PIECES.len())].chars());
        } else {
            chars.remove(at);
        }
    }
    chars.into_iter().collect()
}

#[test]
fn an_accepted_request_is_exactly_a_known_one() {
    let mut rng = Rng(0x5eed_0010);
    for _ in 0..cases() {
        let seed = SEEDS[rng.below(SEEDS.len())];
        let line = mutated(&mut rng, seed);
        match parse_request(&line) {
            Ok(request) => {
                let again = serde_json::to_string(&request).unwrap_or_default();
                assert_eq!(parse_request(&again), Ok(request), "{line}");
            }
            Err(refusal) => assert!(
                ["bad-request", "too-long"].contains(&refusal.error.as_str()),
                "{line}"
            ),
        }
    }
}
