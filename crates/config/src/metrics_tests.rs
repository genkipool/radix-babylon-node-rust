use crate::tests::{MINIMAL_FULL, err, ok};
use crate::{
    ConfigError, DEFAULT_INDEX_API_BIND, DEFAULT_INDEX_DIR, DEFAULT_METRICS_BIND,
    MAX_INDEX_API_READ_THREADS, Origin, check, default_index_api_read_threads,
};

/// `section.key` takes no address another machine reaches, nor a name or a bare port, whether it
/// comes from the file or from the environment.
fn refuses_other_machines(section: &str, key: &str, port: u16) {
    let bad = |origin| ConfigError::BadValue {
        key: Some(format!("{section}.{key}")),
        origin: Some(origin),
    };
    for host in ["0.0.0.0:", "192.0.2.10:", "localhost:", ""] {
        let file = format!("{MINIMAL_FULL}[{section}]\n{key} = \"{host}{port}\"\n");
        assert_eq!(err(&file), bad(Origin::File), "{host}{port}");
    }
    let variable = format!("RADIXD_{section}__{key}").to_uppercase();
    let from_env = check(MINIMAL_FULL, [(variable.as_str(), "0.0.0.0:1")]).unwrap_err();
    assert_eq!(from_env, bad(Origin::Env));
}

#[test]
fn metrics_listen_on_this_machine_only() {
    let c = ok(MINIMAL_FULL).config;
    assert!(c.metrics_enabled());
    assert_eq!(c.metrics_bind(), DEFAULT_METRICS_BIND);
    for bind in ["[::1]:9000", "127.0.0.2:3338"] {
        let file = format!("{MINIMAL_FULL}[metrics]\nbind = \"{bind}\"\n");
        assert_eq!(ok(&file).config.metrics_bind(), bind);
    }
    refuses_other_machines("metrics", "bind", 3338);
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
    refuses_other_machines("index", "api_bind", 5208);
}

#[test]
fn the_index_api_and_metrics_answer_extra_host_names_only_when_they_are_names() {
    let c = ok(MINIMAL_FULL).config;
    assert_eq!(c.index_api_hosts(), [] as [String; 0]);
    assert_eq!(c.metrics_hosts(), [] as [String; 0]);
    let names = "[\"radix.lan\", \"198.51.100.5\", \"::1\", \"*\"]";
    let want = ["radix.lan", "198.51.100.5", "::1", "*"];
    let file = format!("{MINIMAL_FULL}[index]\napi_hosts = {names}\n");
    assert_eq!(ok(&file).config.index_api_hosts(), want);
    let file = format!("{MINIMAL_FULL}[metrics]\nhosts = {names}\n");
    assert_eq!(ok(&file).config.metrics_hosts(), want);
    for (section, field, key, env) in [
        (
            "index",
            "api_hosts",
            "index.api_hosts",
            "RADIXD_INDEX__API_HOSTS",
        ),
        ("metrics", "hosts", "metrics.hosts", "RADIXD_METRICS__HOSTS"),
    ] {
        for bad in ["", "radix.lan:80", "http://radix.lan", "a b", "radix.lan/x"] {
            let file = format!("{MINIMAL_FULL}[{section}]\n{field} = [\"{bad}\"]\n");
            assert_eq!(
                err(&file),
                ConfigError::BadValue {
                    key: Some(key.into()),
                    origin: Some(Origin::File)
                },
                "{key} {bad}"
            );
        }
        let from_env = check(MINIMAL_FULL, [(env, "[\"a b\"]")]).unwrap_err();
        assert_eq!(
            from_env,
            ConfigError::BadValue {
                key: Some(key.into()),
                origin: Some(Origin::Env)
            }
        );
    }
}

#[test]
fn the_index_api_reads_on_a_bounded_number_of_threads() {
    let c = ok(MINIMAL_FULL).config;
    let half = std::thread::available_parallelism().unwrap().get() / 2;
    let default = u16::try_from(half.max(1)).unwrap();
    assert_eq!(default_index_api_read_threads(), default);
    assert_eq!(c.index_api_read_threads(), default);
    assert_eq!(c.resolved().index.api_read_threads, Some(default));
    for n in [1, 4, MAX_INDEX_API_READ_THREADS] {
        let file = format!("{MINIMAL_FULL}[index]\napi_read_threads = {n}\n");
        assert_eq!(ok(&file).config.index_api_read_threads(), n);
    }
    for n in [0, u32::from(MAX_INDEX_API_READ_THREADS) + 1] {
        let file = format!("{MINIMAL_FULL}[index]\napi_read_threads = {n}\n");
        assert_eq!(
            err(&file),
            ConfigError::BadValue {
                key: Some("index.api_read_threads".into()),
                origin: Some(Origin::File)
            },
            "{n}"
        );
    }
    let from_env = check(MINIMAL_FULL, [("RADIXD_INDEX__API_READ_THREADS", "0")]).unwrap_err();
    assert_eq!(
        from_env,
        ConfigError::BadValue {
            key: Some("index.api_read_threads".into()),
            origin: Some(Origin::Env)
        }
    );
}
