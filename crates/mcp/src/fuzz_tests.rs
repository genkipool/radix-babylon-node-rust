//! Fuzzing of the JSON-RPC handler (plan F1-6): valid requests, mutated byte by byte and field by
//! field, never make it panic, and every answer is one JSON-RPC 2.0 response for the request's
//! id. Deterministic (fixed seeds). `RADIXD_FUZZ_CASES` raises the number of cases.

use serde_json::{Value, json};

use super::*;

struct Fake;

impl Tools for Fake {
    fn config_writable(&self) -> bool {
        true
    }
    fn status(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1, "phase": "running" }))
    }
    fn config(&self) -> Result<Value, String> {
        Err("unreadable".to_owned())
    }
    fn storage(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1 }))
    }
    fn doctor(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1 }))
    }
    fn sync(&self) -> Result<Value, String> {
        Ok(json!({ "versions_behind": 0 }))
    }
    fn peers(&self) -> Result<Value, String> {
        Ok(json!({ "peers": 3 }))
    }
    fn metrics(&self, prefix: &str) -> Result<Value, String> {
        Ok(json!({ "prefix": prefix }))
    }
    fn act(&self, _op: &Operation) -> Result<Value, String> {
        Err("refused".to_owned())
    }
}

/// xorshift64*: small, fast and the same on every machine.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub(crate) fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap_or(0)
    }
}

pub(crate) fn cases() -> usize {
    std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000)
}

const CORPUS: &[&str] = &[
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    r#"{"jsonrpc":"2.0","id":"a","method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
    r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"node_status","arguments":{}}}"#,
    r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"config_effective"}}"#,
    r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"storage_status","arguments":{"x":1}}}"#,
    r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#,
    r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
];

/// Values that stress a decoder: every JSON type, edges of numbers, odd text, nesting.
fn odd_value(rng: &mut Rng) -> Value {
    match rng.below(14) {
        0 => Value::Null,
        1 => json!(true),
        2 => json!(-1),
        3 => json!(u64::MAX),
        4 => json!(1.5e308),
        5 => json!(""),
        6 => json!("\u{0}\u{feff}\u{1f512}"),
        7 => json!("x".repeat(rng.below(5000))),
        8 => json!([]),
        9 => json!({}),
        10 => json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "1999-01-01" } }),
        11 => json!({ "name": "node_status", "arguments": [1, 2] }),
        12 => {
            let mut v = json!(0);
            for _ in 0..rng.below(100) {
                v = json!([v]);
            }
            v
        }
        _ => json!("tools/call"),
    }
}

fn mutate(rng: &mut Rng) -> String {
    let base = CORPUS[rng.below(CORPUS.len())];
    match rng.below(3) {
        // Bytes: flip, cut, repeat, insert.
        0 => {
            let mut b = base.as_bytes().to_vec();
            for _ in 0..=rng.below(4) {
                let at = rng.below(b.len());
                match rng.below(4) {
                    0 => b[at] ^= 1 << rng.below(8),
                    1 => b.truncate(at),
                    2 => b.insert(at, b"{}[]\":,\\0x"[rng.below(10)]),
                    _ => {
                        b.remove(at.min(b.len().saturating_sub(1)));
                    }
                }
                if b.is_empty() {
                    break;
                }
            }
            String::from_utf8_lossy(&b).into_owned()
        }
        // Fields: replace or add one with an odd value.
        1 => {
            let mut v: Value = serde_json::from_str(base).unwrap_or(Value::Null);
            let keys = ["id", "method", "params", "jsonrpc", "extra"];
            let key = keys[rng.below(keys.len())];
            let odd = odd_value(rng);
            if let Some(obj) = v.as_object_mut() {
                obj.insert(key.to_owned(), odd);
            }
            v.to_string()
        }
        // Inside params.
        _ => {
            let mut v: Value = serde_json::from_str(base).unwrap_or(Value::Null);
            let keys = ["name", "arguments", "protocolVersion", "_meta"];
            let key = keys[rng.below(keys.len())];
            let odd = odd_value(rng);
            if let Some(params) = v.get_mut("params").and_then(Value::as_object_mut) {
                params.insert(key.to_owned(), odd);
            }
            v.to_string()
        }
    }
}

/// The answer is one JSON-RPC 2.0 response with a result or an error, for the request's id.
fn check(line: &str, answer: Option<&str>) {
    let request: Option<Value> = serde_json::from_str(line).ok();
    let id = request.as_ref().and_then(|r| r.get("id").cloned());
    let has_method = request
        .as_ref()
        .is_some_and(|r| r.get("method").is_some_and(Value::is_string));
    let Some(answer) = answer else {
        assert!(
            request.is_some() && (id.is_none() || !has_method),
            "unanswered request: {line}"
        );
        return;
    };
    assert!(!answer.contains('\n'), "an answer is one line");
    let v: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
    assert_eq!(v["jsonrpc"], "2.0", "{line} -> {answer}");
    assert!(
        v.get("result").is_some() != v.get("error").is_some(),
        "{answer}"
    );
    if let Some(e) = v.get("error") {
        assert!(e["code"].is_i64() && e["message"].is_string(), "{answer}");
    }
    let expected = match (&request, id) {
        (Some(_), Some(id)) if has_method => id,
        _ => Value::Null,
    };
    assert_eq!(v["id"], expected, "{line} -> {answer}");
}

#[test]
fn mutated_requests_never_panic_and_always_get_a_well_formed_answer() {
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    for _ in 0..cases() {
        let line = mutate(&mut rng);
        let answer = handle(&line, &Fake);
        check(&line, answer.as_deref());
    }
}

#[test]
fn random_bytes_and_oversized_lines_are_refused_cleanly() {
    let mut rng = Rng(0x5eed_1234_abcd_0002);
    for _ in 0..cases() / 4 {
        let len = rng.below(200);
        let bytes: Vec<u8> = (0..len).map(|_| (rng.next() & 0xff) as u8).collect();
        let line = String::from_utf8_lossy(&bytes).into_owned();
        check(&line, handle(&line, &Fake).as_deref());
    }
    let long = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"{}"}}"#,
        "x".repeat(MAX_LINE_BYTES)
    );
    let answer = handle(&long, &Fake).unwrap_or_default();
    assert!(answer.contains("line too long"));
}
