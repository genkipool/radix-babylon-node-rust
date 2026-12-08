use super::*;
use crate::tests::FakeHost;
use radixd_i18n::Lang;

const DIST: &str = "/opt/node";

fn host() -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    h.files
        .borrow_mut()
        .insert(format!("{DIST}/bin/core"), Ok("#!/bin/sh\n".to_owned()));
    h.modes
        .borrow_mut()
        .insert(format!("{DIST}/libcorerust.so"), 0o644);
    h
}

fn es() -> Catalog {
    Catalog::new(Lang::Es).unwrap()
}

fn init_with(h: &FakeHost, args: &[&str]) -> Outcome {
    init("babylon-nodecli-rust", args, &es(), h)
}

#[test]
fn a_new_stokenet_node_gets_its_user_files_credential_and_unit_in_order() {
    let h = host();
    let out = init_with(&h, &["--network=stokenet", &format!("--dist={DIST}/")]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("Escrito: /srv/radixd/node.config"));
    assert!(out.stdout.contains("babylon-nodecli-rust systemd start"));
    let ran = h.ran.borrow();
    assert_eq!(ran[0], "id -u radixd");
    assert_eq!(
        ran[1],
        "install -d -m 0750 -o radixd -g radixd /srv/radixd /srv/radixd/ledger"
    );
    assert!(ran.contains(&"chown root:radixd /etc/radixd/radixd.toml".to_owned()));
    assert!(ran.contains(&"chmod 0640 /srv/radixd/environment".to_owned()));
    // The password reaches systemd-creds on its input, never on its command line.
    let creds = ran
        .iter()
        .find(|r| r.starts_with("systemd-creds encrypt"))
        .unwrap();
    assert_eq!(
        creds,
        &format!(
            "systemd-creds encrypt --name=keystore-password - /srv/radixd/keystore-password.cred <{}>",
            "ab".repeat(32)
        )
    );
    assert_eq!(
        ran.last().unwrap(),
        "chmod 0644 /etc/systemd/system/radixd.service"
    );
    assert!(ran.contains(&"chmod 0600 /srv/radixd/keystore-password.cred".to_owned()));
    let unit = h.get(UNIT_PATH);
    assert!(unit.contains("\nRestartPreventExitStatus=2 243\n"));
    assert!(unit.contains("ExecStart=/usr/local/bin/radixd run /etc/radixd/radixd.toml"));
    assert!(
        unit.contains(
            "LoadCredentialEncrypted=keystore-password:/srv/radixd/keystore-password.cred"
        )
    );
    assert!(h.get(DEFAULT_CONFIG).contains("dist_dir = \"/opt/node\""));
    assert!(
        !h.get("/srv/radixd/environment")
            .contains("ab".repeat(32).as_str())
    );
}

#[test]
fn a_missing_user_is_made_and_a_validator_is_told_how_to_register() {
    let mut h = host();
    h.commands_succeed = false;
    for ok in [
        "useradd --system --user-group --no-create-home --home-dir /var/node --shell /usr/sbin/nologin val",
        "install -d -m 0750 -o val -g val /var/node /var/node/ledger",
        "install -d -m 0755 /etc/radixd",
        "chown root:val /var/node/node.config",
        "chmod 0640 /var/node/node.config",
        "chown root:val /var/node/environment",
        "chmod 0640 /var/node/environment",
        "chown root:val /etc/radixd/radixd.toml",
        "chmod 0640 /etc/radixd/radixd.toml",
        "chmod 0644 /etc/systemd/system/radixd.service",
    ] {
        h.commands.borrow_mut().insert(ok.to_owned(), String::new());
    }
    let out = init_with(
        &h,
        &[
            "--network=mainnet",
            "--type=validator",
            "--dist=/opt/node",
            "--dir=/var/node",
            "--user=val",
            "--host-ip=node.example.org",
        ],
    );
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("key info"));
    assert!(h.ran.borrow()[1].starts_with("useradd"));
    assert!(
        h.get("/var/node/node.config")
            .contains("network.host_ip=node.example.org")
    );
}

#[test]
fn bad_arguments_are_usage_errors() {
    let h = host();
    for args in [
        &[][..],
        &["--network=stokenet"],
        &["--dist=/opt/node"],
        &["--network=localnet", "--dist=/opt/node"],
        &["--network=stokenet", "--dist=relative"],
        &["--network=stokenet", "--dist=/opt/node", "--dir=relative"],
        &["--network=stokenet", "--dist=/opt/node", "--user="],
        &["--network=stokenet", "--dist=/opt/node", "--type=archive"],
        &["--network=stokenet", "--dist=/opt/node", "--colour=red"],
        &["--network=stokenet", "--dist=/opt/node", "stray"],
    ] {
        assert_eq!(init_with(&h, args).code, exit::USAGE, "{args:?}");
    }
    assert!(h.ran.borrow().is_empty());
}

