#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::types::EntityType;
use radixd_ledger_types::test_support::test_node as node;

use super::*;

fn attos(n: &str) -> [u8; 24] {
    n.parse::<I192>().unwrap().to_le_bytes()
}

/// As Postgres read them for the mainnet Gateway (asked 2026-12-26), but for `.5e1`, `5.`, `1e-1`
/// and what is past the largest amount by one.
#[test]
fn an_amount_is_read_as_postgres_reads_a_number() {
    let amount = |n: &str| Some(Start::Amount(attos(n)));
    let max = I192::MAX.to_string();
    let past = (0..58).map(|_| '9').collect::<String>();
    for (text, start) in [
        ("3000000000000000000", amount("3000000000000000000")),
        ("3000000000000000000.5", amount("3000000000000000000")),
        (
            " +3000000000000000000\t\u{b}",
            amount("3000000000000000000"),
        ),
        ("3e18", amount("3000000000000000000")),
        ("3E+18", amount("3000000000000000000")),
        ("0012.50e1", amount("125")),
        ("0.0125e3", amount("12")),
        (".5e1", amount("5")),
        ("5.", amount("5")),
        ("15e-1", amount("1")),
        (&max, amount(&max)),
        (&past, Some(Start::Top)),
        ("1e58", Some(Start::Top)),
        ("1e2147483647", Some(Start::Top)),
        ("NaN", Some(Start::Top)),
        ("0", Some(Start::End)),
        ("-5", Some(Start::End)),
        ("0.9", Some(Start::End)),
        ("1e-1", Some(Start::End)),
        ("0e99", Some(Start::End)),
        ("", None),
        (".", None),
        ("-", None),
        ("+-5", None),
        ("True", None),
        ("Infinity", None),
        ("0x10", None),
        ("3_000", None),
        ("3e", None),
        ("3 0", None),
        ("٣", None),
    ] {
        assert_eq!(read_amount(text), start, "{text}");
    }
}

#[test]
fn a_cursor_names_a_holder_or_an_amount() {
    let network = NetworkDefinition::mainnet();
    let read = |json: &str| read_start(Some(&cursor_text(json.as_bytes())), &network);
    let holder = node(EntityType::GlobalAccount, 1);
    let address = AddressBech32Encoder::new(&network)
        .encode(holder.as_bytes())
        .unwrap();
    let ours = |id: &str| read(&format!(r#"{{"id":{id},"b":"7","h":"{address}"}}"#));
    assert_eq!(ours("5"), Some(Start::Holder(attos("7"), 5, holder)));
    for (json, start) in [
        (r#"{"id":5,"b":"7"}"#, Some(Start::Amount(attos("7")))),
        (
            r#"{"id":5,"b":"7","h":"x"}"#,
            Some(Start::Amount(attos("7"))),
        ),
        (r#"{"id":5}"#, Some(Start::Top)),
        (r#"{"id":"x","b":"7"}"#, Some(Start::Top)),
        (r#"{"id":5,"b":"x"}"#, None),
        ("zzz", Some(Start::Top)),
    ] {
        assert_eq!(read(json), start, "{json}");
    }
    assert_eq!(ours("-5"), Some(Start::Amount(attos("7"))));
    assert_eq!(read_start(None, &network), Some(Start::Top));
}
