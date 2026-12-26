//! Real node data for tests. A small mainnet corpus lives in the repository
//! (`testdata/mainnet/`, zstd-compressed JSON cut by `scripts/testdata/mainnet-corpus.py`) so the
//! tests that need real receipts run on every `cargo test`; an environment variable points the
//! same tests at larger data saved from a node (`scripts/qa/real-data-tests.sh`). The fuzz tests
//! share their seeded generator from [`fuzz`].
#![warn(missing_docs)]

pub mod fuzz;

use std::path::PathBuf;

/// The corpus directory, `testdata/mainnet` at the workspace root.
#[must_use]
pub fn mainnet_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/mainnet")
}

/// A text file under `testdata/` (its path from there), such as the Gateway's recorded answers
/// the conformance tests compare with: kept out of every crate's sources, read when a test runs.
///
/// # Errors
/// When the file cannot be read; the error names it.
pub fn text(relative: &str) -> std::io::Result<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(relative);
    std::fs::read_to_string(&path)
        .map_err(|e| std::io::Error::new(e.kind(), format!("testdata/{relative}: {e}")))
}

/// A file of the corpus by its name without `.json.zst`, as a path string.
#[must_use]
pub fn mainnet(name: &str) -> String {
    mainnet_dir()
        .join(format!("{name}.json.zst"))
        .to_string_lossy()
        .into_owned()
}

/// Every corpus file named `<prefix>-<n>`, in order of `n`, joined by commas.
#[must_use]
pub fn mainnet_series(prefix: &str) -> String {
    let mut found: Vec<(u32, String)> = std::fs::read_dir(mainnet_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let n = name.strip_prefix(prefix)?.strip_prefix('-')?;
            let n = n.strip_suffix(".json.zst")?.parse().ok()?;
            Some((n, entry.path().to_string_lossy().into_owned()))
        })
        .collect();
    found.sort();
    found
        .into_iter()
        .map(|(_, p)| p)
        .collect::<Vec<_>>()
        .join(",")
}

/// The variable's value when it is set and not empty, otherwise `fallback`.
#[must_use]
pub fn var_or(name: &str, fallback: impl FnOnce() -> String) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(fallback)
}

/// The real-data variable `name` the tests read, or the corpus files that stand in for it:
/// `RADIXD_N10A_PAGES` N10a pages, `RADIXD_OFFICIAL_PAGES` the same versions from
/// `/stream/transactions`, `RADIXD_BALANCE_PAGES` the same with `balance_changes`,
/// `RADIXD_VAULT_SEED` the vaults made before them, `RADIXD_KV_OWNERS` the owners of the key-value
/// stores made before them, `RADIXD_N10A_PAGE` and `RADIXD_N10A_FROM` a recent page and its first version, `RADIXD_PROOFS` epoch proofs. Other names have no corpus.
#[must_use]
pub fn var_or_mainnet(name: &str) -> String {
    var_or(name, || match name {
        "RADIXD_N10A_PAGES" => mainnet_series("n10a"),
        "RADIXD_OFFICIAL_PAGES" => mainnet_series("stream"),
        "RADIXD_BALANCE_PAGES" => mainnet_series("balances"),
        "RADIXD_VAULT_SEED" => mainnet("vault-seed"),
        "RADIXD_KV_OWNERS" => mainnet("kv-owners"),
        "RADIXD_N10A_PAGE" => mainnet("n10a-recent"),
        // A page given by hand without its start is read from version 1, as before.
        "RADIXD_N10A_FROM" if std::env::var("RADIXD_N10A_PAGE").is_ok() => "1".into(),
        "RADIXD_N10A_FROM" => RECENT_FROM.to_string(),
        "RADIXD_PROOFS" => mainnet("epoch-proofs"),
        _ => String::new(),
    })
}

/// The first version of the corpus' recent page.
pub const RECENT_FROM: u64 = 575_632_398;

/// A file's bytes, unpacked when its name ends in `.zst`: a stand-in for `std::fs::read`.
///
/// # Errors
/// When the file cannot be read or unpacked.
pub fn read(path: impl AsRef<std::path::Path>) -> std::io::Result<Vec<u8>> {
    let path = path.as_ref();
    let body = std::fs::read(path)?;
    if path.extension().is_some_and(|e| e == "zst") {
        zstd::decode_all(body.as_slice())
    } else {
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corpus_is_there_and_unpacks() {
        let pages = mainnet_series("n10a");
        assert_eq!(pages.split(',').count(), 10);
        for name in ["n10a-recent", "vault-seed", "epoch-proofs"] {
            let body = read(mainnet(name)).unwrap();
            assert!(body.starts_with(b"{"), "{name}");
        }
    }

    #[test]
    fn an_unset_variable_falls_back() {
        assert_eq!(var_or("RADIXD_TESTDATA_NEVER_SET", || "x".into()), "x");
        assert_eq!(var_or_mainnet("RADIXD_TESTDATA_NEVER_SET"), "");
    }
}
