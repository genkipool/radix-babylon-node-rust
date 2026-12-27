//! `export verify`: the exported files are what the manifest says, and (when a node is given)
//! hold exactly what the node streams for sampled ranges.

use std::fs::File;
use std::path::Path;

use arrow_array::{Array as _, BinaryArray, UInt64Array};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

use crate::{LedgerPages, Manifest, Row, page, writer::hash_file};

/// A problem found in an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// A file is missing or unreadable.
    Unreadable {
        /// The segment file, as the manifest names it.
        file: String,
    },
    /// A file's size or SHA-256 differs from the manifest.
    HashMismatch {
        /// The segment file, as the manifest names it.
        file: String,
    },
    /// A file's versions are not exactly the segment's, in order.
    BadVersions {
        /// The segment file, as the manifest names it.
        file: String,
        /// The version due at the first wrong place, or one past the segment's last version
        /// when the file holds too few or too many rows.
        expected: u64,
        /// The version found at that place, or one past the file's last row.
        found: u64,
    },
    /// A row differs from what the node streams.
    DiffersFromNode {
        /// The segment file, as the manifest names it.
        file: String,
        /// The first sampled version whose row differs.
        version: u64,
    },
    /// The node could not be asked.
    NodeUnavailable {
        /// The first version of the range that was asked for.
        version: u64,
    },
}

/// Reads every row of a segment file. Tests only: the parquet reader panics on some damaged
/// files (parquet 60.2), so `verify` parses a segment only once its size and SHA-256 match the
/// manifest.
///
/// # Errors
/// When the file cannot be read as a segment.
#[cfg(test)]
pub(crate) fn read_rows(path: &Path) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for_each_row(path, |row| rows.push(row))?;
    Ok(rows)
}

/// Hands every row of a segment file to `visit`, one record batch in memory at a time.
fn for_each_row(path: &Path, mut visit: impl FnMut(Row)) -> Result<(), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let reader = ParquetRecordBatchReaderBuilder::try_new(file)
        .and_then(parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::build)
        .map_err(|e| e.to_string())?;
    for batch in reader {
        let batch = batch.map_err(|e| e.to_string())?;
        let col = |i: usize| {
            batch
                .column(i)
                .as_any()
                .downcast_ref::<BinaryArray>()
                .ok_or("column type")
        };
        let versions = batch
            .column(0)
            .as_any()
            .downcast_ref::<UInt64Array>()
            .ok_or("column type")?;
        let (raw, receipt, ids) = (col(1)?, col(2)?, col(3)?);
        for i in 0..batch.num_rows() {
            visit(Row {
                state_version: versions.value(i),
                raw_ledger_transaction: raw.value(i).to_vec(),
                ledger_receipt_sbor: receipt.value(i).to_vec(),
                identifiers_sbor: ids.value(i).to_vec(),
            });
        }
    }
    Ok(())
}

/// What one pass over a segment's rows found: the first version out of place, how many rows
/// there were, and the first rows, kept for the comparison with the node.
struct Scan {
    first_misplaced: Option<(u64, u64)>,
    count: u64,
    head: Vec<Row>,
}

fn scan(path: &Path, first_version: u64, keep: usize) -> Result<Scan, String> {
    let mut out = Scan {
        first_misplaced: None,
        count: 0,
        head: Vec::with_capacity(keep),
    };
    for_each_row(path, |row| {
        let expected = first_version.saturating_add(out.count);
        if out.first_misplaced.is_none() && row.state_version != expected {
            out.first_misplaced = Some((expected, row.state_version));
        }
        out.count = out.count.saturating_add(1);
        if out.head.len() < keep {
            out.head.push(row);
        }
    })?;
    Ok(out)
}

/// Checks every segment of `dir` against the manifest; with `node`, compares `sample` rows at
/// the start of each segment with what the node streams.
#[must_use]
pub fn verify(
    dir: &Path,
    manifest: &Manifest,
    node: Option<&dyn LedgerPages>,
    sample: u32,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for entry in &manifest.segments {
        let path = dir.join(&entry.file);
        match hash_file(&path) {
            Ok((bytes, sha)) if bytes == entry.bytes && sha == entry.sha256 => {}
            Ok(_) => {
                findings.push(Finding::HashMismatch {
                    file: entry.file.clone(),
                });
                continue;
            }
            Err(_) => {
                findings.push(Finding::Unreadable {
                    file: entry.file.clone(),
                });
                continue;
            }
        }
        let keep = if node.is_some() { sample as usize } else { 0 };
        let Ok(scan) = scan(&path, entry.first_version, keep) else {
            findings.push(Finding::Unreadable {
                file: entry.file.clone(),
            });
            continue;
        };
        let count = entry
            .last_version
            .saturating_add(1)
            .saturating_sub(entry.first_version);
        if let Some((expected, found)) = scan.first_misplaced.or_else(|| {
            (scan.count != count).then(|| {
                (
                    entry.first_version.saturating_add(count),
                    entry.first_version.saturating_add(scan.count),
                )
            })
        }) {
            findings.push(Finding::BadVersions {
                file: entry.file.clone(),
                expected,
                found,
            });
            continue;
        }
        if let Some(node) = node {
            compare_with_node(
                node,
                entry.file.as_str(),
                &scan.head,
                entry.first_version,
                sample,
                &mut findings,
            );
        }
    }
    findings
}

fn compare_with_node(
    node: &dyn LedgerPages,
    file: &str,
    rows: &[Row],
    first: u64,
    sample: u32,
    findings: &mut Vec<Finding>,
) {
    let theirs = match node.page(first, sample) {
        Ok(p) => page::rows(p),
        Err(_) => {
            findings.push(Finding::NodeUnavailable { version: first });
            return;
        }
    };
    if let Some(diff) = theirs.iter().zip(rows).find(|(a, b)| a != b) {
        findings.push(Finding::DiffersFromNode {
            file: file.to_owned(),
            version: diff.0.state_version,
        });
    }
}
