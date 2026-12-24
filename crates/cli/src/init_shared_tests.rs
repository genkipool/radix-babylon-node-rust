use super::*;
use crate::exit;
use crate::host::ReadError;
use crate::init_cmd::init;
use crate::tests::FakeHost;
use radixd_i18n::{Catalog, Lang};

const NODE_CONFIG: &str = "/srv/radixdlt/node/default.config";

/// A machine with a mainnet full node not made by init, its ledger outside its folder.
fn machine(first_type: &str, node_config: &str, unit: &str) -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    let mut f = h.files.borrow_mut();
    f.insert(
        DEFAULT_CONFIG.to_owned(),
        Ok(format!(
            "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"{first_type}\"\n\n\
             [java]\ndist_dir = \"/opt/node\"\nconfig_file = \"{NODE_CONFIG}\"\n\
             working_dir = \"/srv/radixdlt\"\n"
        )),
    );
    f.insert(NODE_CONFIG.to_owned(), Ok(node_config.to_owned()));
    f.insert(
        "/etc/systemd/system/radixd.service".to_owned(),
        Ok(unit.to_owned()),
    );
    f.insert(
        "/opt/node/bin/core".to_owned(),
        Ok("#!/bin/sh\n".to_owned()),
    );
    drop(f);
    h.modes
        .borrow_mut()
        .insert("/opt/node/libcorerust.so".to_owned(), 0o644);
    h
}

fn full_first() -> FakeHost {
    machine(
        "full",
        "network.id=1\ndb.location=/data/ledger\ndb.account_change_index.enable=false\n",
        "[Service]\nUser=radixdlt\nExecStart=/usr/local/bin/radixd run\n",
    )
}

#[test]
fn the_first_node_gives_its_ledger_flags_user_and_folder() {
    let first = first_node(Network::Mainnet, NodeType::Validator, &full_first())
        .unwrap()
        .unwrap();
    assert_eq!(
        first,
        FirstNode {
            ledger: SharedLedger {
                location: "/data/ledger".to_owned(),
                // Unset in the node's config: on, as the node has it.
                execution_index: true,
                account_index: false,
            },
            user: "radixdlt".to_owned(),
            dir: "/srv/radixdlt".to_owned(),
        }
    );
    assert_eq!(
        first_node(Network::Mainnet, NodeType::Full, &FakeHost::new()),
        Ok(None)
    );
}

#[test]
fn a_same_type_other_network_or_unreadable_first_node_is_refused() {
    let h = full_first();
    let refused = |net, kind, h: &FakeHost| first_node(net, kind, h).unwrap_err().id;
    assert_eq!(refused(Network::Mainnet, NodeType::Full, &h), "init-exists");
    assert_eq!(
        refused(Network::Stokenet, NodeType::Validator, &h),
        "init-other-network"
    );
    let no_ledger = machine("full", "network.id=1\n", "User=radixdlt\n");
    assert_eq!(
        refused(Network::Mainnet, NodeType::Validator, &no_ledger),
        "init-no-ledger"
    );
    let no_user = machine("full", "db.location=/d\n", "[Service]\n");
    assert_eq!(
        refused(Network::Mainnet, NodeType::Validator, &no_user),
        "init-no-unit-user"
    );
    let unreadable = FakeHost::new();
    unreadable
        .modes
        .borrow_mut()
        .insert(DEFAULT_CONFIG.to_owned(), 0o600);
    assert_eq!(
        refused(Network::Mainnet, NodeType::Full, &unreadable),
        "init-exists"
    );
    let broken = FakeHost::new();
    broken
        .files
        .borrow_mut()
        .insert(DEFAULT_CONFIG.to_owned(), Ok("not toml [".to_owned()));
    assert_eq!(
        refused(Network::Mainnet, NodeType::Full, &broken),
        "init-exists"
    ); // The first node's `.config` the operator's user may not read: that sentence, with its path.
    let locked = full_first();
    locked
        .files
        .borrow_mut()
        .insert(NODE_CONFIG.to_owned(), Err(ReadError::PermissionDenied));
    let err = first_node(Network::Mainnet, NodeType::Validator, &locked).unwrap_err();
    assert_eq!(
        (err.id, err.value.as_str()),
        (ReadError::PermissionDenied.message_id(), NODE_CONFIG)
    );
}

#[test]
fn a_validator_is_added_beside_the_full_node_sharing_its_ledger() {
    let h = full_first();
    let es = Catalog::new(Lang::Es).unwrap();
    let out = init(
        "b",
        &["--network=mainnet", "--type=validator", "--dist=/opt/node"],
        &es,
        &h,
    );
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(
        out.stdout.contains("systemd start --type=validator"),
        "{out:?}"
    );
    let config = h.get("/srv/radixdlt/validator-node.config");
    assert!(config.contains("db.location=/data/ledger\n"));
    assert!(config.contains("node.key.path=/srv/radixdlt/work/validator-keystore.ks\n"));
    assert!(config.contains("db.account_change_index.enable=false\n"));
    let toml = h.get("/etc/radixd/validator.toml");
    assert!(toml.contains("node_type = \"validator\""));
    assert!(toml.contains("config_file = \"/srv/radixdlt/validator-node.config\""));
    let unit = h.get("/etc/systemd/system/radixd-validator.service");
    assert!(unit.contains("\nConflicts=radixd.service\nAfter=radixd.service\n"));
    assert!(unit.contains("ExecStart=/usr/local/bin/radixd run /etc/radixd/validator.toml"));
    assert!(unit.contains("User=radixdlt\n"));
    // The first node runs as the same user: a stop of this one must not clear its IPC.
    assert!(!unit.contains("RemoveIPC"));
    assert!(unit.contains("ReadWritePaths=-/srv/radixdlt/work -/data/ledger\n"));
    assert!(unit.contains(
        "LoadCredentialEncrypted=keystore-password:/srv/radixdlt/validator-keystore-password.cred"
    ));
    let ran = h.ran.borrow();
    // The first node's folder and ledger are left as they are, and nothing is started.
    let made: Vec<_> = ran.iter().filter(|r| r.contains("0750")).collect();
    assert_eq!(
        made,
        ["install -d -m 0750 -o radixdlt -g radixdlt /srv/radixdlt/work"]
    );
    assert!(!ran.iter().any(|r| r.starts_with("systemctl")));
    assert!(ran.contains(&"chown root:radixdlt /etc/radixd/validator.toml".to_owned()));
}

