//! Prototype history export to Parquet (plan F4, brought forward by the owner on 2026-12-07).
//!
//! Reads the node's N10a stream (`/core/stream/ledger-transactions`) and writes one Parquet file
//! per segment of [`SEGMENT_VERSIONS`] versions, with the canonical SBOR exactly as the node holds
//! it: state version, raw ledger transaction, on-ledger receipt and identifiers. Decoded columns
//! (balance changes, events, fees) come with F2/F4; this format keeps every byte needed to derive
//! them and to verify them against the signed accumulator roots.
//!
//! - Only complete segments are written, so a file never changes once written.
//! - Each file is written to a temporary name and renamed, and recorded in `manifest.json` with
//!   its SHA-256; an interrupted run resumes at the first segment the manifest lacks.
//! - Memory is bounded by one Parquet row group, not by the segment.
// Its numbers come from outside: every sum says what it does when it does not fit.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![warn(missing_docs)]

mod manifest;
mod page;
mod verify;
mod writer;

pub use manifest::{Manifest, SegmentEntry};
pub use page::{LedgerPages, Page, PageError, RequestError, Row, parse_page, request, rows};
#[cfg(test)]
pub(crate) use verify::read_rows;
pub use verify::{Finding, verify};
pub use writer::{SegmentWriter, WriteError};

/// Versions per segment file.
pub const SEGMENT_VERSIONS: u64 = 1_000_000;

/// The segment a version belongs to (versions start at 1).
#[must_use]
pub const fn segment_of(version: u64) -> u64 {
    version.saturating_sub(1) / SEGMENT_VERSIONS
}

/// First and last version of segment `index`.
#[must_use]
pub const fn segment_range(index: u64) -> (u64, u64) {
    (
        index.saturating_mul(SEGMENT_VERSIONS).saturating_add(1),
        index.saturating_add(1).saturating_mul(SEGMENT_VERSIONS),
    )
}

/// The file name of segment `index`, sortable by name.
#[must_use]
pub fn segment_file(network: &str, index: u64) -> String {
    let (first, last) = segment_range(index);
    format!("{network}-{first:012}-{last:012}.parquet")
}

/// Why an export stopped.
#[derive(Debug)]
pub enum ExportError {
    /// The node could not give a page.
    Page(PageError),
    /// A file could not be written.
    Write(WriteError),
}

/// What one call to [`export_segment`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SegmentOutcome {
    /// Written now.
    Written(SegmentEntry),
    /// Not complete on the node yet: nothing written.
    NotYetComplete,
}

/// Exports segment `index` into `dir` if the node already has all of it.
///
/// # Errors
/// [`ExportError`] when a page cannot be read or decoded, or the file cannot be written.
pub fn export_segment(
    source: &dyn LedgerPages,
    dir: &std::path::Path,
    network: &str,
    index: u64,
    page_limit: u32,
) -> Result<SegmentOutcome, ExportError> {
    let (first, last) = segment_range(index);
    let mut writer = None;
    let mut next = first;
    while next <= last {
        let room = u32::try_from(
            last.saturating_sub(next)
                .saturating_add(1)
                .min(u64::from(page_limit)),
        )
        .unwrap_or(page_limit);
        let page = source.page(next, room).map_err(ExportError::Page)?;
        if page.max_ledger_state_version < last {
            return Ok(SegmentOutcome::NotYetComplete);
        }
        let rows = page::rows(page);
        let Some(last_row) = rows.last().map(|r| r.state_version) else {
            return Err(ExportError::Page(PageError::Empty { from: next }));
        };
        let w = match writer.as_mut() {
            Some(w) => w,
            None => writer.insert(
                SegmentWriter::create(dir, &segment_file(network, index))
                    .map_err(ExportError::Write)?,
            ),
        };
        w.append(&rows).map_err(ExportError::Write)?;
        next = last_row.saturating_add(1);
    }
    let w = writer.ok_or(ExportError::Page(PageError::Empty { from: first }))?;
    let (rows, bytes, sha256) = w.finish().map_err(ExportError::Write)?;
    Ok(SegmentOutcome::Written(SegmentEntry {
        index,
        first_version: first,
        last_version: last,
        rows,
        file: segment_file(network, index),
        bytes,
        sha256,
    }))
}

#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod tests;
