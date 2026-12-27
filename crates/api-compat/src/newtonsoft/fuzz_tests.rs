//! Fuzzing of the request-body reader, which any local process (and a web page, through a
//! cross-site "simple" POST) can reach: the Gateway's recorded odd bodies on every route,
//! mutated byte by byte and with JSON structure inserted, are either read or refused with
//! model errors, never a panic, each in bounded time, and the same body always gets the same
//! answer. Deterministic (fixed seed); `RADIXD_FUZZ_CASES` raises the number of cases.

use std::time::{Duration, Instant};

use super::*;
use crate::support_tests::mutate;
use radixd_testdata::fuzz::{CASES, Rng, cases};

/// Slower than this for one body is a bug, even instrumented for coverage (measured: 3 M
/// mutated bodies in about 6 s in release, none over 200 ms).
const SLOWEST: Duration = Duration::from_secs(2);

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
    let cases = cases(CASES);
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
