//! Each accessor returns the file's value when it is set and its default otherwise.

use crate::tests::{MINIMAL_FULL, ok};
use crate::{
    ConfigError, DEFAULT_ADMIN_SOCKET, DEFAULT_AUDIT_LOG, DEFAULT_HEALTH_URL,
    DEFAULT_STOP_GRACE_SECONDS, set_key,
};

#[test]
fn defaults_apply_when_a_setting_is_absent() {
    let c = ok(MINIMAL_FULL).config;
    assert_eq!(c.health_url(), DEFAULT_HEALTH_URL);
    assert_eq!(c.admin_socket(), DEFAULT_ADMIN_SOCKET);
    assert_eq!(c.audit_log(), DEFAULT_AUDIT_LOG);
    assert_eq!(c.stop_grace_seconds(), DEFAULT_STOP_GRACE_SECONDS);
    assert!(c.metrics_enabled());
}

#[test]
fn the_file_wins_over_each_default() {
    let file = format!(
        "{MINIMAL_FULL}[java]\nhealth_url = \"http://127.0.0.1:9/system/health\"\n\
         stop_grace_seconds = 7\n[admin]\nsocket = \"/run/x.sock\"\naudit_log = \"/var/a.jsonl\"\n\
         [metrics]\nenabled = false\n"
    );
    let c = ok(&file).config;
    assert_eq!(c.health_url(), "http://127.0.0.1:9/system/health");
    assert_eq!(c.admin_socket(), "/run/x.sock");
    assert_eq!(c.audit_log(), "/var/a.jsonl");
    assert_eq!(c.stop_grace_seconds(), 7);
    assert!(!c.metrics_enabled());
}

#[test]
fn set_key_refuses_an_unknown_key_before_touching_the_text() {
    // Not TOML at all: only the key check can answer first.
    assert_eq!(
        set_key("[[[", "nope.key", "1", &[]).unwrap_err(),
        ConfigError::UnknownKey {
            key: "nope.key".into()
        }
    );
}

#[test]
fn an_empty_java_path_reads_as_unset() {
    let empty = format!(
        "{MINIMAL_FULL}[java]\nconfig_file = \"\"\nenvironment_file = \"\"\ndist_dir = \"\"\n\
         working_dir = \"\"\nclass_data_archive = \"\"\nkeystore_password_credential = \"\"\n"
    );
    let java = ok(&empty).config.java;
    let paths = [
        java.config_file(),
        java.environment_file(),
        java.dist_dir(),
        java.working_dir(),
        java.class_data_archive(),
        java.keystore_password_credential(),
    ];
    assert_eq!(paths, [None; 6]);
    let set = empty.replace("= \"\"", "= \"/p\"");
    let java = ok(&set).config.java;
    let paths = [
        java.config_file(),
        java.environment_file(),
        java.dist_dir(),
        java.working_dir(),
        java.class_data_archive(),
        java.keystore_password_credential(),
    ];
    assert_eq!(paths, [Some("/p"); 6]);
}
