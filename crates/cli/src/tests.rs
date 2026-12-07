use std::collections::BTreeMap;

use radixd_config::Warning;
use radixd_i18n::Lang;

use super::*;

struct FakeHost {
    files: BTreeMap<&'static str, &'static str>,
    env: Vec<(String, String)>,
}

impl FakeHost {
    fn new() -> Self {
        Self {
            files: BTreeMap::new(),
            env: Vec::new(),
        }
    }

    fn with_file(mut self, path: &'static str, text: &'static str) -> Self {
        self.files.insert(path, text);
        self
    }
}

impl Host for FakeHost {
    fn read_file(&self, path: &str) -> Result<String, String> {
        self.files
            .get(path)
            .map(|t| (*t).to_owned())
            .ok_or_else(|| "not found".to_owned())
    }

    fn env(&self) -> Vec<(String, String)> {
        self.env.clone()
    }
}

fn en() -> Catalog {
    Catalog::new(Lang::En).unwrap()
}

const VALIDATOR_WITH_INDEX: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"validator\"\n[index]\nenabled = true\n";

#[test]
fn version_and_help() {
    let host = FakeHost::new();
    let out = run("radixd", &["--version"], &en(), &host);
    assert_eq!(out.code, 0);
    assert_eq!(
        out.stdout,
        format!("radixd {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = run("babylon-nodecli-rust", &[], &en(), &host);
    assert!(help.stdout.starts_with("Usage: babylon-nodecli-rust"));
}

#[test]
fn unknown_command_is_bad_usage() {
    let out = run("radixd", &["frobnicate", "x"], &en(), &FakeHost::new());
    assert_eq!(out.code, 2);
    assert!(out.stderr.contains("frobnicate"));
    assert!(out.stdout.is_empty());
}

#[test]
fn config_check_reports_values_origins_and_warnings() {
    let mut host = FakeHost::new().with_file("radixd.toml", VALIDATOR_WITH_INDEX);
    host.env.push(("RADIXD_NETWORK".into(), "mainnet".into()));
    let out = run(
        "babylon-nodecli-rust",
        &["config", "check", "radixd.toml"],
        &en(),
        &host,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.contains("node_type = validator  (file)"));
    assert!(out.stdout.contains("network = mainnet  (environment)"));
    assert!(out.stdout.contains("iroh.serve = private  (default)"));
    assert!(out.stdout.contains("One combination deserves a look"));
    let expected = en().text(&format!("warning-{}", Warning::ValidatorIndex.code()), &[]);
    assert!(out.stdout.contains(&expected));
}

#[test]
fn config_check_refuses_an_invalid_file_and_a_missing_one() {
    let host = FakeHost::new().with_file("bad.toml", "schema_version = 1\nnode_type = \"read\"\n");
    let out = run("radixd", &["config", "check", "bad.toml"], &en(), &host);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("bad.toml was not accepted"));
    let missing = run("radixd", &["config", "check", "nope.toml"], &en(), &host);
    assert_eq!(missing.code, 1);
    assert!(
        missing
            .stderr
            .contains("Could not read nope.toml: not found")
    );
}

#[test]
fn every_warning_has_a_message_in_every_language() {
    let all = Warning::ALL;
    for lang in Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        for w in all {
            assert!(
                catalog.has(&format!("warning-{}", w.code())),
                "{lang:?} {w:?}"
            );
        }
    }
}

#[test]
fn program_name_strips_the_directory() {
    assert_eq!(
        program_name(Some("/usr/bin/babylon-nodecli-rust")),
        "babylon-nodecli-rust"
    );
    assert_eq!(program_name(Some("radixd")), "radixd");
    assert_eq!(program_name(Some("/usr/bin/")), "radixd");
    assert_eq!(program_name(None), "radixd");
}

#[test]
fn config_check_without_warnings_lists_values_only() {
    let host = FakeHost::new().with_file(
        "ok.toml",
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n",
    );
    let out = run("radixd", &["config", "check", "ok.toml"], &en(), &host);
    assert_eq!(out.code, 0);
    assert!(out.stdout.starts_with("ok.toml is valid."));
    assert!(!out.stdout.contains("deserve"));
}
