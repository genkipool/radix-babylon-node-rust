//! Seeds the holders again from the vaults of an index that followed from genesis, and compares
//! them with those the follower kept: `holders_lab <index dir> <new dir>`. The index is only
//! read; the new one gets the tables the seed reads and what it writes.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;
use std::time::Instant;

use radixd_index_store::{Rows, Store, Table};

/// Rows copied or compared at once.
const PIECE: usize = 100_000;

/// Gives `each` a table's rows, a piece at a time.
fn walk(
    store: &Store,
    table: Table,
    mut each: impl FnMut(Vec<(Vec<u8>, Vec<u8>)>) -> Result<(), String>,
) -> Result<(), String> {
    let mut from = Vec::new();
    loop {
        let rows = store.rows_from(table, &from, PIECE);
        let rows = rows.map_err(|e| format!("{e:?}"))?;
        let Some((last, _)) = rows.last() else {
            return Ok(());
        };
        from = [&last[..], &[0]].concat();
        each(rows)?;
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, followed, new] = args.as_slice() else {
        return Err("usage: holders_lab <index dir> <new dir>".into());
    };
    let open = |dir: &str| Store::open(Path::new(dir), false).map_err(|e| format!("{e:?}"));
    let (followed, seeded) = (open(followed)?, open(new)?);
    for table in [
        Table::EntityVault,
        Table::VaultBalance,
        Table::Parent,
        Table::GlobalEntity,
    ] {
        walk(&followed, table, |rows| {
            let rows: Vec<_> = rows.into_iter().map(|(k, v)| (table, k, v)).collect();
            seeded.seed(&rows).map_err(|e| format!("{e:?}"))
        })?;
    }
    let started = Instant::now();
    let holdings = radixd_state_seed::seed_holders(&seeded).map_err(|e| format!("{e:?}"))?;
    println!("{holdings} holdings in {:.2?}", started.elapsed());
    for table in [Table::Holding, Table::HolderOrder] {
        let (mut rows, mut differ) = (0usize, 0usize);
        walk(&followed, table, |kept| {
            rows += kept.len();
            for (key, value) in kept {
                let made = seeded.lookup(table, &key).map_err(|e| format!("{e:?}"))?;
                differ += usize::from(made.as_deref() != Some(&value[..]));
            }
            Ok(())
        })?;
        let mut made = 0usize;
        walk(&seeded, table, |rows| {
            made += rows.len();
            Ok(())
        })?;
        println!(
            "{}: {rows} followed, {made} seeded, {differ} missing or different",
            table.cf_name()
        );
    }
    Ok(())
}
