//! Helpers for the tests that read the recorded Gateway answers (test-only, as `*_tests.rs`).
#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::network::NetworkDefinition;
use radixd_index_store::Table;
use radixd_testdata::fuzz::Rng;

/// A row of the index: its table, key and value.
pub(crate) type TableRow = (Table, Vec<u8>, Vec<u8>);

/// Every file under `dir`.
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// The lines of a gzip file.
fn gunzip_lines(path: &std::path::Path) -> Vec<String> {
    let out = std::process::Command::new("gzip")
        .arg("-dc")
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Hands `check` each answer recorded in the files whose name ends in `file`: its network, its
/// line and that line parsed. False, with nothing checked, without `RADIXD_RECORDINGS`.
pub(crate) fn each_recorded(
    file: &str,
    mut check: impl FnMut(&NetworkDefinition, &str, &serde_json::Value),
) -> bool {
    let Some(root) = std::env::var_os("RADIXD_RECORDINGS") else {
        return false;
    };
    for path in walk(std::path::Path::new(&root)) {
        let name = path.to_string_lossy();
        if !name.ends_with(file) {
            continue;
        }
        let network = if name.contains("/mainnet/") {
            NetworkDefinition::mainnet()
        } else {
            NetworkDefinition::stokenet()
        };
        for line in gunzip_lines(&path) {
            check(&network, &line, &serde_json::from_str(&line).unwrap());
        }
    }
    true
}

/// What a mutation inserts: JSON structure, escapes, comments, the reader's constructors and
/// literals, a huge exponent and a byte that is not UTF-8.
const PIECES: [&[u8]; 16] = [
    b"{",
    b"}",
    b"[",
    b"]",
    b"\"",
    b",",
    b":",
    b"\\u",
    b"/*",
    b"//",
    b"new Date(",
    b"'",
    b"1e999999",
    b"\xff",
    b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
    b"NaN",
];

/// `body` with up to four bytes or [`PIECES`] put in, taken out or changed.
pub(crate) fn mutate(rng: &mut Rng, body: &str) -> String {
    let mut b = body.as_bytes().to_vec();
    for _ in 0..=rng.below(4) {
        let at = rng.below(b.len() + 1);
        match rng.below(3) {
            0 => {
                let piece = PIECES[rng.below(PIECES.len())];
                b.splice(at..at, piece.iter().copied());
            }
            1 if at < b.len() => {
                b.remove(at);
            }
            _ if at < b.len() => b[at] = rng.byte(),
            _ => b.push(rng.byte()),
        }
    }
    String::from_utf8_lossy(&b).into_owned()
}
