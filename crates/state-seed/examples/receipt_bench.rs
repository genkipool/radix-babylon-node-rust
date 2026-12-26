//! Times reading receipts back from a node's database, raw and decoded.
//! `receipt_bench <node db dir> <secondary dir> <count>`: the `count` receipts below the tip.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;
use std::time::Instant;

use radixd_state_seed::node_db::NodeDb;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, node, secondary, count] = args.as_slice() else {
        return Err("usage: receipt_bench <node db> <secondary dir> <count>".into());
    };
    let count: u64 = count.parse().map_err(|e| format!("count: {e}"))?;
    let view = NodeDb::open_secondary(Path::new(node), Path::new(secondary))
        .map_err(|e| format!("open node db: {e}"))?;
    let tip = view
        .tip()
        .map_err(|e| format!("{e:?}"))?
        .ok_or("empty node")?;
    for decode in [false, true] {
        let started = Instant::now();
        let (mut read, mut bytes) = (0u64, 0u64);
        for version in (tip.saturating_sub(count)..tip).rev() {
            let Some((receipt, _)) = view
                .receipt_and_identifiers(version)
                .map_err(|e| format!("{e:?}"))?
            else {
                break;
            };
            read += 1;
            bytes += receipt.len() as u64;
            if decode {
                radixd_ledger_types::decode_receipt(&receipt).map_err(|e| format!("{e:?}"))?;
            }
        }
        let secs = started.elapsed().as_secs_f64();
        println!(
            "decode {decode}: {read} receipts, {} MB, {secs:.1} s, {:.0}/s",
            bytes / 1_000_000,
            read as f64 / secs
        );
    }
    let started = Instant::now();
    let (mut read, mut bytes) = (0u64, 0u64);
    view.receipts()
        .back(tip, |_, receipt| {
            read += 1;
            bytes += receipt.len() as u64;
            radixd_ledger_types::decode_receipt(receipt)
                .map_err(|e| radixd_state_seed::SeedFailure::NodeLayout(format!("{e:?}")))?;
            Ok(read >= count)
        })
        .map_err(|e| format!("{e:?}"))?;
    let secs = started.elapsed().as_secs_f64();
    println!(
        "reverse scan, decoded: {read} receipts, {} MB, {secs:.1} s, {:.0}/s",
        bytes / 1_000_000,
        read as f64 / secs
    );
    Ok(())
}
