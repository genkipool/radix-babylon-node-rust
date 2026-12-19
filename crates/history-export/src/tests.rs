use std::cell::Cell;

use super::*;

/// A node holding versions 1..=top, each row's bytes derived from its version.
pub(crate) struct FakeNode {
    top: u64,
    calls: Cell<u32>,
}

fn hex_of(v: u64, tag: u8) -> String {
    hex::encode([tag, (v % 251) as u8, (v / 251 % 251) as u8])
}

impl FakeNode {
    pub(crate) fn new(top: u64) -> Self {
        Self {
            top,
            calls: Cell::new(0),
        }
    }

    /// The JSON the node would answer for up to `limit` versions from `from`.
    pub(crate) fn body(&self, from: u64, limit: u32) -> String {
        let last = (from + u64::from(limit) - 1).min(self.top);
        let items: Vec<String> = (from..=last)
            .map(|v| {
                format!(
                    r#"{{"state_version":{v},"raw_ledger_transaction_hex":"{}","ledger_receipt_sbor_hex":"{}","identifiers_sbor_hex":"{}"}}"#,
                    hex_of(v, 1),
                    hex_of(v, 2),
                    hex_of(v, 3)
                )
            })
            .collect();
        let next = if last < self.top {
            format!("{}", last + 1)
        } else {
            "null".into()
        };
        format!(
            r#"{{"from_state_version":{from},"max_ledger_state_version":{},"next_state_version":{next},"transactions":[{}]}}"#,
            self.top,
            items.join(",")
        )
    }
}

impl LedgerPages for FakeNode {
    fn page(&self, from: u64, limit: u32) -> Result<Page, PageError> {
        self.calls.set(self.calls.get() + 1);
        Page::parse(&self.body(from, limit))
    }
}

#[test]
fn segments_cover_versions_from_one() {
    assert_eq!(segment_of(1), 0);
    assert_eq!(segment_of(SEGMENT_VERSIONS), 0);
    assert_eq!(segment_of(SEGMENT_VERSIONS + 1), 1);
    assert_eq!(
        segment_range(2),
        (2 * SEGMENT_VERSIONS + 1, 3 * SEGMENT_VERSIONS)
    );
    assert_eq!(
        segment_file("stokenet", 0),
        "stokenet-000000000001-000001000000.parquet"
    );
}

#[test]
fn a_complete_segment_is_written_with_every_version_and_its_hash() {
    let dir = tempfile::tempdir().unwrap();
    let node = FakeNode {
        top: SEGMENT_VERSIONS + 10,
        calls: Cell::new(0),
    };
    let SegmentOutcome::Written(entry) =
        export_segment(&node, dir.path(), "localnet", 0, 1000).unwrap()
    else {
        panic!("not written");
    };
    assert_eq!(
        (entry.first_version, entry.last_version, entry.rows),
        (1, SEGMENT_VERSIONS, SEGMENT_VERSIONS)
    );
    assert_eq!(node.calls.get(), 1000);
    let path = dir.path().join(&entry.file);
    assert_eq!(
        writer::hash_file(&path).unwrap(),
        (entry.bytes, entry.sha256.clone())
    );
    assert!(!dir.path().join(format!(".{}.tmp", entry.file)).exists());

    // Read it back: the right rows, in order, with their bytes.
    let file = std::fs::File::open(&path).unwrap();
    let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
        .unwrap()
        .build()
        .unwrap();
    let mut seen = 0u64;
    for batch in reader {
        let batch = batch.unwrap();
        let versions = batch
            .column(0)
            .as_any()
            .downcast_ref::<arrow_array::UInt64Array>()
            .unwrap();
        let receipts = batch
            .column(2)
            .as_any()
            .downcast_ref::<arrow_array::BinaryArray>()
            .unwrap();
        for i in 0..batch.num_rows() {
            seen += 1;
            assert_eq!(versions.value(i), seen);
            assert_eq!(hex::encode(receipts.value(i)), hex_of(seen, 2));
        }
    }
    assert_eq!(seen, SEGMENT_VERSIONS);
}

