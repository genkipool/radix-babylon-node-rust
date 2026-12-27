//! `manifest.json`: which segments exist, with their hashes.

use serde::{Deserialize, Serialize};

/// One written segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentEntry {
    /// Segment number.
    pub index: u64,
    /// First state version in it.
    pub first_version: u64,
    /// Last state version in it.
    pub last_version: u64,
    /// Rows written (equals the version count).
    pub rows: u64,
    /// File name in the export directory.
    pub file: String,
    /// File size.
    pub bytes: u64,
    /// SHA-256 of the file, hex.
    pub sha256: String,
}

impl SegmentEntry {
    /// Whether a ledger can have it: versions start at 1 and fit in 63 bits, as the node's do.
    const fn possible(&self) -> bool {
        const LAST: u64 = i64::MAX as u64;
        self.index <= crate::segment_of(LAST)
            && 1 <= self.first_version
            && self.first_version <= self.last_version
            && self.last_version <= LAST
    }
}

/// The export directory's index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Format version of this manifest and of the files.
    pub schema: u32,
    /// Network the segments belong to.
    pub network: String,
    /// Versions per segment.
    pub segment_versions: u64,
    /// Segments written, in order.
    pub segments: Vec<SegmentEntry>,
}

impl Manifest {
    /// An empty manifest.
    #[must_use]
    pub fn new(network: &str) -> Self {
        Self {
            schema: 1,
            network: network.to_owned(),
            segment_versions: crate::SEGMENT_VERSIONS,
            segments: Vec::new(),
        }
    }

    /// The first segment not written yet.
    #[must_use]
    pub fn next_index(&self) -> u64 {
        self.segments
            .last()
            .map_or(0, |s| s.index.saturating_add(1))
    }

    /// Adds a segment written after the last one.
    ///
    /// # Errors
    /// The index it expected, when `entry` does not follow the last segment.
    pub fn push(&mut self, entry: SegmentEntry) -> Result<(), u64> {
        let expected = self.next_index();
        if entry.index != expected {
            return Err(expected);
        }
        self.segments.push(entry);
        Ok(())
    }

    /// The state version the node may prune below, given this copy: one past the end of the
    /// segments that run without a gap from version 1. `None` when the copy does not start at 1.
    /// A gap stops it there, so nothing that is not in the copy is ever allowed.
    #[must_use]
    pub fn prunable_below(&self) -> Option<u64> {
        let mut segments: Vec<&SegmentEntry> = self.segments.iter().collect();
        segments.sort_by_key(|s| s.first_version);
        let mut next = 1;
        for s in segments {
            if s.first_version != next || s.last_version < s.first_version {
                break;
            }
            next = s.last_version.saturating_add(1);
        }
        (next > 1).then_some(next)
    }

    /// Parses `manifest.json`. The copy may come from someone else, so a segment no ledger can
    /// have is refused here, before anything is counted from its numbers.
    ///
    /// # Errors
    /// When the text is not a manifest, or a segment's index or versions are impossible.
    pub fn parse(text: &str) -> Result<Self, String> {
        let manifest: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        match manifest.segments.iter().find(|s| !s.possible()) {
            Some(s) => Err(format!("impossible segment: {s:?}")),
            None => Ok(manifest),
        }
    }

    /// `manifest.json`'s text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}
