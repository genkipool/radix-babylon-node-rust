use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, argv, catalog};

const KEY: &str = "02c6e8eb4f9b3b2e9b8a5a3f7b2c6d4e8f0a1b2c3d4e5f60718293a4b5c6d7e8f9";

fn host_with(body: Option<&str>) -> FakeHost {
    let h = FakeHost::new();
    h.files.borrow_mut().insert(
        "/r.toml".into(),
        Ok(
            "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"validator\"\n[java]\n\
            health_url = \"http://192.0.2.7:3336/system/health\"\n"
                .into(),
        ),
    );
    if let Some(b) = body {
        h.http
            .borrow_mut()
            .insert("http://192.0.2.7:3336/system/identity".into(), b.into());
    }
    h
}

#[test]
fn the_identity_route_sits_next_to_the_health_route() {
    assert_eq!(
        identity_url("http://127.0.0.1:3334/system/health"),
        "http://127.0.0.1:3334/system/identity"
    );
    assert_eq!(identity_url("http://h:1/"), "http://h:1/system/identity");
}

#[test]
fn key_info_prints_the_key_the_address_and_where_to_register() {
    let body = format!(
        r#"{{"public_key_hex":"{}","node_address":"node_tdx_2_1x"}}"#,
        KEY.to_uppercase()
    );
    let h = host_with(Some(&body));
    for (lang, page) in [
        (
            Lang::En,
            "https://radix-community.genkipool.com/en/console/validator-create",
        ),
        (
            Lang::Es,
            "https://radix-community.genkipool.com/es/console/validator-create",
        ),
    ] {
        let out = crate::run(
            argv(&["b", "key", "info", "/r.toml"]),
            vec![],
            &catalog(lang),
            &h,
        );
        assert_eq!(out.code, exit::OK, "{}", out.stderr);
        assert!(out.stdout.contains(KEY), "lowercase key: {}", out.stdout);
        assert!(out.stdout.contains("node_tdx_2_1x"));
        assert!(
            out.stdout.contains(&format!("{page}?publicKey={KEY}")),
            "{}",
            out.stdout
        );
        assert!(out.stdout.contains("stokenet"));
    }
}

#[test]
fn a_node_that_does_not_answer_or_answers_nonsense_is_reported() {
    let c = catalog(Lang::Es);
    for body in [
        None,
        Some("not json"),
        Some(r#"{"public_key_hex":"abc","node_address":"n"}"#),
        Some(r#"{"node_address":"n"}"#),
    ] {
        let out = crate::run(
            argv(&["b", "key", "info", "/r.toml"]),
            vec![],
            &c,
            &host_with(body),
        );
        assert_eq!(out.code, exit::CRITICAL);
        assert!(
            out.stderr.contains("http://192.0.2.7:3336/system/identity"),
            "{}",
            out.stderr
        );
    }
    // The configuration itself is missing.
    let out = crate::run(
        argv(&["b", "key", "info", "/none.toml"]),
        vec![],
        &c,
        &FakeHost::new(),
    );
    assert_eq!(out.code, exit::CRITICAL);
}
