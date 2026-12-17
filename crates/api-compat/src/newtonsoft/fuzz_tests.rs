//! Fuzzing of the request-body reader, which any local process (and a web page, through a
//! cross-site "simple" POST) can reach: the Gateway's recorded odd bodies on every route,
//! mutated byte by byte and with JSON structure inserted, are either read or refused with
//! model errors, never a panic, each in bounded time, and the same body always gets the same
//! answer. Deterministic (fixed seed); `RADIXD_FUZZ_CASES` raises the number of cases.

use std::time::{Duration, Instant};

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

/// What a mutation inserts: JSON structure, escapes, comments, the reader's constructors and
/// literals, a huge exponent and a byte that is not UTF-8.
const PIECES: [&[u8]; 16] = [
    b"{",
    b"}",
    b"[",
    b"]",
    b"\"",
    b",",
    b":",
    b"\\u",
    b"/*",
    b"//",
    b"new Date(",
    b"'",
    b"1e999999",
    b"\xff",
    b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
    b"NaN",
];

/// Slower than this for one body is a bug, even instrumented for coverage (measured: 3 M
/// mutated bodies in about 6 s in release, none over 200 ms).
const SLOWEST: Duration = Duration::from_secs(2);

fn mutate(rng: &mut Rng, body: &str) -> String {
    let mut b = body.as_bytes().to_vec();
    for _ in 0..=rng.below(4) {
        let at = rng.below(b.len() + 1);
        match rng.below(3) {
            0 => {
                let piece = PIECES[rng.below(PIECES.len())];
                b.splice(at..at, piece.iter().copied());
            }
            1 if at < b.len() => {
                b.remove(at);
            }
            _ if at < b.len() => b[at] = rng.next().to_le_bytes()[0],
            _ => b.push(rng.next().to_le_bytes()[0]),
        }
    }
    String::from_utf8_lossy(&b).into_owned()
}

#[test]
fn mutated_recorded_bodies_are_read_or_refused_never_a_panic() {
    let bodies: Vec<(String, String)> = GATEWAY_ANSWERS
        .lines()
        .map(|line| {
            let case: Value = serde_json::from_str(line).unwrap();
            let field = |k: &str| case[k].as_str().unwrap().to_owned();
            (field("route"), field("body"))
        })
        .filter(|(route, _)| read_for(route, "{}").is_some())
        .collect();
    assert!(bodies.len() > 500, "{} recorded bodies", bodies.len());
    let cases = std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut read, mut refused) = (0usize, 0usize);
    for i in 0..cases {
        let (route, body) = &bodies[i % bodies.len()];
        let text = mutate(&mut rng, body);
        let started = Instant::now();
        let answer = read_for(route, &text).unwrap();
        assert!(started.elapsed() < SLOWEST, "{route} {text:?}");
        assert_eq!(read_for(route, &text).unwrap(), answer, "{route} {text:?}");
        match answer {
            Ok(_) => read += 1,
            Err(_) => refused += 1,
        }
    }
    // Both outcomes are reached, so the mutations are neither all fatal nor all harmless.
    assert!(read > 0 && refused > 0, "read {read}, refused {refused}");
}
