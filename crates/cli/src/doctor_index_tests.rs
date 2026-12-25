use super::*;
use crate::tests::FakeHost;

const FULL: &str = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\n";
const NODE: &str = "/data/state_manager";

fn config(extra: &str) -> Config {
    radixd_config::check(&format!("{FULL}{extra}"), Vec::new())
        .unwrap()
        .config
}

/// A host where each of `dbs` holds a `RocksDB` database.
fn host(dbs: &[&str]) -> FakeHost {
    let h = FakeHost::new();
    for db in dbs {
        h.files
            .borrow_mut()
            .insert(format!("{db}/{DB_MARKER}"), Ok("MANIFEST-000001\n".into()));
    }
    h
}

fn ids(findings: &[Finding]) -> Vec<(Level, &'static str)> {
    findings.iter().map(|f| (f.level, f.id)).collect()
}

#[test]
fn a_validator_without_an_index_is_not_checked() {
    let c = radixd_config::check(
        "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"validator\"\n",
        Vec::new(),
    )
    .unwrap()
    .config;
    assert_eq!(index_findings(&c, Some(NODE), &host(&[])), []);
}

#[test]
#[cfg(feature = "index")]
fn an_index_that_holds_a_database_is_followed() {
    let c = config("");
    let found = index_findings(&c, None, &host(&[c.index_dir()]));
    assert_eq!(ids(&found), [(Level::Ok, "doctor-index-present")]);
}

#[test]
#[cfg(feature = "index")]
fn an_empty_index_is_seeded_when_the_node_database_is_there() {
    let found = index_findings(&config(""), Some(NODE), &host(&[NODE]));
    assert_eq!(ids(&found), [(Level::Ok, "doctor-index-will-seed")]);
    assert!(
        found[0]
            .args
            .iter()
            .any(|(k, v)| *k == "node" && v.as_str() == NODE)
    );
}

#[test]
#[cfg(feature = "index")]
fn an_empty_index_with_nothing_to_seed_from_is_a_warning() {
    let c = config("");
    let missing = index_findings(&c, Some(NODE), &host(&[]));
    assert_eq!(
        ids(&missing),
        [(Level::Warning, "doctor-index-node-db-missing")]
    );
    let unset = index_findings(&c, None, &host(&[]));
    assert_eq!(ids(&unset), [(Level::Warning, "doctor-index-no-node-db")]);
}

#[test]
#[cfg(feature = "index")]
fn an_empty_index_filled_from_genesis_is_a_warning_even_with_a_node_database() {
    let found = index_findings(
        &config("[index]\nstart = \"genesis\"\n"),
        Some(NODE),
        &host(&[NODE]),
    );
    assert_eq!(
        ids(&found),
        [(Level::Warning, "doctor-index-empty-genesis")]
    );
}

#[test]
#[cfg(not(feature = "index"))]
fn a_build_without_the_index_says_so_whatever_is_on_disk() {
    let c = config("");
    let found = index_findings(&c, Some(NODE), &host(&[c.index_dir(), NODE]));
    assert_eq!(ids(&found), [(Level::Warning, "doctor-index-not-built")]);
}
