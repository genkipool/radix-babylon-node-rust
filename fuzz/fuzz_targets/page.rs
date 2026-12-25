//! A page of `/stream/ledger-transactions` as the node answers it: refused or decoded, never a
//! panic. The start asked for is the page's own (when it says one), so real pages get past the
//! first check and the fuzzer reaches the per-transaction ones.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let from = std::str::from_utf8(data)
        .ok()
        .and_then(|text| text.split("\"from_state_version\":").nth(1))
        .and_then(|rest| {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .unwrap_or(1);
    if let Ok(page) = radixd_ledger_source::parse_page(data, from, 1000, 64 << 20) {
        for tx in page.transactions {
            let _ = radixd_ledger_types::decode_receipt(&tx.receipt);
            let _ = radixd_ledger_types::decode_identifiers(&tx.identifiers);
        }
    }
});
