use radixd_i18n::Lang;

use super::*;
use crate::tests::{FakeHost, catalog};

const TOML: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";
const VERSION_URL: &str = "http://127.0.0.1:3334/system/version";
const CURL: &str = "curl --proto =https --tlsv1.2 -fsSL --max-time 20 \
                    https://api.github.com/repos/radixdlt/babylon-node/releases/latest";

fn host(installed: Option<&str>, latest: Option<&str>) -> FakeHost {
    let h = FakeHost::new();
    h.files
        .borrow_mut()
        .insert("/r.toml".into(), Ok(TOML.into()));
    if let Some(v) = installed {
        h.http
            .borrow_mut()
            .insert(VERSION_URL.into(), format!(r#"{{"version":"{v}"}}"#));
    }
    if let Some(tag) = latest {
        h.commands.borrow_mut().insert(
            CURL.into(),
            format!(r#"{{"tag_name":"{tag}","published_at":"2026-09-10T03:59:09Z"}}"#),
        );
    }
    h
}

fn check(h: &FakeHost) -> Outcome {
    update_check("/r.toml", Vec::new(), &catalog(Lang::En), h)
}

#[test]
fn versions_compare_by_their_numbers() {
    assert_eq!(version_numbers("v1.4.0.0"), Some(vec![1, 4, 0, 0]));
    assert_eq!(
        version_numbers("v1.4.0.0-radixd-f1"),
        Some(vec![1, 4, 0, 0])
    );
    assert_eq!(version_numbers("1.4"), None);
    assert_eq!(version_numbers("vx.1"), None);
    assert!(version_numbers("v1.10.0.0") > version_numbers("v1.9.9.9"));
    assert_eq!(
        version_url("http://h:1/system/health"),
        "http://h:1/system/version"
    );
    assert_eq!(version_url("http://h:1/"), "http://h:1/system/version");
}

#[test]
fn an_up_to_date_node_exits_0() {
    let out = check(&host(Some("v1.4.0.0"), Some("v1.4.0.0")));
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "Installed: v1.4.0.0\nLatest official release: v1.4.0.0 (2026-09-10).\nUp to date.\n"
    );
}

#[test]
fn a_newer_release_is_offered_when_its_checksums_are_known() {
    let out = check(&host(Some("v1.3.0.5"), Some("v1.4.0.0")));
    assert_eq!(out.code, exit::WARNING);
    assert!(
        out.stdout
            .ends_with("sudo radix-cli update apply v1.4.0.0\n")
    );
    let out = check(&host(Some("v1.4.0.0"), Some("v1.5.0.0")));
    assert_eq!(out.code, exit::WARNING);
    assert!(out.stdout.contains("update radix-cli first"));
    let out = check(&host(Some("v1.3.0.5-radixd-f1"), Some("v1.4.0.0")));
    assert!(out.stdout.contains("radixd fork"));
}

#[test]
fn without_an_answer_it_cannot_tell() {
    let out = check(&host(Some("v1.4.0.0"), None));
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("Could not ask GitHub"));
    let out = check(&host(None, Some("v1.4.0.0")));
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains(VERSION_URL));
    let bad = host(Some("v1.4.0.0"), None);
    bad.commands
        .borrow_mut()
        .insert(CURL.into(), r#"{"tag_name":"latest"}"#.into());
    assert_eq!(check(&bad).code, exit::CRITICAL);
    let no_config = FakeHost::new();
    assert_eq!(check(&no_config).code, exit::CRITICAL);
}

#[test]
fn the_command_line_reaches_update_check() {
    let h = host(Some("v1.4.0.0"), Some("v1.4.0.0"));
    let argv = ["radix-cli", "update", "check", "/r.toml"]
        .iter()
        .map(std::ffi::OsString::from)
        .collect();
    assert_eq!(
        crate::run(argv, Vec::new(), &catalog(Lang::En), &h).code,
        exit::OK
    );
}
