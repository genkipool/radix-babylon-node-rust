use super::*;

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
