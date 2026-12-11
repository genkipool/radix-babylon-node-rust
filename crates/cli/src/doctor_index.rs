//! `doctor`'s check on the node's own index: whether `radixd run` will find one, and if it is
//! empty, how it will be filled (`[index] start`) and whether that can work. Read-only: it looks
//! at directory listings and never opens the index, which a running node holds.

use radixd_config::{Config, IndexStart};

use crate::doctor_cmd::{Finding, Level, finding};
use crate::files::Host;

/// The file every `RocksDB` database has once it holds anything.
const DB_MARKER: &str = "CURRENT";

/// The check on the index; none when the configuration keeps no index.
pub(crate) fn index_findings(
    config: &Config,
    node_db: Option<&str>,
    host: &dyn Host,
) -> Vec<Finding> {
    if !config.index_enabled() {
        return Vec::new();
    }
    if !cfg!(feature = "index") {
        return vec![finding(Level::Warning, "doctor-index-not-built", &[])];
    }
    let dir = config.index_dir();
    let has_db = |d: &str| host.list(d).iter().any(|e| e == DB_MARKER);
    let found = if has_db(dir) {
        finding(Level::Ok, "doctor-index-present", &[("dir", dir)])
    } else {
        match (config.index_start(), node_db) {
            (IndexStart::Genesis, _) => finding(
                Level::Warning,
                "doctor-index-empty-genesis",
                &[("dir", dir)],
            ),
            (IndexStart::Seed, None) => {
                finding(Level::Warning, "doctor-index-no-node-db", &[("dir", dir)])
            }
            (IndexStart::Seed, Some(node)) if !has_db(node) => finding(
                Level::Warning,
                "doctor-index-node-db-missing",
                &[("dir", dir), ("node", node)],
            ),
            (IndexStart::Seed, Some(node)) => finding(
                Level::Ok,
                "doctor-index-will-seed",
                &[("dir", dir), ("node", node)],
            ),
        }
    };
    vec![found]
}

#[cfg(test)]
#[path = "doctor_index_tests.rs"]
mod tests;
