//! For every seeded fungible vault, checks that the transaction at its seeded last-updated
//! version really changed its balance (the tree's leaf version counts rewrites with an
//! unchanged value too). `leaf_audit <node db> <secondary dir> <index dir>`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::path::Path;

use radix_common::prelude::*;
use radixd_index_store::{Rows, Store, Table, decode_vault_balance};
use radixd_ledger_types::{SubstateChangeAction, decode_receipt};
use radixd_state_seed::node_db::NodeDb;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, db, sec, index] = args.as_slice() else {
        return Err("usage: leaf_audit <node db> <secondary dir> <index dir>".into());
    };
    let view = NodeDb::open_secondary(Path::new(db), Path::new(sec)).map_err(|e| e.to_string())?;
    let store = Store::open(Path::new(index), false).map_err(|e| format!("{e:?}"))?;
    let (mut changed, mut unchanged, mut pruned) = (0u64, 0u64, 0u64);
    let mut examples = Vec::new();
    for (vault, value) in store
        .scan_prefix(Table::VaultBalance, b"")
        .map_err(|e| format!("{e:?}"))?
    {
        let vault = NodeId(vault.as_slice().try_into().map_err(|_| "vault id")?);
        let (_, version) = decode_vault_balance(&value).ok_or("bad value")?;
        let Some((receipt, _)) = view
            .receipt_and_identifiers(version)
            .map_err(|e| format!("{e:?}"))?
        else {
            pruned += 1;
            continue;
        };
        let receipt = decode_receipt(&receipt).map_err(|e| format!("{e:?}"))?;
        let touched = receipt
            .state_changes
            .substate_level_changes
            .by_node_id
            .get(&vault)
            .and_then(|p| p.get(&PartitionNumber(64)))
            .and_then(|k| k.get(&SubstateKey::Field(0)))
            .is_some_and(|c| !matches!(c, SubstateChangeAction::Delete { .. }));
        if touched {
            changed += 1;
        } else {
            unchanged += 1;
            if examples.len() < 5 {
                examples.push((hex::encode(vault.as_bytes()), version));
            }
        }
    }
    println!(
        "leaf version is a real balance change: {changed}; not a change: {unchanged}; receipt pruned: {pruned}"
    );
    println!("examples {examples:?}");
    Ok(())
}
