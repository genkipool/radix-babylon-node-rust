use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;

use radixd_config::Warning;
use radixd_i18n::Lang;

use super::*;

const FULL: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
const VALIDATOR_WITH_INDEX: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"validator\"\n[index]\nenabled = true\n";

fn catalog(lang: Lang) -> Catalog {
    Catalog::new(lang).unwrap()
}

fn files() -> BTreeMap<&'static str, Result<String, ReadError>> {
    BTreeMap::from([
        ("full.toml", Ok(FULL.to_owned())),
        ("validator.toml", Ok(VALIDATOR_WITH_INDEX.to_owned())),
        ("bad.toml", Ok(FULL.replace("full", "read"))),
        ("locked.toml", Err(ReadError::PermissionDenied)),
        ("binary.toml", Err(ReadError::NotText)),
        ("odd.toml", Err(ReadError::Other)),
    ])
}

fn invoke(lang: Lang, argv: &[&str], env: &[(&str, &str)]) -> Outcome {
    let files = files();
    let reader = move |p: &str| files.get(p).cloned().unwrap_or(Err(ReadError::NotFound));
    run(
        argv.iter().map(OsString::from).collect(),
        env.iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect(),
        &catalog(lang),
        &reader,
    )
}

#[test]
fn version_and_help() {
    let out = invoke(Lang::En, &["/usr/bin/radixd", "--version"], &[]);
    assert_eq!(out.code, exit::OK);
    assert_eq!(
        out.stdout,
        format!("radixd {}\n", env!("CARGO_PKG_VERSION"))
    );
    let help = invoke(Lang::En, &["babylon-nodecli-rust"], &[]);
    assert!(help.stdout.starts_with("Usage: babylon-nodecli-rust"));
}

#[test]
fn unknown_command_is_bad_usage() {
    let out = invoke(Lang::En, &["radixd", "frobnicate", "x"], &[]);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("frobnicate"));
    assert_eq!(out.stdout, "");
}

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
fn non_utf8_arguments_and_our_variables_are_refused_others_ignored() {
    let c = catalog(Lang::En);
    let reader = |_: &str| Ok(FULL.to_owned());
    let bad = OsString::from_vec(vec![0xff]);
    let out = run(vec!["radixd".into(), bad.clone()], vec![], &c, &reader);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("not valid text"));

    let argv: Vec<OsString> = ["radixd", "config", "check", "f"]
        .map(OsString::from)
        .to_vec();
    let foreign = vec![
        (OsString::from("FOO"), bad.clone()),
        (bad.clone(), bad.clone()),
    ];
    assert_eq!(run(argv.clone(), foreign, &c, &reader).code, exit::OK);

    let ours = vec![(OsString::from("RADIXD_NETWORK"), bad)];
    let out = run(argv, ours.clone(), &c, &reader);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("RADIXD_NETWORK"));
    // A command that does not read the configuration is not stopped by it.
    let version = run(vec!["radixd".into(), "--version".into()], ours, &c, &reader);
    assert_eq!(version.code, exit::OK);
}

#[test]
fn every_warning_has_a_message_in_every_language() {
    for lang in Lang::ALL {
        let c = catalog(lang);
        for w in Warning::ALL {
            assert!(c.has(&format!("warning-{}", w.code())), "{lang:?} {w:?}");
        }
    }
}

#[test]
fn program_name_strips_the_directory() {
    let name = |s: &str| program_name(Some(&OsString::from(s)));
    assert_eq!(
        name("/usr/bin/babylon-nodecli-rust"),
        "babylon-nodecli-rust"
    );
    assert_eq!(name("radixd"), "radixd");
    assert_eq!(name("/usr/bin/"), "radixd");
    assert_eq!(program_name(None), "radixd");
}

#[test]
fn a_launch_is_worked_out_from_the_java_section_and_its_environment_file() {
    let text = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\n\
        dist_dir = \"/opt/node/\"\nconfig_file = \"/srv/node.config\"\nstop_grace_seconds = 30\n";
    let config = radixd_config::check(text, []).unwrap().config;
    let launch = plan_launch(&config, Some("JAVA_OPTS=\"-Xmx2g\"\n")).unwrap();
    assert_eq!(launch.program, "/opt/node/bin/core");
    assert_eq!(launch.args, ["-config=/srv/node.config"]);
    assert_eq!(launch.cwd, "/opt/node/");
    assert_eq!(launch.env, [("JAVA_OPTS".to_owned(), "-Xmx2g".to_owned())]);
    assert_eq!(launch.health_url, radixd_config::DEFAULT_HEALTH_URL);
    assert_eq!(launch.stop_grace_ms, 30_000);
    assert_eq!(plan_launch(&config, None).unwrap().env, []);
    assert_eq!(
        plan_launch(&config, Some("ok=1\nbroken\n")),
        Err(LaunchError::EnvFile { line: 2 })
    );
}

#[test]
fn a_launch_without_paths_is_refused_in_the_reader_s_language() {
    let base = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
    let none = radixd_config::check(base, []).unwrap().config;
    assert_eq!(plan_launch(&none, None), Err(LaunchError::NoDistDir));
    let dist_only = radixd_config::check(&format!("{base}[java]\ndist_dir = \"/d\"\n"), [])
        .unwrap()
        .config;
    assert_eq!(
        plan_launch(&dist_only, None),
        Err(LaunchError::NoConfigFile)
    );
    let es = catalog(Lang::Es);
    for (e, words) in [
        (LaunchError::NoDistDir, "dist_dir"),
        (LaunchError::NoConfigFile, "config_file"),
        (LaunchError::EnvFile { line: 3 }, "línea 3"),
    ] {
        let text = launch_refusal("r.toml", &e, &es);
        assert!(text.contains(words) && !text.starts_with("run-"), "{text}");
    }
}
