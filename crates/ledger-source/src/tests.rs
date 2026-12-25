use radixd_testdata::fuzz::{CASES, Rng, cases};
use serde_json::{Value, json};

use super::*;

const MAX: usize = 1 << 20;

fn item(v: i64) -> Value {
    json!({
        "state_version": v,
        "raw_ledger_transaction_base64": "AQID",
        "ledger_receipt_sbor_base64": "",
        "identifiers_sbor_base64": "+/8=",
    })
}

fn page(from: i64, top: i64, next: Option<i64>, versions: &[i64]) -> Vec<u8> {
    let mut p = json!({
        "from_state_version": from,
        "max_ledger_state_version": top,
        "transactions": versions.iter().map(|&v| item(v)).collect::<Vec<_>>(),
    });
    if let Some(n) = next {
        p["next_state_version"] = json!(n);
    }
    p.to_string().into_bytes()
}

#[test]
fn a_request_names_the_network_the_start_and_the_limit() {
    let body: Value = serde_json::from_str(&request("mainnet", 7, 1000).unwrap()).unwrap();
    assert_eq!(
        body,
        json!({"network": "mainnet", "from_state_version": 7, "limit": 1000})
    );
    assert_eq!(request("m", 0, 1), Err(RequestError::BadFrom(0)));
    assert_eq!(
        request("m", 1 << 63, 1),
        Err(RequestError::BadFrom(1 << 63))
    );
    assert!(request("m", (1 << 63) - 1, 1).is_ok());
    assert_eq!(request("m", 1, 0), Err(RequestError::BadLimit(0)));
    assert_eq!(request("m", 1, 1001), Err(RequestError::BadLimit(1001)));
    assert!(request("m", 1, 1).is_ok());
}

#[test]
fn a_good_page_is_decoded() {
    let p = parse_page(&page(5, 9, Some(7), &[5, 6]), 5, 2, MAX).unwrap();
    assert_eq!(p.max_ledger_state_version, 9);
    assert_eq!(p.next_state_version, Some(7));
    assert_eq!(p.transactions.len(), 2);
    assert_eq!(p.transactions[0].state_version, 5);
    assert_eq!(p.transactions[0].raw, [1, 2, 3]);
    assert!(p.transactions[0].receipt.is_empty());
    assert_eq!(p.transactions[1].identifiers, [0xfb, 0xff]);
}

#[test]
fn the_last_page_reaches_the_top_and_names_no_next() {
    let p = parse_page(&page(8, 9, None, &[8, 9]), 8, 5, MAX).unwrap();
    assert_eq!(p.next_state_version, None);
    // Asked past the top: nothing yet, and nothing next.
    let p = parse_page(&page(10, 9, None, &[]), 10, 5, MAX).unwrap();
    assert!(p.transactions.is_empty());
}

#[test]
fn a_page_that_does_not_add_up_is_refused() {
    let refuse =
        |body: Vec<u8>, from: u64, limit: u32| parse_page(&body, from, limit, MAX).unwrap_err();
    assert_eq!(
        refuse(page(6, 9, Some(7), &[6]), 5, 5),
        PageError::WrongStart { asked: 5, got: 6 }
    );
    assert_eq!(
        refuse(page(5, 9, Some(8), &[5, 6, 7]), 5, 2),
        PageError::TooMany { asked: 2, got: 3 }
    );
    assert_eq!(
        refuse(page(5, 9, Some(8), &[5, 7]), 5, 5),
        PageError::Gap {
            expected: 6,
            got: 7
        }
    );
    assert_eq!(
        refuse(page(5, 9, Some(6), &[6]), 5, 5),
        PageError::Gap {
            expected: 5,
            got: 6
        }
    );
    assert_eq!(
        refuse(page(5, 5, None, &[5, 6]), 5, 5),
        PageError::AboveTop { version: 6, top: 5 }
    );
    let wrong_next = |last, top, next| PageError::WrongNext { last, top, next };
    assert_eq!(
        refuse(page(5, 9, Some(8), &[5, 6]), 5, 5),
        wrong_next(Some(6), 9, Some(8))
    );
    assert_eq!(
        refuse(page(5, 9, None, &[5, 6]), 5, 5),
        wrong_next(Some(6), 9, None)
    );
    assert_eq!(
        refuse(page(5, 6, Some(7), &[5, 6]), 5, 5),
        wrong_next(Some(6), 6, Some(7))
    );
    assert_eq!(
        refuse(page(5, 9, None, &[]), 5, 5),
        wrong_next(None, 9, None)
    );
    assert_eq!(
        refuse(page(10, 9, Some(10), &[]), 10, 5),
        wrong_next(None, 9, Some(10))
    );
    assert_eq!(
        refuse(page(0, 9, None, &[]), 0, 5),
        PageError::BadVersion(0)
    );
    assert_eq!(
        refuse(page(5, -1, None, &[]), 5, 5),
        PageError::BadVersion(-1)
    );
    assert_eq!(
        refuse(page(5, 9, Some(-3), &[5]), 5, 5),
        PageError::BadVersion(-3)
    );
    assert!(matches!(
        refuse(b"{}".to_vec(), 5, 5),
        PageError::Malformed(_)
    ));
}

#[test]
fn every_field_must_be_padded_standard_base64() {
    for (field, text) in [
        ("raw_ledger_transaction_base64", "AQI"),
        ("ledger_receipt_sbor_base64", "-_8="),
        ("identifiers_sbor_base64", "AQ=="),
    ] {
        let mut p: Value = serde_json::from_slice(&page(5, 5, None, &[5])).unwrap();
        p["transactions"][0][field] = json!(text);
        let got = parse_page(p.to_string().as_bytes(), 5, 5, MAX);
        if text == "AQ==" {
            assert!(got.is_ok(), "{got:?}");
        } else {
            assert_eq!(got.unwrap_err(), PageError::NotBase64 { version: 5, field });
        }
    }
}

