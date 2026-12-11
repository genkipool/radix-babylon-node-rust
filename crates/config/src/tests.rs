use super::*;

pub(crate) const MINIMAL_FULL: &str =
    "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
const MINIMAL_VALIDATOR: &str =
    "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"validator\"\n";

fn no_env() -> Vec<(&'static str, &'static str)> {
    Vec::new()
}

pub(crate) fn ok(text: &str) -> Checked {
    check(text, no_env()).unwrap()
}

pub(crate) fn err(text: &str) -> ConfigError {
    check(text, no_env()).unwrap_err()
}

#[test]
fn full_node_defaults_follow_the_plan() {
    let checked = ok(MINIMAL_FULL);
    let c = &checked.config;
    assert!(c.index_enabled());
    assert_eq!(c.index_start(), crate::IndexStart::Seed);
    assert_eq!(c.serve_mode(), ServeMode::Private);
    assert!(!c.public_http);
    assert!(!c.archive.enabled);
    assert!(!c.snapshots_enabled());
    assert!(!c.iroh.relay.enabled);
    assert_eq!(checked.warnings, []);
}

#[test]
fn validator_defaults_are_consensus_only_and_warn_about_nothing() {
    let checked = ok(MINIMAL_VALIDATOR);
    assert!(!checked.config.index_enabled());
    assert_eq!(checked.config.serve_mode(), ServeMode::Private);
    assert!(!checked.config.snapshots_enabled());
    assert_eq!(checked.warnings, []);
}

#[test]
fn an_empty_index_is_seeded_unless_genesis_is_asked_for() {
    let genesis = format!("{MINIMAL_FULL}[index]\nstart = \"genesis\"\n");
    assert_eq!(
        ok(&genesis).config.index_start(),
        crate::IndexStart::Genesis
    );
    let seed = format!("{MINIMAL_FULL}[index]\nstart = \"seed\"\n");
    assert_eq!(ok(&seed).config.index_start(), crate::IndexStart::Seed);
    let bad = format!("{MINIMAL_FULL}[index]\nstart = \"snapshot\"\n");
    assert!(crate::check(&bad, Vec::new()).is_err());
}

#[test]
fn snapshots_follow_archive_unless_set() {
    let on = format!("{MINIMAL_FULL}[archive]\nenabled = true\ndestinations = [\"archive.org\"]\n");
    assert!(ok(&on).config.snapshots_enabled());
    let off = format!("{on}[snapshots]\nenabled = false\n");
    assert!(!ok(&off).config.snapshots_enabled());
}

#[test]
fn a_validator_may_turn_everything_on_and_hears_about_each() {
    let text = format!(
        "{MINIMAL_VALIDATOR}public_http = true\n[index]\nenabled = true\n[iroh]\nserve = \"public\"\n\
         [iroh.relay]\nenabled = true\n[archive]\nenabled = true\ndestinations = [\"s3\"]\n"
    );
    assert_eq!(ok(&text).warnings, Warning::ALL[..6].to_vec());
}

#[test]
fn serving_or_http_without_index_warns() {
    let text = format!(
        "{MINIMAL_FULL}public_http = true\n[index]\nenabled = false\n[iroh]\nserve = \"public\"\n"
    );
    assert_eq!(
        ok(&text).warnings,
        vec![Warning::ServeWithoutIndex, Warning::HttpWithoutIndex]
    );
}

#[test]
fn destinations_without_archive_and_archive_without_destinations_warn() {
    let unused = format!("{MINIMAL_FULL}[archive]\ndestinations = [\"huggingface\", \"local\"]\n");
    assert_eq!(ok(&unused).warnings, vec![Warning::DestinationsUnused]);
    let nowhere = format!("{MINIMAL_FULL}[archive]\nenabled = true\n");
    assert_eq!(
        ok(&nowhere).warnings,
        vec![Warning::ArchiveWithoutDestination]
    );
}

#[test]
fn a_syntax_error_says_where() {
    assert_eq!(
        err("schema_version = 1\nnetwork = [\n"),
        ConfigError::Syntax {
            line: 2,
            column: 12
        }
    );
    assert!(matches!(
        err("x = \"unterminated"),
        ConfigError::Syntax { line: 1, .. }
    ));
}

#[test]
fn an_unknown_key_is_named() {
    let text = format!("{MINIMAL_FULL}[iroh]\nserv = \"public\"\n");
    assert_eq!(
        err(&text),
        ConfigError::UnknownKey {
            key: "iroh.serv".into()
        }
    );
}

