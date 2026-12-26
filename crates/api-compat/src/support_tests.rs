//! Helpers for the tests that read the recorded Gateway answers (test-only, as `*_tests.rs`).
#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::network::NetworkDefinition;
use radixd_index_store::Table;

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
