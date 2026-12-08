//! `import` on a machine with a full node and a validator unit, run one at a time.

use super::*;

const FULL_UNIT: &str = "[Service]\nUser=radixdlt\nWorkingDirectory=/srv/full\n\
    EnvironmentFile=/srv/full/env\nExecStart=/opt/node/bin/core\n";
const VALIDATOR_UNIT: &str = "[Service]\nUser=radixdlt\nWorkingDirectory=/srv/val\n\
    EnvironmentFile=/srv/val/env\nExecStart=/opt/node/bin/core\n";
const FULL_CONFIG: &str = "network.id=1\ndb.location=/srv/ledger\n";
const MAINNET_VALIDATOR_CONFIG: &str =
    "network.id=1\nconsensus.validator_address=validator_rdx1x\ndb.location=/srv/ledger\n";
const FIRST: &str = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\n";

/// The two old units, and radixd already running the full node.
fn pair() -> FakeHost {
    host(&[
        (
            "/etc/systemd/system/radixdlt_babylon_fullnode.service",
            FULL_UNIT,
        ),
        (
            "/etc/systemd/system/radixdlt_babylon_validator.service",
            VALIDATOR_UNIT,
        ),
        ("/srv/full/default.config", FULL_CONFIG),
        ("/srv/val/default.config", MAINNET_VALIDATOR_CONFIG),
        (DEFAULT_CONFIG, FIRST),
    ])
}

#[test]
fn the_validator_is_found_and_imported_beside_the_full_node() {
    let out = crate::run(argv(&["b", "import"]), vec![], &catalog(Lang::En), &pair());
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(out.stdout.contains("node_type = \"validator\""));
    assert!(
        out.stdout
            .contains("config_file = \"/srv/val/default.config\"")
    );
    for step in [
        "Save it as /etc/radixd/validator.toml",
        "sudo radixd systemd unit --user=radixdlt /etc/radixd/validator.toml | sudo tee /etc/systemd/system/radixd-validator.service",
        "sudo systemctl disable --now radixdlt_babylon_validator.service",
        "radix-cli systemd start --type=validator",
    ] {
        assert!(out.stdout.contains(step), "missing {step}:\n{}", out.stdout);
    }
    // Never "enable": the second node does not start at boot.
    assert!(!out.stdout.contains("enable --now radixd"));
}

#[test]
fn a_second_node_of_the_same_type_or_network_is_refused() {
    let h = pair();
    let same = crate::run(
        argv(&[
            "b",
            "import",
            "--unit=/etc/systemd/system/radixdlt_babylon_fullnode.service",
        ]),
        vec![],
        &catalog(Lang::En),
        &h,
    );
    assert_eq!(same.code, exit::CRITICAL);
    assert!(same.stderr.contains("already runs a node of this type"));

    let only_full = host(&[
        (
            "/etc/systemd/system/radixdlt_babylon_fullnode.service",
            FULL_UNIT,
        ),
        ("/srv/full/default.config", FULL_CONFIG),
        (DEFAULT_CONFIG, FIRST),
    ]);
    let out = crate::run(
        argv(&["b", "import"]),
        vec![],
        &catalog(Lang::En),
        &only_full,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("--unit=FILE"), "{}", out.stderr);

    let stokenet = host(&[
        ("/etc/systemd/system/radixdlt-node.service", NODECLI_UNIT),
        ("/etc/radixdlt/node/default.config", VALIDATOR_CONFIG),
        (DEFAULT_CONFIG, FIRST),
    ]);
    let out = crate::run(
        argv(&[
            "b",
            "import",
            "--unit=/etc/systemd/system/radixdlt-node.service",
        ]),
        vec![],
        &catalog(Lang::En),
        &stokenet,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("another network"), "{}", out.stderr);
}

#[test]
fn a_second_nodes_unit_conflicts_with_the_first_and_a_first_nodes_does_not() {
    let h = host(&[
        (
            "/etc/radixd/validator.toml",
            "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"validator\"\n\n\
             [java]\nconfig_file = \"/srv/val/default.config\"\nworking_dir = \"/srv/val\"\n",
        ),
        ("/srv/val/default.config", MAINNET_VALIDATOR_CONFIG),
        (
            DEFAULT_CONFIG,
            "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\n\n\
             [java]\nconfig_file = \"/srv/full/default.config\"\n",
        ),
        ("/srv/full/default.config", FULL_CONFIG),
    ]);
    let unit = |path: &str| {
        crate::run(
            argv(&["b", "systemd", "unit", "--user=radixdlt", path]),
            vec![],
            &catalog(Lang::En),
            &h,
        )
    };
    let second = unit("/etc/radixd/validator.toml");
    assert_eq!(second.code, exit::OK, "{}", second.stderr);
    assert!(
        second
            .stdout
            .contains("\nConflicts=radixd.service\nAfter=radixd.service\n")
    );
    let first = unit(DEFAULT_CONFIG);
    assert!(!first.stdout.contains("Conflicts="));
}
