use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;

use radixd_config::{ConfigError, Warning};
use radixd_i18n::Lang;

use crate::tests::{FULL, FakeFiles, argv, catalog, invoke};
use crate::*;

use super::refusal;

#[test]
fn config_check_reports_values_origins_and_warnings_with_exit_1() {
    let out = invoke(
        Lang::En,
        &["babylon-nodecli-rust", "config", "check", "validator.toml"],
        &[("RADIXD_NETWORK", "mainnet"), ("HOME", "/somewhere")],
    );
    assert_eq!(out.code, exit::WARNING, "{}", out.stderr);
    assert!(out.stdout.contains("node_type = validator  (file)"));
    assert!(out.stdout.contains("network = mainnet  (environment)"));
    assert!(out.stdout.contains("iroh.serve = private  (default)"));
    assert!(out.stdout.contains("archive.destinations = []  (default)"));
    assert!(out.stdout.contains("One combination deserves a look"));
    let id = format!("warning-{}", Warning::ValidatorIndex.code());
    assert!(out.stdout.contains(&catalog(Lang::En).text(&id, &[])));
}

#[test]
fn config_check_without_warnings_exits_0() {
    let out = invoke(Lang::En, &["radixd", "config", "check", "full.toml"], &[]);
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.starts_with("full.toml is valid."));
    assert!(!out.stdout.contains("deserve"));
}

type Case = (
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
    &'static str,
);

#[test]
fn every_refusal_is_critical_and_entirely_in_the_reader_s_language() {
    const CHECK: [&str; 4] = ["radixd", "config", "check", "full.toml"];
    let cases: [Case; 9] = [
        (
            &["radixd", "config", "check", "bad.toml"],
            &[],
            "El valor de node_type (fichero) no es válido",
        ),
        (
            &["radixd", "config", "check", "nope.toml"],
            &[],
            "el fichero no existe",
        ),
        (
            &["radixd", "config", "check", "locked.toml"],
            &[],
            "permiso denegado",
        ),
        (
            &["radixd", "config", "check", "binary.toml"],
            &[],
            "no es texto UTF-8",
        ),
        (
            &["radixd", "config", "check", "odd.toml"],
            &[],
            "No se pudo leer odd.toml.",
        ),
        (
            &CHECK,
            &[("RADIXD_IROH__SERV", "x")],
            "RADIXD_IROH__SERV no corresponde",
        ),
        (&CHECK, &[("RADIXD_SCHEMA_VERSION", "9")], "versión 9"),
        (
            &CHECK,
            &[("RADIXD_PUBLIC_HTTP", "maybe")],
            "public_http (variable de entorno)",
        ),
        (&CHECK, &[("RADIXD_NODE_TYPE", "[1")], "node_type"),
    ];
    for (argv, env, expected) in cases {
        let out = invoke(Lang::Es, argv, env);
        assert_eq!(out.code, exit::CRITICAL, "{argv:?} {env:?}: {}", out.stderr);
        assert!(
            out.stderr.contains(expected),
            "{argv:?} {env:?}: {}",
            out.stderr
        );
        for english in ["invalid", "not found", "unknown", "error"] {
            assert!(!out.stderr.contains(english), "English in: {}", out.stderr);
        }
    }
}

#[test]
fn every_config_error_has_its_own_sentence() {
    let c = catalog(Lang::En);
    let errors = [
        ConfigError::Syntax {
            line: 2,
            column: 12,
        },
        ConfigError::UnknownKey {
            key: "iroh.serv".into(),
        },
        ConfigError::MissingKey {
            key: "network".into(),
        },
        ConfigError::BadValue {
            key: Some("network".into()),
            origin: None,
        },
        ConfigError::BadValue {
            key: None,
            origin: None,
        },
        ConfigError::UnknownOverride {
            name: "RADIXD_X".into(),
        },
        ConfigError::OverrideHitsValue {
            name: "RADIXD_IROH__SERVE".into(),
        },
        ConfigError::UnsupportedSchema { found: 9 },
    ];
    let mut seen: Vec<String> = errors.iter().map(|e| refusal("f.toml", e, &c)).collect();
    for s in &seen {
        assert!(!s.starts_with("config-error"), "missing catalog entry: {s}");
    }
    assert!(seen[0].contains("line 2, column 12"));
    assert!(seen[3].contains("(default)"));
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), errors.len());
}

#[test]
fn config_get_shows_a_value_and_its_origin() {
    let files = FakeFiles::of(FULL);
    let c = catalog(Lang::En);
    let out = run(
        argv(&["radixd", "config", "get", "iroh.serve", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(
        (out.code, out.stdout.as_str()),
        (exit::OK, "private  (default)\n")
    );
    let out = run(
        argv(&["radixd", "config", "get", "node_type", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.stdout, "full  (file)\n");
    let out = run(
        argv(&["radixd", "config", "get", "nope", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::USAGE);
    let out = run(
        argv(&["radixd", "config", "get", "network"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(
        out.code,
        exit::CRITICAL,
        "the default path does not exist here"
    );
    let out = run(
        argv(&["radixd", "config", "get", "network", "bad.toml"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::CRITICAL);
}

#[test]
fn config_set_writes_only_a_valid_result_and_reports_warnings_and_hiding() {
    let files = FakeFiles::of(FULL);
    let c = catalog(Lang::En);
    let out = run(
        argv(&["radixd", "config", "set", "iroh.serve", "public", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(files.get("f").contains("serve = \"public\""));
    assert!(out.stdout.contains("f.bak"));

    let before = files.get("f");
    let out = run(
        argv(&["radixd", "config", "set", "node_type", "read", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert_eq!(files.get("f"), before, "a refused change writes nothing");

    let out = run(
        argv(&["radixd", "config", "set", "index.enabled", "false", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::WARNING, "serving without indices warns");

    let hide = vec![(
        OsString::from("RADIXD_PUBLIC_HTTP"),
        OsString::from("false"),
    )];
    let out = run(
        argv(&["radixd", "config", "set", "public_http", "false", "f"]),
        hide,
        &c,
        &files,
    );
    assert_eq!(out.code, exit::WARNING);
    assert!(
        out.stdout
            .contains("RADIXD_PUBLIC_HTTP overrides public_http"),
        "{}",
        out.stdout
    );
}

#[test]
fn config_set_failures_change_nothing() {
    let c = catalog(Lang::Es);
    let mut files = FakeFiles::of(FULL);
    files.fail_writes = true;
    let out = run(
        argv(&["radixd", "config", "set", "iroh.serve", "public", "f"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("permiso denegado"), "{}", out.stderr);
    assert_eq!(files.get("f"), FULL);
    let out = run(
        argv(&["radixd", "config", "set", "iroh.serve", "public"]),
        vec![],
        &c,
        &files,
    );
    assert_eq!(out.code, exit::CRITICAL, "missing default file");
    let bad = vec![(OsString::from("RADIXD_X"), OsString::from_vec(vec![0xff]))];
    let out = run(
        argv(&["radixd", "config", "set", "iroh.serve", "public", "f"]),
        bad,
        &c,
        &files,
    );
    assert_eq!(out.code, exit::CRITICAL);
}
