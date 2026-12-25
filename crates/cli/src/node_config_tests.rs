use super::*;

#[test]
fn the_values_radixd_needs_are_read_as_java_reads_them() {
    let c = read_properties(
        "# comment\n! also a comment\nnetwork.id=2\n\
         consensus.validator_address = validator_tdx_2_1abc\n\
         db.location: /srv/data\napi.system.bind_address=192.0.2.44\n\
         api.system.port=3336\nnetwork.id=1\nnetwork.p2p.listen_port=30001\nno separator\nunrelated=x\n",
    );
    assert_eq!(
        c,
        NodeConfig {
            network_id: Some(1),
            validator: true,
            db_location: Some("/srv/data".into()),
            api_binds: vec![("system".into(), "192.0.2.44".into())],
            api_ports: vec![("system".into(), 3336)],
            p2p_port: Some(30001),
        }
    );
    assert_eq!(c.network(), Some(radixd_config::Network::Mainnet));
    assert_eq!(
        c.system_health_url(),
        "http://192.0.2.44:3336/system/health"
    );
}

#[test]
fn empty_values_count_as_unset() {
    let c =
        read_properties("consensus.validator_address=\ndb.location=\napi.system.bind_address=\n");
    assert_eq!(c, NodeConfig::default());
    assert_eq!(c.network(), None);
}

#[test]
fn health_goes_to_loopback_when_the_api_listens_everywhere() {
    let url = |bind: Option<&str>, port: Option<u16>| {
        NodeConfig {
            api_binds: bind
                .map(|b| ("system".into(), b.into()))
                .into_iter()
                .collect(),
            api_ports: port.map(|p| ("system".into(), p)).into_iter().collect(),
            ..NodeConfig::default()
        }
        .system_health_url()
    };
    assert_eq!(url(None, None), "http://127.0.0.1:3334/system/health");
    assert_eq!(
        url(Some("0.0.0.0"), Some(9)),
        "http://127.0.0.1:9/system/health"
    );
    assert_eq!(
        url(Some("localhost"), None),
        "http://127.0.0.1:3334/system/health"
    );
    assert_eq!(url(Some("::"), None), "http://[::1]:3334/system/health");
    assert_eq!(url(Some("[::]"), None), "http://[::1]:3334/system/health");
    assert_eq!(
        url(Some("fd00::5"), None),
        "http://[fd00::5]:3334/system/health"
    );
    assert_eq!(
        url(Some("[fd00::5]"), None),
        "http://[fd00::5]:3334/system/health"
    );
}

#[test]
fn network_ids_map_to_radixd_names() {
    let net = |id| {
        NodeConfig {
            network_id: Some(id),
            ..NodeConfig::default()
        }
        .network()
    };
    assert_eq!(net(1), Some(radixd_config::Network::Mainnet));
    assert_eq!(net(2), Some(radixd_config::Network::Stokenet));
    assert_eq!(net(240), Some(radixd_config::Network::Localnet));
    assert_eq!(net(3), None);
}

#[test]
fn every_api_bind_address_is_collected_and_a_later_one_wins() {
    let c = read_properties(
        "api.core.bind_address=0.0.0.0\napi.prometheus.bind_address=127.0.0.1\n\
         api.core.bind_address=192.0.2.1\napi.engine_state.bind_address=\napi.core.port=1\n",
    );
    assert_eq!(
        c.api_binds,
        vec![
            ("prometheus".to_owned(), "127.0.0.1".to_owned()),
            ("core".to_owned(), "192.0.2.1".to_owned()),
        ]
    );
}

#[test]
fn the_metrics_url_follows_the_prometheus_api() {
    assert_eq!(
        read_properties("").metrics_url(),
        "http://127.0.0.1:3335/prometheus/metrics"
    );
    assert_eq!(
        read_properties("api.prometheus.port=9100\n").metrics_url(),
        "http://127.0.0.1:9100/prometheus/metrics"
    );
    let c = read_properties("api.prometheus.bind_address=192.0.2.4\napi.prometheus.port=3337\n");
    assert_eq!(c.metrics_url(), "http://192.0.2.4:3337/prometheus/metrics");
    for (bind, host) in [
        ("::", "[::1]"),
        ("2001:db8::1", "[2001:db8::1]"),
        ("0.0.0.0", "127.0.0.1"),
    ] {
        let c = read_properties(&format!("api.prometheus.bind_address={bind}\n"));
        assert!(
            c.metrics_url().starts_with(&format!("http://{host}:3335")),
            "{bind}"
        );
    }
}

#[test]
fn the_index_follows_the_core_and_system_apis() {
    let c = read_properties("");
    assert_eq!(
        (c.core_api(), c.system_api()),
        (
            "http://127.0.0.1:3333".into(),
            "http://127.0.0.1:3334".into()
        )
    );
    let c = read_properties(
        "api.core.bind_address=::\napi.core.port=4333\napi.system.bind_address=192.0.2.4\n\
         api.system.port=4334\n",
    );
    assert_eq!(
        (c.core_api(), c.system_api()),
        ("http://[::1]:4333".into(), "http://192.0.2.4:4334".into())
    );
}

#[test]
fn an_api_listens_where_its_last_valid_setting_says() {
    let c = read_properties(
        "# api.core.port=1\n! api.system.port=2\napi.core.port = 4000\n\napi.core.port: 4001\n\
         api.system.port=4002\napi.system.port=not-a-port\napi.prometheus.bind_address=\n\
         api.engine_state.bind_address : 192.0.2.9\napi.other.port=5\n",
    );
    let at = |api| c.listen(api).map(|l| (l.host, l.port));
    assert_eq!(at("core"), Some(("127.0.0.1".into(), 4001)));
    assert_eq!(at("system"), Some(("127.0.0.1".into(), 3334)));
    assert_eq!(at("prometheus"), Some(("127.0.0.1".into(), 3335)));
    assert_eq!(at("engine_state"), Some(("192.0.2.9".into(), 3336)));
    assert_eq!(at("other"), None);
}

#[test]
fn setting_a_property_keeps_every_other_line() {
    let text = "# keep\na.b = 1\nc=3\na.b: 2";
    assert_eq!(
        set_property(text, "a.b", "9"),
        "# keep\na.b=9\nc=3\na.b=9\n"
    );
    assert_eq!(set_property("c=3\n", "a.b", "9"), "c=3\na.b=9\n");
    assert_eq!(set_property("", "a.b", "9"), "a.b=9\n");
}
