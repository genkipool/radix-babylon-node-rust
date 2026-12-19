//! Fuzzing of what `export run|verify` reads (threat model, `export` row): mutated N10a page
//! bodies and `manifest.json` texts are refused with an error or read, and `verify` reports a
//! mutated segment file, never a panic. Deterministic (fixed seeds); `RADIXD_FUZZ_CASES` raises the number of cases.

use crate::tests::{FakeNode, segment};
use crate::{Finding, LedgerPages, Manifest, Page, SegmentWriter, decode_page, read_rows, verify};

/// xorshift64*: small, fast and the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap_or(0)
    }
}

fn cases(default: usize) -> usize {
    std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Flips, overwrites, drops or repeats a few bytes; text kept as bytes so any byte can appear.
fn mutate(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    let mut out = input.to_vec();
    for _ in 0..=rng.below(4) {
        let at = rng.below(out.len());
        match rng.below(4) {
            0 => out[at] ^= 1 << rng.below(8),
            1 => out[at] = (rng.next() & 0xff) as u8,
            2 => {
                let end = (at + rng.below(16)).min(out.len());
                out.drain(at..end);
            }
            _ => {
                let end = (at + rng.below(16)).min(out.len());
                let copy = out[at..end].to_vec();
                out.splice(at..at, copy);
            }
        }
        if out.is_empty() {
            out.push(b'{');
        }
    }
    out
}

/// A well-formed page body of versions 1..=3, the same shape the fork's route sends.
fn page_body() -> String {
    let node = FakeNode::new(3);
    let page = node.page(1, 3).unwrap();
    assert_eq!(decode_page(&page, 1).unwrap().len(), 3);
    node.body(1, 3)
}

#[test]
fn mutated_pages_are_refused_or_decoded_never_a_panic() {
    let body = page_body();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..cases(20_000) {
        let bytes = mutate(&mut rng, body.as_bytes());
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if let Ok(page) = Page::parse(text) {
            let _ = decode_page(&page, 1);
        }
    }
}

#[test]
fn mutated_manifests_are_refused_or_read_never_a_panic() {
    let mut manifest = Manifest::new("localnet");
    for (index, first, last) in [(0, 1, 1_000_000), (1, 1_000_001, 2_000_000)] {
        manifest.push(segment(index, first, last)).unwrap();
    }
    let text = manifest.to_json();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..cases(20_000) {
        let bytes = mutate(&mut rng, text.as_bytes());
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if let Ok(m) = Manifest::parse(text) {
            let _ = (m.next_index(), m.prunable_below(), m.to_json());
        }
    }
}

#[test]
fn mutated_segments_are_reported_by_verify_never_a_panic() {
    // A small segment: the reader's paths are the same as for a full one, and each case is a
    // file written and read back.
    let dir = tempfile::tempdir().unwrap();
    let node = FakeNode::new(3);
    let rows = decode_page(&node.page(1, 3).unwrap(), 1).unwrap();
    let mut writer = SegmentWriter::create(dir.path(), "clean.parquet").unwrap();
    writer.append(&rows).unwrap();
    let (_, bytes, sha256) = writer.finish().unwrap();
    let file = dir.path().join("clean.parquet");
    let clean = std::fs::read(&file).unwrap();
    assert_eq!(read_rows(&file).unwrap(), rows);
    let mut manifest = Manifest::new("localnet");
    manifest
        .push(crate::SegmentEntry {
            file: "clean.parquet".into(),
            bytes,
            sha256,
            ..segment(0, 1, 3)
        })
        .unwrap();
    assert_eq!(verify(dir.path(), &manifest, None, 0), []);
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for _ in 0..cases(20_000) / 4 {
        let mutated = mutate(&mut rng, &clean);
        if mutated == clean {
            continue;
        }
        std::fs::write(&file, mutated).unwrap();
        let findings = verify(dir.path(), &manifest, None, 0);
        assert!(
            matches!(findings.as_slice(), [Finding::HashMismatch { .. }]),
            "{findings:?}"
        );
    }
}
