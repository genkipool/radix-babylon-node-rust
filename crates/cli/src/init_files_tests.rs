use super::*;

fn spec(network: Network, node_type: NodeType) -> InitSpec {
    InitSpec {
        network,
        node_type,
        dir: "/srv/radixd/".to_owned(),
        dist: "/opt/node".to_owned(),
        host_ip: None,
        indexes: true,
        shared: None,
        official: false,
    }
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

#[test]
fn only_the_public_networks_ship_seeds_and_a_genesis_is_given_only_for_stokenet() {
    let none: Vec<&str> = Vec::new();
    assert_ne!(seeds(Network::Mainnet), none);
    assert_ne!(seeds(Network::Stokenet), none);
    assert_eq!(seeds(Network::Localnet), none);
    assert_eq!(genesis(Network::Mainnet), None);
    assert_eq!(genesis(Network::Localnet), None);
}

#[test]
fn a_full_stokenet_node_keeps_apis_on_loopback_and_its_indexes() {
    let text = node_config(&spec(Network::Stokenet, NodeType::Full));
    assert_eq!(value(&text, "network.id"), Some("2"));
    let seeds = value(&text, "network.p2p.seed_nodes").unwrap();
    assert_eq!(seeds.split(',').count(), 3);
    assert!(
        seeds
            .split(',')
            .all(|s| s.starts_with("radix://node_tdx_2_1"))
    );
    assert!(value(&text, "network.genesis_data").is_some());
    assert_eq!(value(&text, "network.host_ip"), None);
    for api in ["core", "system", "prometheus"] {
        assert_eq!(
            value(&text, &format!("api.{api}.bind_address")),
            Some("127.0.0.1")
        );
    }
    assert_eq!(value(&text, "db.location"), Some("/srv/radixd/ledger"));
    assert_eq!(
        value(&text, "node.key.path"),
        Some("/srv/radixd/work/keystore.ks")
    );
    assert_eq!(value(&text, "node.key.create_if_missing"), Some("true"));
    assert_eq!(value(&text, "db.account_change_index.enable"), Some("true"));
}

#[test]
fn a_mainnet_validator_keeps_the_indexes_and_the_built_in_genesis() {
    let mut s = spec(Network::Mainnet, NodeType::Validator);
    s.host_ip = Some("node.example.org".to_owned());
    let text = node_config(&s);
    assert_eq!(value(&text, "network.id"), Some("1"));
    assert!(
        value(&text, "network.p2p.seed_nodes")
            .unwrap()
            .split(',')
            .all(|s| s.starts_with("radix://node_rdx1"))
    );
    assert_eq!(value(&text, "network.genesis_data"), None);
    assert_eq!(value(&text, "network.host_ip"), Some("node.example.org"));
    // The same flags as a full node, so the two can share a ledger.
    for key in [
        "db.local_transaction_execution_index.enable",
        "db.account_change_index.enable",
    ] {
        assert_eq!(value(&text, key), Some("true"));
    }
    assert_eq!(s.service().config_path(), "/etc/radixd/radixd.toml");
    assert_eq!(s.service().unit_name(), "radixd");
}

#[test]
fn a_node_sharing_a_ledger_has_its_own_files_and_the_first_ones_flags() {
    let mut s = spec(Network::Mainnet, NodeType::Validator);
    s.shared = Some(SharedLedger {
        location: "/data/ledger".to_owned(),
        execution_index: true,
        account_index: false,
    });
    let text = node_config(&s);
    assert_eq!(value(&text, "db.location"), Some("/data/ledger"));
    assert_eq!(
        value(&text, "node.key.path"),
        Some("/srv/radixd/work/validator-keystore.ks")
    );
    assert_eq!(
        value(&text, "db.local_transaction_execution_index.enable"),
        Some("true")
    );
    assert_eq!(
        value(&text, "db.account_change_index.enable"),
        Some("false")
    );
    assert_eq!(s.service().config_path(), "/etc/radixd/validator.toml");
    assert_eq!(s.service().unit_name(), "radixd-validator");
    let toml = radixd_toml(&s, Some("/srv/radixd/validator-keystore-password.cred"));
    assert!(toml.contains("config_file = \"/srv/radixd/validator-node.config\""));
    assert!(toml.contains("environment_file = \"/srv/radixd/validator-environment\""));
}

#[test]
fn the_stokenet_genesis_is_the_pinned_one() {
    // SHA-256 of the base64 text; it decodes to the 669-byte genesis file whose SHA-256 is
    // 0006347310c9d155fe4d625f1317e86e43bd3a550d2be2b656a2968163f95108.
    use sha2::Digest as _;
    let text = genesis(Network::Stokenet).unwrap();
    let hex = sha2::Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
    assert_eq!(
        hex,
        "fd907b6b8e8383c353223e9692e428341dc66cbc0b434ffb646a23708f80058e"
    );
}

#[test]
fn the_environment_has_the_r1_and_r2_profiles_and_no_password() {
    let text = environment(&spec(Network::Stokenet, NodeType::Full));
    assert_eq!(value(&text, "MALLOC_ARENA_MAX"), Some("2"));
    for (name, mb) in [
        ("RADIXDLT_ROCKSDB_MAX_TOTAL_WAL_SIZE_MB", "1024"),
        ("RADIXDLT_ROCKSDB_BLOCK_CACHE_SIZE_MB", "512"),
        ("RADIXDLT_ROCKSDB_MAX_OPEN_FILES", "20000"),
    ] {
        assert_eq!(value(&text, name), Some(mb), "{name}");
    }
    // The file stays one the supervisor reads.
    assert!(radixd_supervisor::parse_env_file(&text).is_ok());
    let opts = value(&text, "JAVA_OPTS").unwrap();
    for flag in [
        "-Xmx2g",
        "-XX:MaxDirectMemorySize=512m",
        "-Djava.library.path=/opt/node ",
    ] {
        assert!(opts.contains(flag), "{flag}");
    }
    assert!(!text.contains("PASSWORD"));
}

#[test]
fn radixd_toml_is_valid_and_points_at_the_files() {
    let text = radixd_toml(
        &spec(Network::Stokenet, NodeType::Validator),
        Some("/srv/radixd/keystore-password.cred"),
    );
    let checked = radixd_config::check(&text, std::iter::empty::<(&str, &str)>()).unwrap();
    assert!(checked.warnings.is_empty(), "{:?}", checked.warnings);
    let config = checked.config;
    assert_eq!(
        config.java.config_file.as_deref(),
        Some("/srv/radixd/node.config")
    );
    assert_eq!(config.java.working_dir.as_deref(), Some("/srv/radixd/work"));
    assert_eq!(
        config.java.keystore_password_credential.as_deref(),
        Some("/srv/radixd/keystore-password.cred")
    );
}

#[test]
fn an_official_release_turns_a_full_nodes_index_off() {
    let enabled = |node_type, official| {
        let s = InitSpec {
            official,
            ..spec(Network::Stokenet, node_type)
        };
        let text = radixd_toml(&s, Some("/srv/radixd/keystore-password.cred"));
        let checked = radixd_config::check(&text, std::iter::empty::<(&str, &str)>()).unwrap();
        assert!(checked.warnings.is_empty(), "{:?}", checked.warnings);
        checked.config.index_enabled()
    };
    assert!(!enabled(NodeType::Full, true));
    assert!(enabled(NodeType::Full, false));
    assert!(!enabled(NodeType::Validator, true));
    assert!(!enabled(NodeType::Validator, false));
}