#[test]
fn a_bad_value_names_its_key_and_origin() {
    let file = MINIMAL_FULL.replace("full", "read");
    assert_eq!(
        err(&file),
        ConfigError::BadValue {
            key: Some("node_type".into()),
            origin: Some(Origin::File)
        }
    );
    let nested = format!("{MINIMAL_FULL}[iroh]\nserve = \"everyone\"\n");
    assert_eq!(
        err(&nested),
        ConfigError::BadValue {
            key: Some("iroh.serve".into()),
            origin: Some(Origin::File)
        }
    );
    let from_env = check(MINIMAL_FULL, [("RADIXD_IROH__RELAY__ENABLED", "yes")]).unwrap_err();
    assert_eq!(
        from_env,
        ConfigError::BadValue {
            key: Some("iroh.relay.enabled".into()),
            origin: Some(Origin::Env)
        }
    );
}

#[test]
fn a_value_that_cannot_be_located_is_still_refused() {
    assert_eq!(
        bad_value("a = 1\n", None, &Origins::default()),
        ConfigError::BadValue {
            key: None,
            origin: None
        }
    );
    assert_eq!(
        bad_value("[iroh]\n", Some(7), &Origins::default()),
        ConfigError::BadValue {
            key: None,
            origin: None
        }
    );
}

#[test]
fn a_required_key_missing_everywhere_is_named_and_the_environment_may_supply_it() {
    let text = "schema_version = 1\nnode_type = \"full\"\n";
    assert_eq!(
        err(text),
        ConfigError::MissingKey {
            key: "network".into()
        }
    );
    let checked = check(text, [("RADIXD_NETWORK", "stokenet")]).unwrap();
    assert_eq!(checked.config.network, Network::Stokenet);
}

#[test]
fn a_newer_schema_is_refused() {
    let text = MINIMAL_FULL.replace("schema_version = 1", "schema_version = 2");
    assert_eq!(err(&text), ConfigError::UnsupportedSchema { found: 2 });
}

#[test]
fn environment_wins_over_the_file_and_is_recorded() {
    let env = [
        ("RADIXD_NETWORK", "mainnet"),
        ("RADIXD_IROH__SERVE", "public"),
        ("RADIXD_IROH__RELAY__ENABLED", "true"),
        ("RADIXD_ARCHIVE__DESTINATIONS", "[\"s3\", \"local\"]"),
        ("PATH", "/usr/bin"),
    ];
    let checked = check(MINIMAL_FULL, env).unwrap();
    let c = &checked.config;
    assert_eq!(c.network, Network::Mainnet);
    assert_eq!(c.serve_mode(), ServeMode::Public);
    assert!(c.iroh.relay.enabled);
    assert_eq!(
        c.archive.destinations,
        vec![Destination::S3, Destination::Local]
    );
    assert_eq!(checked.origins.get("network"), Some(&Origin::Env));
    assert_eq!(checked.origins.get("node_type"), Some(&Origin::File));
    assert_eq!(
        checked.origins.get("archive.destinations"),
        Some(&Origin::Env)
    );
    assert_eq!(checked.origins.get("index.enabled"), None);
}

#[test]
fn an_unknown_override_is_refused_by_name_without_its_value() {
    let e = check(MINIMAL_FULL, [("RADIXD_IROH__SERV", "s3cr3t")]).unwrap_err();
    assert_eq!(
        e,
        ConfigError::UnknownOverride {
            name: "RADIXD_IROH__SERV".into()
        }
    );
    assert!(!e.to_string().contains("s3cr3t"));
}

#[test]
fn an_override_into_a_value_that_is_not_a_section_is_refused() {
    // The file must parse but `iroh` is a value here, so it fails as an unknown key first;
    // reaching set_path needs a known section that the file wrote as a value.
    let mut table: toml::Table = "iroh = 3".parse().unwrap();
    let e = overrides::apply_env(
        &mut table,
        &[("RADIXD_IROH__SERVE", "public")],
        &known_keys(),
        &mut Origins::default(),
    )
    .unwrap_err();
    assert_eq!(
        e,
        ConfigError::OverrideHitsValue {
            name: "RADIXD_IROH__SERVE".into()
        }
    );
}

#[test]
fn every_key_sets_every_field() {
    // `every_key()` must leave no `Option` at `None`: a `None` is skipped when serialized, so its
    // key would silently be missing from `known_keys()`. JSON keeps it as `null`, which shows it.
    fn no_nulls(v: &serde_json::Value, path: &str) {
        match v {
            serde_json::Value::Null => panic!("every_key() leaves {path} unset"),
            serde_json::Value::Object(m) => m
                .iter()
                .for_each(|(k, v)| no_nulls(v, &format!("{path}.{k}"))),
            _ => {}
        }
    }
    let json = serde_json::to_value(Config::every_key()).unwrap();
    no_nulls(&json, "config");
}

