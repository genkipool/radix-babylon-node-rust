//! Lists the accounts an index holds rules for, to sample them: one line per account and
//! collection, `<resource-preferences|authorized-depositors> <address> <writes>`.
//! `rules_lab <index> <stokenet|mainnet>` (opens the index: stop anything else using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::BTreeMap;

use radixd_index_store::{Rows as _, Table};

#[path = "common/index.rs"]
mod index;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, index, network] = args.as_slice() else {
        return Err("usage: rules_lab <index> <stokenet|mainnet>".into());
    };
    let (store, enc, _) = index::open(index, network)?;
    for (name, table) in [
        ("resource-preferences", Table::ResourcePreferenceOrder),
        ("authorized-depositors", Table::AuthorizedDepositorOrder),
    ] {
        let rows = store
            .scan_prefix(table, &[])
            .map_err(|e| format!("{e:?}"))?;
        let mut writes: BTreeMap<Vec<u8>, u64> = BTreeMap::new();
        for (key, _) in rows {
            let account = key.get(..30).ok_or("a short order row")?;
            *writes.entry(account.to_vec()).or_default() += 1;
        }
        for (account, n) in writes {
            let address = enc.encode(&account).map_err(|e| format!("{e:?}"))?;
            println!("{name} {address} {n}");
        }
    }
    Ok(())
}
