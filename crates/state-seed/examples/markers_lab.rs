//! Seeds only the `tx_marker` rows of an index that already follows the ledger, into a store of
//! their own, from the node's database, and reports the time, the rows of each marker and
//! their size. From the version named last on, it then compares them with the rows the
//! index's follower wrote: every one, both ways.
//!
//! `markers_lab <node db dir> <secondary dir> <index dir> <out dir> <window|all> <threads>
//! [compare from]`
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use radixd_index_store::{Rows, Store, StoreError, Table};
use radixd_state_seed::node_db::NodeDb;
use radixd_state_seed::seed_markers;

/// Rows read at a time.
const PIECE: usize = 500_000;

/// Calls `f` on every row of a table, in key order.
fn each(
    store: &Store,
    table: Table,
    mut f: impl FnMut(Vec<u8>, Vec<u8>) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let mut from = Vec::new();
    loop {
        let rows = store.rows_from(table, &from, PIECE)?;
        let Some((last, _)) = rows.last() else {
            return Ok(());
        };
        from = [&last[..], &[0]].concat();
        for (key, value) in rows {
            f(key, value)?;
        }
    }
}

fn version_of(key: &[u8]) -> u64 {
    key.last_chunk::<8>().map_or(0, |v| u64::from_be_bytes(*v))
}

/// The rows of versions from `from` on: how many, and a digest of them in order.
fn digest(store: &Store, from: u64) -> Result<(u64, radix_common::crypto::Hash), StoreError> {
    let (mut rows, mut all) = (0, radix_common::crypto::hash([]));
    each(store, Table::TxMarker, |key, _| {
        if version_of(&key) >= from {
            rows += 1;
            all = radix_common::crypto::hash([&all.0[..], &key[..]].concat());
        }
        Ok(())
    })?;
    Ok((rows, all))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (paths, window, threads, compare) = match args.as_slice() {
        [_, n, s, i, o, w, t] => ([n, s, i, o], w, t, None),
        [_, n, s, i, o, w, t, c] => ([n, s, i, o], w, t, Some(c)),
        _ => {
            return Err(
                "usage: markers_lab <node db> <secondary dir> <index dir> <out dir> \
                 <window|all> <threads> [compare from]"
                    .into(),
            );
        }
    };
    let number = |v: &String| v.parse::<u64>().map_err(|e| format!("{v}: {e}"));
    let window = (window != "all").then(|| number(window)).transpose()?;
    let threads = usize::try_from(number(threads)?).map_err(|e| e.to_string())?;
    let store_err = |e: StoreError| format!("{e:?}");
    let [node, secondary, index, out] = paths.map(Path::new);
    let index = Store::open(index, false).map_err(store_err)?;
    let tip = index.cursor().map_err(store_err)?.ok_or("no cursor")?;
    let store = Store::open(out, false).map_err(store_err)?;
    let started = Instant::now();
    for table in [Table::Parent, Table::VaultResource] {
        let mut held = Vec::new();
        each(&index, table, |key, value| {
            held.push((table, key, value));
            if held.len() == 50_000 {
                store.seed(&held)?;
                held.clear();
            }
            Ok(())
        })
        .map_err(store_err)?;
        store.seed(&held).map_err(store_err)?;
    }
    println!("tip {tip}; links copied in {:?}", started.elapsed());
    let view = NodeDb::open_secondary(node, secondary).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let done = seed_markers(&view, &store, (tip, window), threads).map_err(|e| format!("{e:?}"))?;
    println!("{done:?} in {:?}, {threads} threads", started.elapsed());
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.lines().find(|l| l.starts_with("VmHWM:"));
    println!("{}", peak.unwrap_or("no peak"));
    let mut by_tag: BTreeMap<u8, (u64, u64)> = BTreeMap::new();
    each(&store, Table::TxMarker, |key, _| {
        let of = by_tag.entry(key.first().copied().unwrap_or(0)).or_default();
        of.0 += 1;
        of.1 += key.len() as u64;
        Ok(())
    })
    .map_err(store_err)?;
    for (tag, (rows, bytes)) in by_tag {
        println!("tag {tag:>2} rows {rows:>10} key bytes {bytes:>12}");
    }
    let size = store.table_size(Table::TxMarker).map_err(store_err)?;
    println!("keys~{} sst {} B mem {} B", size.0, size.1, size.2);
    if let Some(from) = compare.map(number).transpose()? {
        let from = from.max(done.from);
        let ours = digest(&store, from).map_err(store_err)?;
        let theirs = digest(&index, from).map_err(store_err)?;
        println!("from {from}: seeded {ours:?}, followed {theirs:?}");
        if ours != theirs {
            return Err("the rows differ".into());
        }
        println!("the same rows");
    }
    Ok(())
}
