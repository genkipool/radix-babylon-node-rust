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
        self.segments.last().map_or(0, |s| s.index + 1)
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

    /// Parses `manifest.json`.
    ///
    /// # Errors
    /// When the text is not a manifest.
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    /// `manifest.json`'s text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}