#[test]
fn a_body_over_the_size_allowed_is_not_read() {
    let body = page(5, 5, None, &[5]);
    let max = body.len() - 1;
    assert_eq!(
        parse_page(&body, 5, 5, max).unwrap_err(),
        PageError::TooLarge {
            bytes: body.len(),
            max
        }
    );
    assert!(parse_page(&body, 5, 5, body.len()).is_ok());
}

#[test]
fn the_cursor_walks_page_by_page_and_stays_put_on_a_refusal() {
    let mut c = Cursor::new("stokenet", 1, 2, MAX).unwrap();
    assert!(!c.caught_up());
    let asked: Value = serde_json::from_str(&c.request().unwrap()).unwrap();
    assert_eq!(asked["from_state_version"], 1);
    assert!(c.accept(&page(1, 3, Some(4), &[1, 2, 3])).is_err());
    assert_eq!(c.next_version(), 1);
    assert!(!c.caught_up());
    c.accept(&page(1, 3, Some(3), &[1, 2])).unwrap();
    assert_eq!(c.next_version(), 3);
    assert!(!c.caught_up());
    c.accept(&page(3, 3, None, &[3])).unwrap();
    assert_eq!(c.next_version(), 4);
    assert!(c.caught_up());
    // The ledger grows: the cursor is behind again once it hears so.
    c.accept(&page(4, 5, Some(5), &[4])).unwrap();
    assert!(!c.caught_up());
    assert_eq!(Cursor::new("m", 0, 1, MAX), Err(RequestError::BadFrom(0)));
}

/// Deterministic mutation of a valid page: whatever is accepted keeps every promise.
#[test]
fn mutated_pages_never_panic_and_accepted_ones_are_contiguous() {
    let seed = page(5, 9, Some(8), &[5, 6, 7]);
    let inserts: [&[u8]; 8] = [
        b"0",
        b"-",
        b"9999999999999999999",
        b"[]",
        b"{}",
        b"null",
        b"\"",
        b"\xff",
    ];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut accepted, mut refused) = (0usize, 0usize);
    for _ in 0..cases(CASES) {
        let mut body = seed.clone();
        let at = rng.below(body.len());
        match rng.below(3) {
            0 => body[at] = rng.byte(),
            1 => {
                body.remove(at);
            }
            _ => {
                let what = rng.pick(&inserts);
                body.splice(at..at, what.iter().copied());
            }
        }
        let Ok(p) = parse_page(&body, 5, 3, MAX) else {
            refused += 1;
            continue;
        };
        accepted += 1;
        let versions: Vec<u64> = p.transactions.iter().map(|t| t.state_version).collect();
        let want: Vec<u64> = (5..5 + versions.len() as u64).collect();
        assert_eq!(versions, want);
        assert!(versions.iter().all(|&v| v <= p.max_ledger_state_version));
        if let (Some(&l), Some(n)) = (versions.last(), p.next_state_version) {
            assert_eq!(n, l + 1);
        }
    }
    // Both outcomes are reached, so the mutations are neither all fatal nor all harmless.
    assert!(
        accepted > 0 && refused > 0,
        "accepted {accepted}, refused {refused}"
    );
}

/// A real page saved from a node (`RADIXD_N10A_PAGE`, with the start and limit it was asked
/// with): parsed, and how fast. Run by hand with `--ignored --nocapture`.
#[test]
fn a_real_page_parses() {
    let path = radixd_testdata::var_or_mainnet("RADIXD_N10A_PAGE");
    let from: u64 = radixd_testdata::var_or_mainnet("RADIXD_N10A_FROM")
        .parse()
        .unwrap_or(1);
    let body = radixd_testdata::read(&path).unwrap_or_default();
    let started = std::time::Instant::now();
    let rounds = 20;
    let mut page = None;
    for _ in 0..rounds {
        page = Some(parse_page(&body, from, MAX_LIMIT, 1 << 30).unwrap());
    }
    let seconds = started.elapsed().as_secs_f64() / f64::from(rounds);
    let page = page.unwrap();
    let decoded: usize = page
        .transactions
        .iter()
        .map(|t| t.raw.len() + t.receipt.len() + t.identifiers.len())
        .sum();
    eprintln!(
        "{}: {} transactions, body {:.2} MB, SBOR {:.2} MB, {:.1} ms a page, {:.0} MB/s",
        // The file's name only: a full path would show where it lives on this machine.
        std::path::Path::new(&path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy(),
        page.transactions.len(),
        body.len() as f64 / 1e6,
        decoded as f64 / 1e6,
        seconds * 1e3,
        body.len() as f64 / 1e6 / seconds
    );
}

/// A real page from a mainnet node still on radixd F1's build (SBOR in hex) is named as such,
/// not as a JSON error, so the operator knows the node must be updated.
#[test]
fn a_page_from_the_f1_node_build_says_the_node_is_older() {
    let body = include_bytes!("../testdata/f1-node-hex-page.json");
    assert_eq!(
        parse_page(body, 577_582_464, 1, MAX),
        Err(PageError::HexFields)
    );
    // Other malformed JSON stays malformed, with serde's reason.
    assert!(matches!(
        parse_page(
            br#"{"transactions":[{"raw_ledger_transaction_he":1}]}"#,
            1,
            1,
            MAX
        ),
        Err(PageError::Malformed(_))
    ));
}
