//! Lists key-value entries whose key is a string shaped like a date or time (the ones
//! Newtonsoft's default date parsing could turn into a `DateTime` when the Gateway reads a
//! `key_json`), to test how the Gateway treats them: tab-separated `store address, key hex,
//! key text`. `kv_date_key_lab <index> <stokenet|mainnet> [max]` (opens the index: stop anything
//! else using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radixd_index_store::{Store, Table};

/// The text of a key that is one SBOR string (`5c 0c`, LEB128 length, UTF-8).
fn text(key: &[u8]) -> Option<&str> {
    let body = key.strip_prefix(&[0x5c, 0x0c])?;
    let (mut len, mut at, mut shift) = (0usize, 0usize, 0u32);
    loop {
        let b = *body.get(at)?;
        len |= usize::from(b & 0x7f) << shift;
        at += 1;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    std::str::from_utf8(body.get(at..at + len)?).ok()
}

/// A date (`yyyy-mm-dd`, `mm/dd/yyyy`) at the start, or Microsoft's `/Date(` form: what
/// Newtonsoft's date parsing would try.
fn date_shaped(s: &str) -> bool {
    if s.starts_with("/Date(") || s.starts_with("\\/Date(") {
        return true;
    }
    let b = s.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
    (digits(0..4)
        && b.get(4) == Some(&b'-')
        && digits(5..7)
        && b.get(7) == Some(&b'-')
        && digits(8..10))
        || (digits(0..2) && b.get(2) == Some(&b'/') && digits(3..5) && b.get(5) == Some(&b'/'))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(index), Some(network)) = (args.get(1), args.get(2)) else {
        return Err("usage: kv_date_key_lab <index> <stokenet|mainnet> [max]".into());
    };
    let max: usize = args
        .get(3)
        .map_or(Ok(50), |m| m.parse())
        .map_err(|e| format!("max: {e}"))?;
    let network = match network.as_str() {
        "mainnet" => NetworkDefinition::mainnet(),
        "stokenet" => NetworkDefinition::stokenet(),
        other => return Err(format!("unknown network {other}")),
    };
    let enc = AddressBech32Encoder::new(&network);
    let store = Store::open(std::path::Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let (mut strings, mut found) = (0u64, 0usize);
    for (row, _) in store
        .scan_prefix(Table::KvKey, &[])
        .map_err(|e| format!("{e:?}"))?
    {
        let Some((node, key)) = row.split_at_checked(30) else {
            continue;
        };
        let Some(t) = text(key) else { continue };
        strings += 1;
        if date_shaped(t) && found < max {
            found += 1;
            let address = enc.encode(node).map_err(|e| format!("{e:?}"))?;
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            println!("{address}\t{hex}\t{t}");
        }
    }
    eprintln!("string keys {strings}, date-shaped listed {found}");
    Ok(())
}