#[test]
fn known_keys_come_from_the_schema_and_cover_every_field() {
    let keys = known_keys();
    for k in [
        "schema_version",
        "network",
        "node_type",
        "public_http",
        "index.enabled",
        "index.dir",
        "index.api_bind",
        "index.start",
        "iroh.serve",
        "iroh.relay.enabled",
        "archive.enabled",
        "archive.destinations",
        "snapshots.enabled",
        "java.dist_dir",
        "java.config_file",
        "java.environment_file",
        "java.health_url",
        "java.stop_grace_seconds",
        "java.class_data_archive",
        "java.working_dir",
        "java.keystore_password_credential",
        "java.keystore_password_file",
        "java.keystore_password_prompt",
        "admin.socket",
        "admin.audit_log",
        "metrics.enabled",
        "metrics.bind",
    ] {
        assert!(keys.iter().any(|x| x == k), "{k} missing");
    }
    assert_eq!(keys.len(), 27);
    // Every key can be overridden from the environment.
    for k in &keys {
        let name = format!("{ENV_PREFIX}{}", k.to_ascii_uppercase().replace('.', "__"));
        let mut table = toml::Table::new();
        overrides::apply_env(&mut table, &[(&name, "1")], &keys, &mut Origins::default()).unwrap();
    }
}

#[test]
fn effective_shows_every_key_after_defaults() {
    let checked = ok(MINIMAL_VALIDATOR);
    let eff = effective(&checked.config);
    let mut keys: Vec<&String> = eff.keys().collect();
    let mut known = known_keys();
    known.sort();
    keys.sort();
    assert_eq!(keys, known.iter().collect::<Vec<_>>());
    assert_eq!(eff["node_type"], "validator");
    assert_eq!(eff["network"], "mainnet");
    assert_eq!(eff["index.enabled"], "false");
    assert_eq!(eff["iroh.serve"], "private");
    assert_eq!(eff["snapshots.enabled"], "false");
    assert_eq!(eff["archive.destinations"], "[]");
}

#[test]
fn warning_codes_are_unique() {
    let mut codes: Vec<&str> = Warning::ALL.iter().map(|w| w.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), Warning::ALL.len());
}

#[test]
fn errors_display_for_logs() {
    assert_eq!(
        ConfigError::MissingKey {
            key: "network".into()
        }
        .to_string(),
        "missing key network"
    );
}

const COMMENTED: &str = "# my node\nschema_version = 1\nnetwork = \"stokenet\" # kept\nnode_type = \"full\"\n\n[iroh]\n# who may read\nserve = \"private\"\n";

#[test]
fn set_key_changes_one_value_and_keeps_comments_and_order() {
    let e = set_key(COMMENTED, "iroh.serve", "public", &[]).unwrap();
    assert_eq!(
        e.text,
        COMMENTED.replace("serve = \"private\"", "serve = \"public\"")
    );
    assert_eq!(e.checked.config.serve_mode(), ServeMode::Public);
    assert_eq!(e.hidden_by, None);
    let e = set_key(COMMENTED, "network", "mainnet", &[]).unwrap();
    assert!(
        e.text.contains("network = \"mainnet\" # kept"),
        "{}",
        e.text
    );
}

#[test]
fn set_key_creates_missing_sections_and_takes_literals() {
    let e = set_key(
        MINIMAL_FULL,
        "archive.destinations",
        r#"["s3", "local"]"#,
        &[],
    )
    .unwrap();
    assert!(
        e.text
            .contains("[archive]\ndestinations = [\"s3\", \"local\"]"),
        "{}",
        e.text
    );
    let e = set_key(&e.text, "archive.enabled", "true", &[]).unwrap();
    assert!(e.checked.config.archive.enabled);
    let e = set_key(MINIMAL_FULL, "public_http", "true", &[]).unwrap();
    assert!(e.checked.config.public_http);
}

#[test]
fn set_key_refuses_unknown_keys_bad_values_and_broken_files() {
    assert_eq!(
        set_key(MINIMAL_FULL, "iroh.serv", "x", &[]).unwrap_err(),
        ConfigError::UnknownKey {
            key: "iroh.serv".into()
        }
    );
    assert!(matches!(
        set_key(MINIMAL_FULL, "node_type", "read", &[]).unwrap_err(),
        ConfigError::BadValue { .. }
    ));
    assert!(matches!(
        set_key("network = [", "network", "mainnet", &[]).unwrap_err(),
        ConfigError::Syntax { .. }
    ));
    let scalar_section = format!("{MINIMAL_FULL}iroh = 3\n");
    assert!(set_key(&scalar_section, "iroh.serve", "public", &[]).is_err());
}

#[test]
fn set_key_says_when_an_environment_variable_hides_the_change() {
    let env = [("RADIXD_IROH__SERVE", "private")];
    let e = set_key(COMMENTED, "iroh.serve", "public", &env).unwrap();
    assert_eq!(e.hidden_by.as_deref(), Some("RADIXD_IROH__SERVE"));
    assert_eq!(e.checked.config.serve_mode(), ServeMode::Private);
}

#[test]
fn the_default_health_url_is_the_node_s_default_system_api() {
    // RadixNodeModule.java:117-126 at v1.4.0.0: System API 127.0.0.1:3334; 3336 is Engine State.
    assert_eq!(DEFAULT_HEALTH_URL, "http://127.0.0.1:3334/system/health");
}
