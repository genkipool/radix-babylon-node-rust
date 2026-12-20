//! `set_key`: one value changed in place, comments kept, and the variable that hides it named.

use super::*;
use crate::tests::MINIMAL_FULL;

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
fn set_key_names_a_hiding_variable_spelled_in_any_case() {
    // The environment applies `RADIXD_Iroh__Serve` (names are read case-insensitively), so
    // the change it hides must be reported, under the variable's own spelling.
    let env = [("RADIXD_Iroh__Serve", "private")];
    let e = set_key(COMMENTED, "iroh.serve", "public", &env).unwrap();
    assert_eq!(e.checked.config.serve_mode(), ServeMode::Private);
    assert_eq!(e.hidden_by.as_deref(), Some("RADIXD_Iroh__Serve"));
}

#[test]
fn a_value_is_a_literal_only_when_the_whole_trimmed_text_is_one() {
    let grace = |raw| {
        let env = [("RADIXD_JAVA__STOP_GRACE_SECONDS", raw)];
        check(MINIMAL_FULL, env).map(|c| c.config.stop_grace_seconds())
    };
    assert_eq!(grace(" 45 "), Ok(45));
    // A second line or a comment makes it text, never 45 with its tail dropped.
    assert!(grace("45\nnetwork = \"mainnet\"").is_err());
    assert!(grace("45 # comment").is_err());
    let e = set_key(MINIMAL_FULL, "java.stop_grace_seconds", " 45 ", &[]).unwrap();
    assert_eq!(e.checked.config.stop_grace_seconds(), 45);
    assert!(set_key(MINIMAL_FULL, "java.stop_grace_seconds", "45\n# c", &[]).is_err());
    let e = set_key(MINIMAL_FULL, "network", "stokenet", &[]).unwrap();
    assert_eq!(e.checked.config.network, Network::Stokenet);
}
