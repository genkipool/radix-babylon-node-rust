use std::cell::Cell;

use super::*;

/// A node holding versions 1..=top, each row's bytes derived from its version.
struct FakeNode {
    top: u64,
    calls: Cell<u32>,
}

fn hex_of(v: u64, tag: u8) -> String {
    hex::encode([tag, (v % 251) as u8, (v / 251 % 251) as u8])
}

impl LedgerPages for FakeNode {
    fn page(&self, from: u64, limit: u32) -> Result<Page, PageError> {
        self.calls.set(self.calls.get() + 1);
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
        Page::parse(&format!(
            r#"{{"from_state_version":{from},"max_ledger_state_version":{},"next_state_version":{next},"transactions":[{}]}}"#,
            self.top,
            items.join(",")
        ))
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
