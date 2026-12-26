use std::net::IpAddr;

use crate::tests::{MINIMAL_FULL, err, ok};
use crate::{ConfigError, DEFAULT_PUBLIC_BIND, Origin, Warning};

fn public(lines: &str) -> String {
    format!("{MINIMAL_FULL}[public]\n{lines}\n")
}

#[test]
fn the_public_api_listens_everywhere_with_limits_that_follow_the_read_threads() {
    for (threads, work) in [(1, 125), (4, 500), (512, 64_000)] {
        let file = format!("{MINIMAL_FULL}[index]\napi_read_threads = {threads}\n");
        let c = ok(&file).config;
        assert_eq!(c.public_bind(), DEFAULT_PUBLIC_BIND);
        assert!(!c.public_http && c.public_limits());
        assert_eq!(c.public_client_work_ms(), work, "{threads}");
        assert_eq!(c.public_client_saved_ms(), work * 10, "{threads}");
        assert_eq!(c.trusted_proxies(), []);
        let written = c.resolved().public;
        assert_eq!(written.client_work_ms, Some(work));
        assert_eq!(written.client_saved_ms, Some(work * 10));
        assert_eq!(written.bind.as_deref(), Some(DEFAULT_PUBLIC_BIND));
        assert_eq!(written.limits, Some(true));
    }
}

#[test]
fn every_public_setting_is_the_operator_s() {
    let c = ok(&public(
        "bind = \"192.0.2.1:80\"\nlimits = false\nclient_work_ms = 7\nclient_saved_ms = 9",
    ))
    .config;
    assert_eq!(
        (c.public_bind(), c.public_limits()),
        ("192.0.2.1:80", false)
    );
    assert_eq!(
        (c.public_client_work_ms(), c.public_client_saved_ms()),
        (7, 9)
    );
    // What a client saves follows its share when only the share is set.
    let c = ok(&public("client_work_ms = 7")).config;
    assert_eq!(c.public_client_saved_ms(), 70);
}

#[test]
fn proxies_are_addresses_or_networks() {
    let c = ok(&public(
        "trusted_proxies = [\"192.0.2.1\", \"192.0.2.0/24\", \"2001:db8::/32\", \"::1\", \"0.0.0.0/0\"]",
    ))
    .config;
    let named = |a: &str, bits| (a.parse::<IpAddr>().unwrap(), bits);
    assert_eq!(
        c.trusted_proxies(),
        [
            named("192.0.2.1", 32),
            named("192.0.2.0", 24),
            named("2001:db8::", 32),
            named("::1", 128),
            named("0.0.0.0", 0),
        ]
    );
}

#[test]
fn a_public_setting_that_cannot_be_used_is_refused_by_its_name() {
    for (key, value) in [
        ("bind", "\"5209\""),
        ("bind", "\"localhost:5209\""),
        ("client_work_ms", "0"),
        ("client_saved_ms", "0"),
        ("trusted_proxies", "[\"\"]"),
        ("trusted_proxies", "[\"proxy.lan\"]"),
        ("trusted_proxies", "[\"192.0.2.0/33\"]"),
        ("trusted_proxies", "[\"::1\", \"::/129\"]"),
        ("trusted_proxies", "[\"192.0.2.0/\"]"),
        ("trusted_proxies", "[\"192.0.2.0/24/24\"]"),
        ("certificate", "\"cert.pem\"\nprivate_key = \"/key.pem\""),
        ("private_key", "\"key.pem\"\ncertificate = \"/cert.pem\""),
    ] {
        assert_eq!(
            err(&public(&format!("{key} = {value}"))),
            ConfigError::BadValue {
                key: Some(format!("public.{key}")),
                origin: Some(Origin::File)
            },
            "{key} = {value}"
        );
    }
}

#[test]
fn a_certificate_and_its_key_go_together() {
    let both = public("certificate = \"/cert.pem\"\nprivate_key = \"/key.pem\"");
    let files = Some(("/cert.pem", "/key.pem"));
    assert_eq!(ok(&both).config.public_certificate(), files);
    assert_eq!(ok(&public("")).config.public_certificate(), None);
    for (given, missing) in [
        ("certificate", "private_key"),
        ("private_key", "certificate"),
    ] {
        let ConfigError::BadValue { key, .. } = err(&public(&format!("{given} = \"/file.pem\"")))
        else {
            panic!("{given}");
        };
        assert_eq!(key, Some(format!("public.{missing}")));
    }
}

#[test]
fn an_api_open_in_clear_warns_unless_something_else_encrypts_it() {
    let warns = |http: bool, lines: &str| {
        let file = format!("{MINIMAL_FULL}public_http = {http}\n[public]\n{lines}\n");
        ok(&file).warnings.contains(&Warning::HttpInClear)
    };
    assert!(warns(true, ""));
    assert!(warns(true, "bind = \"192.0.2.1:80\""));
    for lines in [
        "certificate = \"/cert.pem\"\nprivate_key = \"/key.pem\"",
        "trusted_proxies = [\"192.0.2.1\"]",
        "bind = \"127.0.0.1:5209\"",
    ] {
        assert!(!warns(true, lines), "{lines}");
    }
    assert!(!warns(false, ""));
}
