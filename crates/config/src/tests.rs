use super::*;

const MINIMAL_FULL: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
const MINIMAL_VALIDATOR: &str =
    "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"validator\"\n";

fn no_env() -> Vec<(&'static str, &'static str)> {
    Vec::new()
}

#[test]
fn full_node_defaults_follow_the_plan() {
    let checked = check(MINIMAL_FULL, no_env()).unwrap();
    let c = &checked.config;
    assert!(c.index_enabled());
    assert_eq!(c.serve_mode(), ServeMode::Private);
    assert!(!c.http.public);
    assert!(!c.archive.enabled);
    assert!(!c.snapshots_enabled());
    assert!(!c.iroh.relay.enabled);
    assert!(checked.warnings.is_empty());
}

#[test]
fn validator_defaults_are_consensus_only_and_warn_about_nothing() {
    let checked = check(MINIMAL_VALIDATOR, no_env()).unwrap();
    assert!(!checked.config.index_enabled());
    assert_eq!(checked.config.serve_mode(), ServeMode::Private);
    assert!(!checked.config.snapshots_enabled());
    assert!(checked.warnings.is_empty());
}

#[test]
fn snapshots_follow_archive_unless_set() {
    let on = format!("{MINIMAL_FULL}[archive]\nenabled = true\ndestinations = [\"archive.org\"]\n");
    assert!(check(&on, no_env()).unwrap().config.snapshots_enabled());
    let off = format!("{on}[snapshots]\nenabled = false\n");
    assert!(!check(&off, no_env()).unwrap().config.snapshots_enabled());
}

#[test]
fn a_validator_may_turn_everything_on_and_hears_about_each() {
    let text = format!(
        "{MINIMAL_VALIDATOR}[index]\nenabled = true\n[iroh]\nserve = \"public\"\n\
         [iroh.relay]\nenabled = true\n[http]\npublic = true\n\
         [archive]\nenabled = true\ndestinations = [\"s3\"]\n"
    );
    let checked = check(&text, no_env()).unwrap();
    assert_eq!(
        checked.warnings,
        vec![
            Warning::ValidatorIndex,
            Warning::ValidatorServesPublic,
            Warning::ValidatorPublicHttp,
            Warning::ValidatorArchive,
            Warning::ValidatorRelay,
            Warning::ValidatorSnapshots,
        ]
    );
}

#[test]
fn serving_or_http_without_index_warns() {
    let text = format!(
        "{MINIMAL_FULL}[index]\nenabled = false\n[iroh]\nserve = \"public\"\n[http]\npublic = true\n"
    );
    let w = check(&text, no_env()).unwrap().warnings;
    assert_eq!(
        w,
        vec![Warning::ServeWithoutIndex, Warning::HttpWithoutIndex]
    );
}

#[test]
fn destinations_without_archive_and_archive_without_destinations_warn() {
    let unused = format!("{MINIMAL_FULL}[archive]\ndestinations = [\"huggingface\", \"local\"]\n");
    assert_eq!(
        check(&unused, no_env()).unwrap().warnings,
        vec![Warning::DestinationsUnused]
    );
    let nowhere = format!("{MINIMAL_FULL}[archive]\nenabled = true\n");
    assert_eq!(
        check(&nowhere, no_env()).unwrap().warnings,
        vec![Warning::ArchiveWithoutDestination]
    );
}

#[test]
fn unknown_keys_and_values_are_refused() {
    let unknown = format!("{MINIMAL_FULL}[iroh]\nserv = \"public\"\n");
    assert!(matches!(
        check(&unknown, no_env()),
        Err(ConfigError::Invalid(_))
    ));
    let bad_value = MINIMAL_FULL.replace("full", "read");
    assert!(matches!(
        check(&bad_value, no_env()),
        Err(ConfigError::Invalid(_))
    ));
    assert!(matches!(
        check("not toml [", no_env()),
        Err(ConfigError::Invalid(_))
    ));
}

#[test]
fn a_newer_schema_is_refused() {
    let text = MINIMAL_FULL.replace("schema_version = 1", "schema_version = 2");
    assert_eq!(
        check(&text, no_env()),
        Err(ConfigError::UnsupportedSchema { found: 2 })
    );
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
        checked.origins.get("iroh.relay.enabled"),
        Some(&Origin::Env)
    );
    assert_eq!(checked.origins.get("index.enabled"), None);
}

#[test]
fn an_unknown_override_is_refused_by_name_without_its_value() {
    let err = check(MINIMAL_FULL, [("RADIXD_IROH__SERV", "s3cr3t")]).unwrap_err();
    assert_eq!(
        err,
        ConfigError::BadOverride {
            name: "RADIXD_IROH__SERV".into(),
            reason: "no such key".into()
        }
    );
    assert!(!err.to_string().contains("s3cr3t"));
}

#[test]
fn an_override_into_a_value_that_is_not_a_section_is_refused() {
    let text = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\niroh = 3\n";
    let err = check(text, [("RADIXD_IROH__SERVE", "public")]).unwrap_err();
    assert!(matches!(err, ConfigError::BadOverride { .. }));
}

#[test]
fn every_known_key_exists_in_the_schema() {
    let full = "schema_version = 1\nnetwork = \"localnet\"\nnode_type = \"full\"\n\
        [index]\nenabled = true\n[iroh]\nserve = \"off\"\n[iroh.relay]\nenabled = false\n\
        [http]\npublic = false\n[archive]\nenabled = false\ndestinations = []\n\
        [snapshots]\nenabled = false\n";
    let checked = check(full, no_env()).unwrap();
    let file_keys: Vec<&str> = checked.origins.keys().map(String::as_str).collect();
    let mut known = overrides::KNOWN_KEYS.to_vec();
    known.sort_unstable();
    assert_eq!(file_keys, known);
}

#[test]
fn effective_shows_every_option_after_defaults() {
    let checked = check(MINIMAL_VALIDATOR, no_env()).unwrap();
    let eff = effective(&checked.config);
    assert_eq!(eff["node_type"], "validator");
    assert_eq!(eff["network"], "mainnet");
    assert_eq!(eff["index.enabled"], "false");
    assert_eq!(eff["iroh.serve"], "private");
    assert_eq!(eff["snapshots.enabled"], "false");
    assert_eq!(eff.len(), 8);
}

#[test]
fn names_on_screen_match_the_file() {
    for (n, s) in [
        (Network::Mainnet, "mainnet"),
        (Network::Stokenet, "stokenet"),
        (Network::Localnet, "localnet"),
    ] {
        assert_eq!(n.as_str(), s);
    }
    assert_eq!(NodeType::Full.as_str(), "full");
    for (m, s) in [
        (ServeMode::Off, "off"),
        (ServeMode::Private, "private"),
        (ServeMode::Public, "public"),
    ] {
        assert_eq!(m.as_str(), s);
    }
}

#[test]
fn warning_codes_are_unique() {
    let all = Warning::ALL;
    let mut codes: Vec<&str> = all.iter().map(|w| w.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), all.len());
}