#[test]
fn in_a_folder_of_the_node_s_user_root_makes_nothing() {
    let h = full_first();
    h.commands
        .borrow_mut()
        .insert("stat -c %U /srv/radixdlt".into(), "radixdlt\n".into());
    let es = Catalog::new(Lang::Es).unwrap();
    let args = ["--network=mainnet", "--type=validator", "--dist=/opt/node"];
    assert_eq!(init("b", &args, &es, &h).code, exit::OK);
    let ran = h.ran.borrow();
    let made: Vec<_> = ran.iter().filter(|r| r.contains("0750")).collect();
    assert_eq!(
        made,
        ["runuser -u radixdlt -- mkdir -p -m 0750 /srv/radixdlt/work"]
    );
}

#[test]
fn the_folder_of_a_node_is_the_one_that_holds_its_files() {
    for (working_dir, node_file, folder_is) in [
        ("/srv/radixd/work", "/srv/radixd/node.config", "/srv/radixd"),
        (
            "/srv/radixd/work/",
            "/srv/radixd/node.config",
            "/srv/radixd",
        ),
        // Not made by `init`: its working directory is where its files go.
        ("/data/me/work", "/etc/node/node.config", "/data/me/work"),
        ("/data/network", "/data/net/node.config", "/data/network"),
        ("/srv/radixd", "/srv/radixd/node.config", "/srv/radixd"),
    ] {
        assert_eq!(folder(working_dir, node_file), folder_is);
    }
}

#[test]
fn a_second_node_of_the_same_type_is_refused_and_nothing_is_written() {
    let h = full_first();
    let es = Catalog::new(Lang::Es).unwrap();
    let out = init("b", &["--network=mainnet", "--dist=/opt/node"], &es, &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains(DEFAULT_CONFIG), "{out:?}");
    assert!(h.ran.borrow().is_empty());
}

#[test]
fn indexes_are_on_by_default_and_can_be_turned_off_but_not_against_a_shared_ledger() {
    let es = Catalog::new(Lang::Es).unwrap();
    let fresh = |indexes: &str| {
        let mut h = FakeHost::new();
        h.commands_succeed = true;
        h.files.borrow_mut().insert(
            "/opt/node/bin/core".to_owned(),
            Ok("#!/bin/sh\n".to_owned()),
        );
        h.modes
            .borrow_mut()
            .insert("/opt/node/libcorerust.so".to_owned(), 0o644);
        let mut args = vec!["--network=mainnet", "--dist=/opt/node"];
        if !indexes.is_empty() {
            args.push(indexes);
        }
        let out = init("b", &args, &es, &h);
        (out, h)
    };
    for (arg, value) in [
        ("", "true"),
        ("--indexes=on", "true"),
        ("--indexes=off", "false"),
    ] {
        let (out, h) = fresh(arg);
        assert_eq!(out.code, exit::OK, "{out:?}");
        let config = h.get("/srv/radixd/node.config");
        assert!(config.contains(&format!(
            "db.local_transaction_execution_index.enable={value}\n"
        )));
        assert!(config.contains(&format!("db.account_change_index.enable={value}\n")));
    }
    assert_eq!(fresh("--indexes=maybe").0.code, exit::USAGE);

    // The shared ledger has them on: off is refused before anything is done, on is accepted.
    let h = full_first();
    let args = ["--network=mainnet", "--type=validator", "--dist=/opt/node"];
    let out = init("b", &[args[0], args[1], args[2], "--indexes=off"], &es, &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("--indexes=on"), "{out:?}");
    assert!(h.ran.borrow().is_empty());
    let out = init("b", &[args[0], args[1], args[2], "--indexes=on"], &es, &h);
    assert_eq!(out.code, exit::OK, "{out:?}");
}

#[test]
fn a_second_node_from_a_version_takes_the_release_in_the_first_nodes_folder() {
    let h = full_first();
    let dist = "/srv/radixdlt/dist/v1.4.0.0";
    h.files
        .borrow_mut()
        .insert(format!("{dist}/bin/core"), Ok("#!/bin/sh\n".to_owned()));
    h.modes
        .borrow_mut()
        .insert(format!("{dist}/libcorerust.so"), 0o644);
    let es = Catalog::new(Lang::Es).unwrap();
    let args = [
        "--network=mainnet",
        "--type=validator",
        "--version=v1.4.0.0",
    ];
    let out = init("b", &args, &es, &h);
    assert_eq!(out.code, exit::OK, "{out:?}");
    let toml = h.get("/etc/radixd/validator.toml");
    assert!(toml.contains(&format!("dist_dir = \"{dist}\"")), "{toml}");
}
