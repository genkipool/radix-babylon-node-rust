use crate::tests::{MINIMAL_FULL, err, ok};
use crate::{
    ConfigError, DEFAULT_INDEX_API_BIND, DEFAULT_INDEX_DIR, DEFAULT_METRICS_BIND, Origin, check,
};

#[test]
fn metrics_listen_on_this_machine_only() {
    let c = ok(MINIMAL_FULL).config;
    assert!(c.metrics_enabled());
    assert_eq!(c.metrics_bind(), DEFAULT_METRICS_BIND);
    for bind in ["[::1]:9000", "127.0.0.2:3338"] {
        let file = format!("{MINIMAL_FULL}[metrics]\nbind = \"{bind}\"\n");
        assert_eq!(ok(&file).config.metrics_bind(), bind);
    }
    for bind in ["0.0.0.0:3338", "192.0.2.10:3338", "localhost:3338", "3338"] {
        let file = format!("{MINIMAL_FULL}[metrics]\nbind = \"{bind}\"\n");
        assert_eq!(
            err(&file),
            ConfigError::BadValue {
                key: Some("metrics.bind".into()),
                origin: Some(Origin::File)
            },
            "{bind}"
        );
    }
    let from_env = check(MINIMAL_FULL, [("RADIXD_METRICS__BIND", "0.0.0.0:1")]).unwrap_err();
    assert_eq!(
        from_env,
        ConfigError::BadValue {
            key: Some("metrics.bind".into()),
            origin: Some(Origin::Env)
        }
    );
}

#[test]
fn the_index_api_listens_on_this_machine_only() {
    let c = ok(MINIMAL_FULL).config;
    assert_eq!(c.index_api_bind(), DEFAULT_INDEX_API_BIND);
    assert_eq!(c.index_dir(), DEFAULT_INDEX_DIR);
    let file = format!("{MINIMAL_FULL}[index]\ndir = \"/srv/idx\"\napi_bind = \"[::1]:8080\"\n");
    let c = ok(&file).config;
    assert_eq!(
        (c.index_dir(), c.index_api_bind()),
        ("/srv/idx", "[::1]:8080")
    );
    for bind in ["0.0.0.0:5208", "192.0.2.10:5208", "localhost:5208", "5208"] {
        let file = format!("{MINIMAL_FULL}[index]\napi_bind = \"{bind}\"\n");
        assert_eq!(
            err(&file),
            ConfigError::BadValue {
                key: Some("index.api_bind".into()),
                origin: Some(Origin::File)
            },
            "{bind}"
        );
    }
    let from_env = check(MINIMAL_FULL, [("RADIXD_INDEX__API_BIND", "0.0.0.0:1")]).unwrap_err();
    assert_eq!(
        from_env,
        ConfigError::BadValue {
            key: Some("index.api_bind".into()),
            origin: Some(Origin::Env)
        }
    );
}

#[test]
fn the_index_api_answers_extra_host_names_only_when_they_are_names() {
    assert_eq!(ok(MINIMAL_FULL).config.index_api_hosts(), [] as [String; 0]);
    let file = format!(
        "{MINIMAL_FULL}[index]\napi_hosts = [\"radix.lan\", \"198.51.100.5\", \"::1\", \"*\"]\n"
    );
    assert_eq!(
        ok(&file).config.index_api_hosts(),
        ["radix.lan", "198.51.100.5", "::1", "*"]
    );
    for bad in ["", "radix.lan:80", "http://radix.lan", "a b", "radix.lan/x"] {
        let file = format!("{MINIMAL_FULL}[index]\napi_hosts = [\"{bad}\"]\n");
        assert_eq!(
            err(&file),
            ConfigError::BadValue {
                key: Some("index.api_hosts".into()),
                origin: Some(Origin::File)
            },
            "{bad}"
        );
    }
    let from_env = check(MINIMAL_FULL, [("RADIXD_INDEX__API_HOSTS", "[\"a b\"]")]).unwrap_err();
    assert_eq!(
        from_env,
        ConfigError::BadValue {
            key: Some("index.api_hosts".into()),
            origin: Some(Origin::Env)
        }
    );
}
