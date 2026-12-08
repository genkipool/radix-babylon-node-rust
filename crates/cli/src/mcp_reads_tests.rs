use super::*;

#[test]
fn the_system_base_comes_from_the_health_url() {
    assert_eq!(
        system_base("http://127.0.0.1:3334/system/health"),
        "http://127.0.0.1:3334/system"
    );
    assert_eq!(system_base("http://x/other"), "http://x/other");
}

#[test]
fn sync_says_how_far_behind_and_the_health() {
    let v = sync_summary(
        Some(r#"{"sync_status":{"current_state_version":90,"target_state_version":100}}"#),
        Some(r#"{"status":"SYNCING"}"#),
    )
    .unwrap();
    assert_eq!(v["versions_behind"], 10);
    assert_eq!(v["health"], "SYNCING");
    // Ahead of the last target seen (it moves): never negative.
    let v = sync_summary(
        Some(r#"{"sync_status":{"current_state_version":101,"target_state_version":100}}"#),
        None,
    )
    .unwrap();
    assert_eq!(v["versions_behind"], 0);
    assert!(v["health"].is_null());
    for bad in [
        None,
        Some("nope"),
        Some("{}"),
        Some(r#"{"sync_status":{}}"#),
    ] {
        assert_eq!(sync_summary(bad, None), None, "{bad:?}");
    }
    let partial = r#"{"sync_status":{"current_state_version":1}}"#;
    assert_eq!(sync_summary(Some(partial), None), None);
}

#[test]
fn peers_are_counted_without_addresses_or_keys() {
    let body = r#"{"peers":[
        {"peer_id":"node_rdx1a","key_hex":"02aa","channels":[
            {"type":"OUT","ip":"192.0.2.7","application_version":{"version":"v1.4.0.0"}},
            {"type":"IN","ip":"192.0.2.7","application_version":{"version":"v1.4.0.0"}}]},
        {"peer_id":"node_rdx1b","channels":[{"type":"OUT","application_version":{"version":"v1.3.0.5"}}]},
        {"peer_id":"node_rdx1c","channels":[{"type":"OTHER"}]},
        {"peer_id":"node_rdx1d"}]}"#;
    let v = peers_summary(Some(body)).unwrap();
    assert_eq!(v["peers"], 4);
    assert_eq!(v["inbound_channels"], 1);
    assert_eq!(v["outbound_channels"], 2);
    assert_eq!(v["versions"]["v1.4.0.0"], 1);
    assert_eq!(v["versions"]["v1.3.0.5"], 1);
    assert_eq!(v["versions"]["unknown"], 2);
    let text = v.to_string();
    for private in ["192.0.2.7", "node_rdx1a", "02aa"] {
        assert!(!text.contains(private), "{private} leaked: {text}");
    }
    for bad in [None, Some("nope"), Some("{}"), Some(r#"{"peers":1}"#)] {
        assert_eq!(peers_summary(bad), None, "{bad:?}");
    }
}

#[test]
fn metrics_are_filtered_by_prefix_and_capped() {
    let text = "# HELP rn_x help\n# TYPE rn_x counter\nrn_x 3\nrn_y{a=\"b\"} 1.5\njvm_z 9\n\nrn_bad notanumber\nrn_alone\n";
    let v = metrics_summary(text, "rn_");
    assert_eq!(v["samples"]["rn_x"], 3.0);
    assert_eq!(v["samples"]["rn_y{a=\"b\"}"], 1.5);
    assert!(v["samples"].get("jvm_z").is_none());
    assert_eq!(v["samples"].as_object().unwrap().len(), 2);
    assert_eq!(v["truncated"], false);
    let many = (0..MAX_SAMPLES + 5)
        .map(|i| format!("m_{i} {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let v = metrics_summary(&many, "");
    assert_eq!(v["samples"].as_object().unwrap().len(), MAX_SAMPLES);
    assert_eq!(v["truncated"], true);
}