#[test]
fn refusals_name_what_is_missing_or_taken_and_change_nothing() {
    let args = ["--network=stokenet", "--dist=/opt/node"];
    let no_dist = FakeHost::new();
    let out = init_with(&no_dist, &args);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("bin/core"));

    let no_lib = host();
    no_lib.modes.borrow_mut().clear();
    assert!(
        init_with(&no_lib, &args)
            .stderr
            .contains("/opt/node/libcorerust.so")
    );

    for taken in [DEFAULT_CONFIG, UNIT_PATH] {
        let h = host();
        h.modes.borrow_mut().insert(taken.to_owned(), 0o644);
        let out = init_with(&h, &args);
        assert!(out.stderr.contains(taken), "{out:?}");
        assert!(h.ran.borrow().is_empty());
    }
}

#[test]
fn a_failed_step_is_named_and_stops_the_rest() {
    let mut h = host();
    h.commands_succeed = false;
    h.commands
        .borrow_mut()
        .insert("id -u radixd".to_owned(), "998\n".to_owned());
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("install -d -m 0750"), "{out:?}");
    assert_eq!(h.ran.borrow().len(), 2);

    // A file already there is never replaced.
    let h = host();
    h.files
        .borrow_mut()
        .insert("/srv/radixd/node.config".to_owned(), Ok(String::new()));
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert!(out.stderr.contains("/srv/radixd/node.config"), "{out:?}");
    assert!(!out.stderr.contains("reintentar"), "{out:?}");
    assert_eq!(h.get("/srv/radixd/node.config"), "");

    let mut h = host();
    h.commands_succeed = false;
    for ok in [
        "id -u radixd",
        "install -d -m 0750 -o radixd -g radixd /srv/radixd /srv/radixd/ledger",
        "install -d -m 0755 /etc/radixd",
    ] {
        h.commands.borrow_mut().insert(ok.to_owned(), String::new());
    }
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert!(
        out.stderr
            .contains("chown root:radixd /srv/radixd/node.config"),
        "{out:?}"
    );

    // The credential: its command is named, without the password.
    let mut h = host();
    h.commands_succeed = false;
    let ok_until_creds = host();
    let _ = init_with(&ok_until_creds, &["--network=stokenet", "--dist=/opt/node"]);
    for r in ok_until_creds
        .ran
        .borrow()
        .iter()
        .filter(|r| !r.starts_with("systemd-creds encrypt"))
    {
        h.commands.borrow_mut().insert(r.clone(), String::new());
    }
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert!(out.stderr.contains("systemd-creds encrypt"), "{out:?}");
    assert!(!out.stderr.contains("abab"));
}

#[test]
fn start_waits_for_the_node_and_stop_and_restart_only_ask_systemd() {
    let h = host();
    h.files.borrow_mut().insert(
        DEFAULT_CONFIG.to_owned(),
        Ok("schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n".to_owned()),
    );
    let out = systemd_action("babylon-nodecli-rust", "start", Vec::new(), &es(), &h);
    assert_eq!(out.code, exit::WARNING);
    assert!(out.stderr.contains("journalctl"));
    assert_eq!(
        h.paused.get(),
        u64::from(START_CHECKS) * START_PAUSE_SECONDS
    );
    assert_eq!(
        h.ran.borrow()[..2],
        ["systemctl daemon-reload", "systemctl enable --now radixd"]
    );

    h.http.borrow_mut().insert(
        radixd_config::DEFAULT_HEALTH_URL.to_owned(),
        r#"{"status":"SYNCING"}"#.to_owned(),
    );
    let out = systemd_action("babylon-nodecli-rust", "start", Vec::new(), &es(), &h);
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.contains("SYNCING"));

    for action in ["stop", "restart"] {
        let out = systemd_action("babylon-nodecli-rust", action, Vec::new(), &es(), &h);
        assert_eq!(out.code, exit::OK);
        assert_eq!(
            h.ran.borrow().last().unwrap(),
            &format!("systemctl {action} radixd")
        );
    }

    let mut down = host();
    down.commands_succeed = false;
    let out = systemd_action("babylon-nodecli-rust", "stop", Vec::new(), &es(), &down);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("systemctl stop radixd"));

    let no_config = host();
    let out = systemd_action(
        "babylon-nodecli-rust",
        "start",
        Vec::new(),
        &es(),
        &no_config,
    );
    assert_ne!(out.code, exit::OK);
}
