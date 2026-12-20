use super::{UnitSpec, unit};

#[test]
fn the_unit_runs_radixd_with_an_orderly_stop_and_hardening() {
    let text = unit(&UnitSpec {
        binary: "/usr/local/bin/radixd",
        config: "/etc/radixd/radixd.toml",
        user: "radixd",
        stop_grace_seconds: 60,
        writable: &[],
        state_directory: false,
        keystore_password_credential: None,
        conflicts: None,
        ask_password: None,
        exclusive_user: true,
    });
    for line in [
        "ExecStart=/usr/local/bin/radixd run /etc/radixd/radixd.toml",
        "User=radixd",
        "KillMode=mixed",
        "TimeoutStopSec=90",
        "RuntimeDirectory=radixd",
        "NoNewPrivileges=true",
        "ProtectSystem=strict",
        "CapabilityBoundingSet=",
        "AmbientCapabilities=",
        "LimitCORE=0",
        "MemoryMax=90%",
        "PrivateDevices=true",
        "ProtectProc=invisible",
        "RestrictNamespaces=true",
        "SystemCallArchitectures=native",
        "SystemCallFilter=@system-service",
        "LimitNPROC=65536",
        "LimitMEMLOCK=infinity",
    ] {
        assert!(text.lines().any(|l| l == line), "missing {line}");
    }
    assert!(
        !text.contains("MemoryDenyWriteExecute"),
        "the JVM needs executable mappings"
    );
    assert!(
        !text.contains("ProcSubset"),
        "the JVM sizes itself from /proc/meminfo"
    );
    assert!(!text.contains("ReadWritePaths") && !text.contains("StateDirectory"));
    assert!(!text.contains("LoadCredential"));
    for (cred, line) in [
        (
            "/etc/radixd/keystore-password.cred",
            "LoadCredentialEncrypted=keystore-password:/etc/radixd/keystore-password.cred",
        ),
        (
            "/etc/radixd/keystore-password",
            "LoadCredential=keystore-password:/etc/radixd/keystore-password",
        ),
    ] {
        let text = unit(&UnitSpec {
            binary: "/usr/local/bin/radixd",
            config: "/etc/radixd/radixd.toml",
            user: "radixd",
            stop_grace_seconds: 60,
            writable: &[],
            state_directory: false,
            keystore_password_credential: Some(cred),
            conflicts: None,
            ask_password: None,
            exclusive_user: true,
        });
        assert!(text.lines().any(|l| l == line), "missing {line}");
    }
}

