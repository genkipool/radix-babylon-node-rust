use crate::tests::{MINIMAL_FULL, err, ok};
use crate::{ConfigError, DEFAULT_METRICS_BIND, Origin, check};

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