#[test]
fn an_incomplete_segment_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let node = FakeNode {
        top: 500,
        calls: Cell::new(0),
    };
    assert_eq!(
        export_segment(&node, dir.path(), "localnet", 0, 1000).unwrap(),
        SegmentOutcome::NotYetComplete
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn pages_with_gaps_or_bad_hex_are_refused() {
    let gap = Page::parse(r#"{"max_ledger_state_version":9,"next_state_version":null,"transactions":[{"state_version":2,"raw_ledger_transaction_hex":"","ledger_receipt_sbor_hex":"","identifiers_sbor_hex":""}]}"#).unwrap();
    assert_eq!(
        decode_page(&gap, 1),
        Err(PageError::Gap {
            expected: 1,
            found: 2
        })
    );
    let bad = Page::parse(r#"{"max_ledger_state_version":9,"next_state_version":null,"transactions":[{"state_version":1,"raw_ledger_transaction_hex":"zz","ledger_receipt_sbor_hex":"","identifiers_sbor_hex":""}]}"#).unwrap();
    assert_eq!(decode_page(&bad, 1), Err(PageError::Hex { version: 1 }));
    assert_eq!(Page::parse("nope").unwrap_err(), PageError::Json);
}

#[test]
fn the_manifest_only_grows_in_order_and_round_trips() {
    let mut m = Manifest::new("stokenet");
    assert_eq!(m.next_index(), 0);
    let entry = |index| SegmentEntry {
        index,
        first_version: 1,
        last_version: 2,
        rows: 2,
        file: "f".into(),
        bytes: 3,
        sha256: "00".into(),
    };
    m.push(entry(0)).unwrap();
    assert_eq!(m.push(entry(2)), Err(1));
    m.push(entry(1)).unwrap();
    assert_eq!(Manifest::parse(&m.to_json()).unwrap(), m);
    assert!(Manifest::parse("{}").is_err());
}

pub(crate) fn exported(top: u64) -> (tempfile::TempDir, Manifest, FakeNode) {
    let dir = tempfile::tempdir().unwrap();
    let node = FakeNode {
        top,
        calls: Cell::new(0),
    };
    let mut manifest = Manifest::new("localnet");
    let SegmentOutcome::Written(entry) =
        export_segment(&node, dir.path(), "localnet", 0, 1000).unwrap()
    else {
        panic!()
    };
    manifest.push(entry).unwrap();
    (dir, manifest, node)
}

#[test]
fn verify_passes_a_clean_export_and_matches_the_node() {
    let (dir, manifest, node) = exported(SEGMENT_VERSIONS);
    assert_eq!(verify(dir.path(), &manifest, Some(&node), 100), []);
    assert_eq!(
        read_rows(&dir.path().join(&manifest.segments[0].file))
            .unwrap()
            .len() as u64,
        SEGMENT_VERSIONS
    );
}

#[test]
fn verify_finds_changed_missing_and_foreign_files() {
    let (dir, mut manifest, _) = exported(SEGMENT_VERSIONS);
    let file = manifest.segments[0].file.clone();
    manifest.segments[0].sha256 = "00".into();
    assert_eq!(
        verify(dir.path(), &manifest, None, 1),
        [Finding::HashMismatch { file: file.clone() }]
    );
    std::fs::remove_file(dir.path().join(&file)).unwrap();
    assert_eq!(
        verify(dir.path(), &manifest, None, 1),
        [Finding::Unreadable { file }]
    );
}

/// A node whose bytes differ from the export, or that is down.
struct OtherNode {
    down: bool,
}

impl LedgerPages for OtherNode {
    fn page(&self, from: u64, _limit: u32) -> Result<Page, PageError> {
        if self.down {
            return Err(PageError::Http("down".into()));
        }
        Page::parse(&format!(
            r#"{{"max_ledger_state_version":{from},"next_state_version":null,"transactions":[{{"state_version":{from},"raw_ledger_transaction_hex":"ff","ledger_receipt_sbor_hex":"ff","identifiers_sbor_hex":"ff"}}]}}"#
        ))
    }
}

#[test]
fn verify_reports_rows_that_differ_from_the_node_or_a_node_that_is_down() {
    let (dir, manifest, _) = exported(SEGMENT_VERSIONS);
    let file = manifest.segments[0].file.clone();
    assert_eq!(
        verify(dir.path(), &manifest, Some(&OtherNode { down: false }), 10),
        [Finding::DiffersFromNode { file, version: 1 }]
    );
    assert_eq!(
        verify(dir.path(), &manifest, Some(&OtherNode { down: true }), 10),
        [Finding::NodeUnavailable { version: 1 }]
    );
}

#[test]
fn verify_finds_a_segment_whose_versions_are_not_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = SegmentWriter::create(dir.path(), "x.parquet").unwrap();
    let rows: Vec<Row> = [1u64, 2, 4]
        .iter()
        .map(|&v| Row {
            state_version: v,
            raw_ledger_transaction: vec![],
            ledger_receipt_sbor: vec![],
            identifiers_sbor: vec![],
        })
        .collect();
    w.append(&rows).unwrap();
    let (n, bytes, sha256) = w.finish().unwrap();
    let mut manifest = Manifest::new("localnet");
    manifest
        .push(SegmentEntry {
            index: 0,
            first_version: 1,
            last_version: SEGMENT_VERSIONS,
            rows: n,
            file: "x.parquet".into(),
            bytes,
            sha256,
        })
        .unwrap();
    assert_eq!(
        verify(dir.path(), &manifest, None, 1),
        [Finding::BadVersions {
            file: "x.parquet".into(),
            expected: 3,
            found: 4
        }]
    );
    // Right order but too few rows.
    let mut w = SegmentWriter::create(dir.path(), "y.parquet").unwrap();
    w.append(&rows[..2]).unwrap();
    let (n, bytes, sha256) = w.finish().unwrap();
    let mut manifest = Manifest::new("localnet");
    manifest
        .push(SegmentEntry {
            index: 0,
            first_version: 1,
            last_version: SEGMENT_VERSIONS,
            rows: n,
            file: "y.parquet".into(),
            bytes,
            sha256,
        })
        .unwrap();
    assert!(matches!(
        verify(dir.path(), &manifest, None, 1)[0],
        Finding::BadVersions { found: 3, .. }
    ));
    assert!(read_rows(&dir.path().join("missing")).is_err());
}

pub(crate) fn segment(index: u64, first: u64, last: u64) -> SegmentEntry {
    SegmentEntry {
        index,
        first_version: first,
        last_version: last,
        rows: (last + 1).saturating_sub(first),
        file: format!("s{index}.parquet"),
        bytes: 1,
        sha256: String::new(),
    }
}

#[test]
fn pruning_is_allowed_only_below_the_gapless_copy_from_version_one() {
    let mut m = Manifest::new("stokenet");
    assert_eq!(m.prunable_below(), None);
    m.segments = vec![segment(1, 11, 20), segment(0, 1, 10)];
    assert_eq!(m.prunable_below(), Some(21), "order does not matter");
    m.segments.push(segment(3, 31, 40));
    assert_eq!(m.prunable_below(), Some(21), "a gap stops it");
    m.segments = vec![segment(0, 5, 10)];
    assert_eq!(m.prunable_below(), None, "must start at version 1");
    m.segments = vec![segment(0, 1, 10), segment(1, 11, 5)];
    assert_eq!(m.prunable_below(), Some(11), "a malformed segment stops it");
}
