use super::*;
use crate::DEFAULT_CONFIG;
use crate::tests::FakeHost;
use radixd_i18n::Lang;

const UNIT_PATH: &str = "/etc/systemd/system/radixd.service";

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
    init("radix-cli", args, &es(), h)
}

#[test]
fn a_new_stokenet_node_gets_its_user_files_credential_and_unit_in_order() {
    let h = host();
    let out = init_with(&h, &["--network=stokenet", &format!("--dist={DIST}/")]);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("Escrito: /srv/radixd/node.config"));
    assert!(out.stdout.contains("radix-cli systemd start"));
    let ran = h.ran.borrow();
    assert_eq!(ran[0], "id -u radixd");
    assert_eq!(ran[1], "install -d -m 0750 -o root -g radixd /srv/radixd");
    let links = "-maxdepth 1 -type l ! -user root -print -quit";
    assert_eq!(ran[2], format!("find /srv/radixd/ {links}"));
    assert_eq!(
        ran[3],
        "install -d -m 0750 -o radixd -g radixd /srv/radixd/ledger /srv/radixd/work"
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
            "systemd-creds encrypt --with-key=host+tpm2 --name=keystore-password - /srv/radixd/keystore-password.cred <{}>",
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
    // The node writes only in its own two folders, never beside the files root edits.
    assert!(unit.contains("\nReadWritePaths=-/srv/radixd/work -/srv/radixd/ledger\n"));
    // The user already existed: it may run other things, whose IPC a stop must not clear.
    assert!(!unit.contains("RemoveIPC"));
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
        "install -d -m 0750 -o root -g val /var/node",
        "find /var/node/ -maxdepth 1 -type l ! -user root -print -quit",
        "install -d -m 0750 -o val -g val /var/node/ledger /var/node/work",
        "runuser -u val -- test -x /opt/node/bin/core -a -r /opt/node/libcorerust.so",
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
    // A user made for this node alone: its IPC is cleared on stop.
    assert!(
        h.get("/etc/systemd/system/radixd.service")
            .lines()
            .any(|l| l == "RemoveIPC=true")
    );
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
        &[
            "--network=mainnet",
            "--network=stokenet",
            "--dist=/opt/node",
        ],
        &["--network=stokenet", "--dist=/opt/node", "--indexes=maybe"],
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
        "install -d -m 0750 -o root -g radixd /srv/radixd",
        "find /srv/radixd/ -maxdepth 1 -type l ! -user root -print -quit",
        "install -d -m 0750 -o radixd -g radixd /srv/radixd/ledger /srv/radixd/work",
        "runuser -u radixd -- test -x /opt/node/bin/core -a -r /opt/node/libcorerust.so",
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
    h.commands.borrow_mut().insert(
        "rm -f /srv/radixd/keystore-password.cred".to_owned(),
        String::new(),
    );
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert!(out.stderr.contains("systemd-creds encrypt"), "{out:?}");
    assert!(!out.stderr.contains("abab"));
}

#[test]
fn a_broken_link_where_the_unit_goes_is_not_followed() {
    // A dangling symlink has no mode to stat, but creating the file there must still fail.
    let h = host();
    h.files
        .borrow_mut()
        .insert(UNIT_PATH.to_owned(), Ok("link".to_owned()));
    let out = init_with(&h, &["--network=stokenet", "--dist=/opt/node"]);
    assert_eq!(out.code, exit::CRITICAL);
    let exists = es().text("create-exists", &[("path", Arg::Text(UNIT_PATH))]);
    assert!(out.stderr.contains(&exists), "{out:?}");
    assert_eq!(h.get(UNIT_PATH), "link");
    assert!(!h.ran.borrow().iter().any(|r| r.contains("0644")));
}

#[path = "init_tpm2_tests.rs"]
mod tpm2;

#[test]
fn a_distribution_the_node_user_cannot_reach_is_refused_before_any_file() {
    let mut h = host();
    h.commands_succeed = false;
    let ok = host();
    let _ = init_with(&ok, &["--network=stokenet", &format!("--dist={DIST}")]);
    for r in ok.ran.borrow().iter() {
        let r = r.split(" <").next().unwrap();
        if !r.starts_with("runuser") {
            h.commands.borrow_mut().insert(r.to_owned(), String::new());
        }
    }
    let out = init_with(&h, &["--network=stokenet", &format!("--dist={DIST}")]);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("/opt/node/bin/core"), "{out:?}");
    assert!(h.mode(DEFAULT_CONFIG).is_none());
    assert!(
        ok.ran.borrow().contains(
            &"runuser -u radixd -- test -x /opt/node/bin/core -a -r /opt/node/libcorerust.so"
                .to_owned()
        )
    );
}

#[test]
fn init_puts_the_program_where_the_unit_runs_it_unless_one_is_there() {
    let words = ["--network=stokenet", &format!("--dist={DIST}")];
    let copy = "install -m 0755 -o root -g root /opt/build/radixd /usr/local/bin/radixd.new";
    let rename = "mv -T /usr/local/bin/radixd.new /usr/local/bin/radixd";
    let link = "ln -sfn radixd /usr/local/bin/radix-cli";
    let placed = |h: &FakeHost| -> Vec<String> {
        let ran = h.ran.borrow();
        let about = ran.iter().filter(|r| r.contains("/usr/local/bin/"));
        about.cloned().collect()
    };

    let h = host();
    h.modes
        .borrow_mut()
        .retain(|p, _| !p.starts_with("/usr/local/bin/"));
    let own = ("own-program".to_owned(), "/opt/build/radixd".to_owned());
    h.http.borrow_mut().extend([own]);
    let out = init_with(&h, &words);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert_eq!(placed(&h), [copy, rename, link]);
    assert!(out.stdout.contains("Escrito: /usr/local/bin/radixd\n"));
    assert!(out.stdout.contains("Escrito: /usr/local/bin/radix-cli\n"));

    // One is there, maybe another node's: neither it nor its link is touched.
    let h = host();
    let out = init_with(&h, &words);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert_eq!(placed(&h), Vec::<String>::new());
    assert!(!out.stdout.contains("/usr/local/bin/"));

    // Where this program is cannot be told: said, and no file of the node is written.
    let h = host();
    h.modes.borrow_mut().remove("/usr/local/bin/radixd");
    let out = init_with(&h, &words);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("readlink /proc/self/exe"), "{out:?}");
    assert!(!h.ran.borrow().iter().any(|r| r.contains("/etc/radixd")));
}
