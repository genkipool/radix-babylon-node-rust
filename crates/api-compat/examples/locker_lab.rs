//! Lists the account lockers' entries an index holds, to sample them: one line per entry,
//! `<locker> <account> <defined at> <vaults> <touches>`.
//! `locker_lab <index> <stokenet|mainnet>` (opens the index: stop anything else using it).
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use radixd_index_store::{Rows as _, Table};

#[path = "common/index.rs"]
mod index;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, index, network] = args.as_slice() else {
        return Err("usage: locker_lab <index> <stokenet|mainnet>".into());
    };
    let (store, enc, _) = index::open(index, network)?;
    let bad = |e| format!("{e:?}");
    for (pair, value) in store.scan_prefix(Table::LockerEntry, &[]).map_err(bad)? {
        let (locker, account) = pair.split_at_checked(30).ok_or("a short entry key")?;
        let defined = value
            .get(..8)
            .and_then(|b| b.try_into().ok())
            .map(u64::from_be_bytes)
            .ok_or("a short entry value")?;
        let vaults = store
            .scan_prefix(Table::LockerVault, &pair)
            .map_err(bad)?
            .len();
        let touches = store
            .scan_prefix(Table::LockerTouch, &pair)
            .map_err(bad)?
            .len();
        println!(
            "{} {} {defined} {vaults} {touches}",
            enc.encode(locker).map_err(|e| format!("{e:?}"))?,
            enc.encode(account).map_err(|e| format!("{e:?}"))?
        );
    }
    Ok(())
}
