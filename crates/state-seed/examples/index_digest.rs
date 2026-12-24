//! Prints every table of an index with its exact row count and a digest of its keys and values in
//! key order, so two indexes built from the same tip can be compared line by line.
//! `index_digest <index dir>`.
#![allow(clippy::print_stdout, reason = "a lab tool reports on stdout")]

use std::hash::{DefaultHasher, Hasher};
use std::path::Path;

use radixd_index_store::{Rows, Store, Table};

/// Rows read per piece, so a large table never sits whole in memory.
const PIECE: usize = 100_000;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, dir] = args.as_slice() else {
        return Err("usage: index_digest <index dir>".into());
    };
    let store = Store::open(Path::new(dir), false).map_err(|e| format!("{e:?}"))?;
    for table in Table::ALL {
        // `DefaultHasher::new` uses fixed keys: the same rows give the same digest in any run.
        let mut hasher = DefaultHasher::new();
        let (mut rows, mut from) = (0u64, Vec::new());
        loop {
            let piece = store
                .rows_from(table, &from, PIECE)
                .map_err(|e| format!("{e:?}"))?;
            for (key, value) in &piece {
                // Each piece after the first starts again at the previous piece's last key.
                if !from.is_empty() && key == &from {
                    continue;
                }
                hasher.write_usize(key.len());
                hasher.write(key);
                hasher.write_usize(value.len());
                hasher.write(value);
                rows += 1;
            }
            let Some((last, _)) = piece.last() else { break };
            if piece.len() < PIECE {
                break;
            }
            from.clone_from(last);
        }
        println!(
            "{:<28} {rows:>12} {:016x}",
            table.cf_name(),
            hasher.finish()
        );
    }
    Ok(())
}
