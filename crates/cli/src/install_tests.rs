use radixd_config::NodeType;

use super::*;

#[test]
fn each_node_has_its_own_configuration_and_unit() {
    let second = |t| Service::Second(t);
    for (service, config, unit, kind) in [
        (Service::First, "/etc/radixd/radixd.toml", "radixd", None),
        (
            second(NodeType::Full),
            "/etc/radixd/full.toml",
            "radixd-full",
            Some("full"),
        ),
        (
            second(NodeType::Validator),
            "/etc/radixd/validator.toml",
            "radixd-validator",
            Some("validator"),
        ),
    ] {
        assert_eq!(service.config_path(), config);
        assert_eq!(Service::of(config), Some(service));
        assert_eq!(service.unit_name(), unit);
        assert_eq!(
            service.unit_path(),
            format!("/etc/systemd/system/{unit}.service")
        );
        assert_eq!(service.kind(), kind);
    }
    assert_eq!(
        Service::First.unit_path(),
        format!("/etc/systemd/system/{FIRST_UNIT}")
    );
    for other in [
        "/etc/radixd/archive.toml",
        "/etc/radixd/full.toml.bak",
        "",
        "radixd.toml",
    ] {
        assert_eq!(Service::of(other), None, "{other}");
    }
}

#[test]
fn the_state_folder_holds_the_class_data_archive() {
    assert!(in_state_dir(CLASS_DATA_ARCHIVE));
    assert!(in_state_dir("/var/lib/radixd/x"));
    assert!(!in_state_dir("/var/lib/radixd"));
    assert!(!in_state_dir("/var/lib/radixdx/classes.jsa"));
    assert!(!in_state_dir("/srv/classes.jsa"));
}

/// Whatever else systemd says is up: starting a node that runs already stops nothing.
#[test]
fn a_node_that_is_up_has_no_other_in_its_way() {
    let mut h = crate::tests::FakeHost::new();
    h.commands_succeed = true;
    for service in Service::ALL {
        assert_eq!(service.other_running(&h), None);
    }
}
