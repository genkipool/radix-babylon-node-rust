//! What the tests over real pages share.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use radixd_ledger_source::Transaction;

/// Every transaction of the `stream/transactions` pages named in `RADIXD_N10A_PAGES`.
pub(crate) fn transactions() -> Vec<Transaction> {
    let mut out = Vec::new();
    for path in std::env::var("RADIXD_N10A_PAGES")
        .unwrap_or_default()
        .split(',')
    {
        let body = std::fs::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        out.extend(
            radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30)
                .unwrap()
                .transactions,
        );
    }
    out
}
