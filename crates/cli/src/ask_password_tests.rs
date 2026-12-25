//! The keystore password typed at each start (`[java] keystore_password_prompt`): the unit asks
//! for it as root, radixd reads it once, `init --ask-password` sets it up, and `systemd start`
//! answers the question on the operator's terminal.

use radixd_i18n::Lang;

use crate::service_cmd::systemd_action;
use crate::systemd_cmd::{UnitSpec, unit};
use crate::tests::{FAILS, FakeHost, catalog};
use crate::*;

const PROMPTED: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n\
    [java]\ndist_dir = \"/d\"\nconfig_file = \"/c\"\nkeystore_password_prompt = true\n";

fn spec(ask: Option<&str>) -> String {
    unit(&UnitSpec {
        binary: "/usr/local/bin/radixd",
        config: "/etc/radixd/radixd.toml",
        user: "radixd",
        stop_grace_seconds: 60,
        writable: &[],
        state_directory: false,
        keystore_password_credential: None,
        conflicts: None,
        ask_password: ask,
        exclusive_user: false,
    })
}

#[test]
fn the_unit_asks_as_root_and_leaves_the_answer_for_the_node_s_user_only() {
    let text = spec(Some("Pass'word $x; `y` 100%:"));
    let pre = text
        .lines()
        .find(|l| l.starts_with("ExecStartPre=+/bin/sh -c 'umask 077;"))
        .unwrap_or_default();
    assert!(
        pre.contains(r#"f="$${RUNTIME_DIRECTORY}/keystore-password""#),
        "{pre}"
    );
    assert!(pre.contains("systemd-ask-password --timeout=0 --id=radixd:keystore-password"));
    assert!(pre.contains(r#"chown radixd:radixd "$$f""#));
    // Nothing in the sentence can end the quoting or reach systemd or sh.
    assert!(pre.ends_with("sh 'Password x y 100:'"), "{pre}");
    assert!(text.lines().any(|l| l == "TimeoutStartSec=infinity"));
    assert!(!text.contains("LoadCredential"));
    assert!(!spec(None).contains("ExecStartPre"));
}

#[test]
fn systemd_unit_asks_only_when_the_configuration_says_so() {
    let base = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n\
        [java]\ndist_dir = \"/d\"\n";
    let c = catalog(Lang::En);
    let unit_of = |config: &str| {
        let out = run(
            crate::tests::argv(&["b", "systemd", "unit", "/f"]),
            vec![],
            &c,
            &FakeHost::of(config),
        );
        assert_eq!(out.code, exit::OK, "{out:?}");
        out.stdout
    };
    let asked = unit_of(&format!("{base}keystore_password_prompt = true\n"));
    assert!(asked.contains("ExecStartPre=+/bin/sh"), "{asked}");
    assert!(asked.contains("Keystore password of the radixd node:"));
    for quiet in [
        base.to_owned(),
        format!("{base}keystore_password_prompt = false\n"),
    ] {
        assert!(!unit_of(&quiet).contains("ExecStartPre"));
    }
}

fn source(dir: Option<&std::path::Path>) -> PasswordSource<'_> {
    PasswordSource {
        credentials: None,
        inherited: false,
        runtime: dir,
    }
}

#[test]
fn a_typed_password_is_read_from_the_runtime_folder_once() {
    let config = radixd_config::check(PROMPTED, []).unwrap().config;
    let java = &config.java;
    let run_dir = std::path::Path::new("/run/radixd");
    let en = catalog(Lang::En);
    let read = |p: &str| match p {
        "/run/radixd/keystore-password" => Ok("typed\n".to_owned()),
        _ => Err(ReadError::NotFound),
    };
    let mut launch = plan_launch(&config, None).unwrap();
    hand_over_password(&mut launch, java, &source(Some(run_dir)), "/r", &en, &read).unwrap();
    assert_eq!(
        launch.env,
        [(KEYSTORE_PASSWORD_VAR.to_owned(), "typed".to_owned())]
    );
    assert_eq!(
        prompted_password_file(java, &source(Some(run_dir))),
        Some(run_dir.join("keystore-password"))
    );
    let mut l = plan_launch(&config, None).unwrap();
    let err = hand_over_password(&mut l, java, &source(None), "/r", &en, &read);
    assert!(err.unwrap_err().contains("not started by the unit"));
    let none = |_: &str| Err(ReadError::NotFound);
    let err = hand_over_password(&mut l, java, &source(Some(run_dir)), "/r", &en, &none);
    assert!(err.unwrap_err().contains("does not exist"));
    let mut twice = plan_launch(&config, Some("RADIX_NODE_KEYSTORE_PASSWORD=x\n")).unwrap();
    let err = hand_over_password(&mut twice, java, &source(Some(run_dir)), "/r", &en, &read);
    assert!(err.unwrap_err().contains("RADIX_NODE_KEYSTORE_PASSWORD"));
    let kept = radixd_config::check(&PROMPTED.replace("true", "false"), [])
        .unwrap()
        .config;
    assert_eq!(
        prompted_password_file(&kept.java, &source(Some(run_dir))),
        None
    );
}

fn host() -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    h.files
        .borrow_mut()
        .insert("/opt/node/bin/core".into(), Ok("#!/bin/sh\n".into()));
    h.modes
        .borrow_mut()
        .insert("/opt/node/libcorerust.so".into(), 0o644);
    h
}

#[test]
fn init_with_ask_password_keeps_no_password_anywhere() {
    let h = host();
    let args = ["--network=stokenet", "--dist=/opt/node", "--ask-password"];
    let out = init_cmd::init("radix-cli", &args, &catalog(Lang::En), &h);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(out.stdout.contains("typed at each start"), "{out:?}");
    assert!(!out.stdout.contains("keystore-password.cred"));
    assert!(
        h.get(DEFAULT_CONFIG)
            .contains("keystore_password_prompt = true")
    );
    assert!(
        !h.get(DEFAULT_CONFIG)
            .contains("keystore_password_credential")
    );
    let unit_text = h.get("/etc/systemd/system/radixd.service");
    assert!(unit_text.contains("ExecStartPre=+/bin/sh"));
    assert!(unit_text.contains("Keystore password of the radixd node:"));
    let ran = h.ran.borrow();
    assert!(!ran.iter().any(|r| r.starts_with("systemd-creds")));
    let both = [
        "--network=stokenet",
        "--dist=/opt/node",
        "--ask-password",
        "--tpm2",
    ];
    let out = init_cmd::init("radix-cli", &both, &catalog(Lang::En), &host());
    assert_eq!(out.code, exit::USAGE);
}

#[test]
fn start_answers_the_question_on_this_terminal() {
    let h = host();
    let mut f = h.files.borrow_mut();
    f.insert(DEFAULT_CONFIG.into(), Ok(PROMPTED.into()));
    f.insert(
        "/run/systemd/ask-password/ask.Xy1".into(),
        Ok(String::new()),
    );
    drop(f);
    h.http.borrow_mut().insert(
        radixd_config::DEFAULT_HEALTH_URL.into(),
        r#"{"status":"SYNCING"}"#.into(),
    );
    let en = catalog(Lang::En);
    let out = systemd_action("radix-cli", "start", None, Vec::new(), &en, &h);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert_eq!(
        h.ran.borrow()[..4],
        [
            "systemctl daemon-reload",
            "systemctl enable radixd",
            "systemctl start --no-block radixd",
            "systemd-tty-ask-password-agent --query",
        ]
    );
    let out = systemd_action("radix-cli", "restart", None, Vec::new(), &en, &h);
    assert_eq!(out.code, exit::OK, "{out:?}");
    assert!(
        h.ran
            .borrow()
            .contains(&"systemctl restart --no-block radixd".to_owned())
    );
    h.commands.borrow_mut().insert(
        "systemd-tty-ask-password-agent --query".into(),
        FAILS.into(),
    );
    let out = systemd_action("radix-cli", "start", None, Vec::new(), &en, &h);
    assert!(out.stderr.contains("keystore password"), "{out:?}");
    h.files
        .borrow_mut()
        .remove("/run/systemd/ask-password/ask.Xy1");
    let out = systemd_action("radix-cli", "start", None, Vec::new(), &en, &h);
    assert_eq!(out.code, exit::CRITICAL);
    let stop = systemd_action("radix-cli", "stop", None, Vec::new(), &en, &h);
    assert_eq!(stop.code, exit::OK);
    assert_eq!(
        h.ran.borrow().last().map(String::as_str),
        Some("systemctl stop radixd")
    );
}