#[test]
fn systemd_unit_takes_the_grace_from_the_configuration_and_the_user_from_the_environment() {
    use crate::tests::{FakeHost, argv, catalog};
    use crate::{exit, run};
    let host = FakeHost::of(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\nstop_grace_seconds = 120\n",
    );
    let c = catalog(radixd_i18n::Lang::En);
    let out = run(
        argv(&["b", "systemd", "unit", "--user=divi", "/f"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.contains("TimeoutStopSec=150") && out.stdout.contains("User=divi"));
    assert!(
        out.stdout
            .contains("ExecStart=/usr/local/bin/radixd run /f")
    );
    let out = run(
        argv(&["b", "systemd", "unit", "/missing"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(out.code, exit::CRITICAL);
    let out = run(argv(&["b", "systemd", "unit"]), vec![], &c, &host);
    assert_eq!(out.code, exit::CRITICAL);
    for bad in [
        &["b", "systemd", "unit", "--user="][..],
        &["b", "systemd", "unit", "a", "b"],
    ] {
        assert_eq!(
            run(argv(bad), vec![], &c, &host).code,
            exit::USAGE,
            "{bad:?}"
        );
    }
    // systemd runs the unit from `/`, so a relative path would name another file.
    let out = run(argv(&["b", "systemd", "unit", "conf/f"]), vec![], &c, &host);
    assert_eq!(out.code, exit::USAGE);
    assert!(out.stderr.contains("conf/f"), "{out:?}");
}

#[test]
fn the_unit_reopens_what_the_node_writes_under_protected_trees() {
    use crate::tests::{FakeHost, argv, catalog};
    use crate::{exit, run};
    let host = FakeHost::new();
    let config = |java: &str| {
        format!("schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\n[java]\n{java}")
    };
    let put = |p: &str, t: &str| host.files.borrow_mut().insert(p.into(), Ok(t.into()));
    put(
        "/etc/radixd/a.toml",
        &config(
            "dist_dir = \"/etc/radixdlt/babylon/node/core\"\n\
             config_file = \"/etc/node/default.config\"\n\
             working_dir = \"/etc/node\"\n\
             class_data_archive = \"/var/lib/radixd/classes.jsa\"\n",
        ),
    );
    put(
        "/etc/node/default.config",
        "db.location=/etc/radixdlt/babylon/data\n",
    );
    let c = catalog(radixd_i18n::Lang::En);
    let out = run(
        argv(&["b", "systemd", "unit", "/etc/radixd/a.toml"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(out.code, exit::OK, "{}", out.stderr);
    assert!(out.stdout.contains(
        "ReadWritePaths=-/etc/radixdlt/babylon/data -/etc/node -/var/lib/radixd -/etc/radixd\n"
    ));
    assert!(
        out.stdout
            .contains("StateDirectory=radixd\nStateDirectoryMode=0700\n")
    );

    // Without a working directory the node runs from its dist; an archive elsewhere is reopened.
    put(
        "/etc/radixd/b.toml",
        &config("dist_dir = \"/opt/core\"\nclass_data_archive = \"/srv/cds/classes.jsa\"\n"),
    );
    let out = run(
        argv(&["b", "systemd", "unit", "/etc/radixd/b.toml"]),
        vec![],
        &c,
        &host,
    );
    assert!(
        out.stdout
            .contains("ReadWritePaths=-/opt/core -/srv/cds -/var/lib/radixd -/etc/radixd\n"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("StateDirectory"));

    // The node's .config must be readable.
    put(
        "/etc/radixd/c.toml",
        &config("config_file = \"/missing.config\"\n"),
    );
    let out = run(
        argv(&["b", "systemd", "unit", "/etc/radixd/c.toml"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("/missing.config"));
}

#[test]
fn only_folders_of_their_own_are_opened_for_writing() {
    assert_eq!(
        super::data_folder("/etc/radixd/radixd.toml").as_deref(),
        Some("/etc/radixd")
    );
    assert_eq!(
        super::data_folder("/var/lib/radixd/admin-audit.jsonl").as_deref(),
        Some("/var/lib/radixd")
    );
    assert_eq!(super::data_folder("/etc/radixd.toml"), None);
    assert_eq!(super::data_folder("/radixd.toml"), None);
    assert_eq!(super::data_folder("radixd.toml"), None);
    assert_eq!(super::data_folder("conf/radixd.toml"), None);
    assert_eq!(super::data_folder("/etc/../x/y.toml"), None);
}

#[test]
fn ipc_is_cleared_on_stop_only_for_a_user_of_its_own() {
    use crate::tests::{FakeHost, argv, catalog};
    use crate::{exit, run};
    let host = FakeHost::of(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\nstop_grace_seconds = 120\n",
    );
    let c = catalog(radixd_i18n::Lang::En);
    let shared = run(
        argv(&["b", "systemd", "unit", "--user=divi", "/f"]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(shared.code, exit::OK);
    assert!(
        !shared.stdout.contains("RemoveIPC"),
        "a shared user keeps its IPC"
    );
    let own = run(
        argv(&[
            "b",
            "systemd",
            "unit",
            "--user=radixd",
            "--exclusive-user",
            "/f",
        ]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(own.code, exit::OK);
    assert!(own.stdout.lines().any(|l| l == "RemoveIPC=true"));
    assert!(own.stdout.contains("User=radixd"));
    let twice = run(
        argv(&[
            "b",
            "systemd",
            "unit",
            "--exclusive-user",
            "--user=a",
            "--user=b",
            "/f",
        ]),
        vec![],
        &c,
        &host,
    );
    assert_eq!(twice.code, exit::USAGE);
    // The usage line of `systemd unit` itself, not the unknown-command answer.
    assert!(twice.stderr.contains("systemd unit"), "{}", twice.stderr);
}
