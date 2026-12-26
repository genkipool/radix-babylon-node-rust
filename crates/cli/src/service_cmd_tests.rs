use super::*;
use crate::tests::{FAILS, FakeHost, argv};
use radixd_i18n::Lang;

fn host() -> FakeHost {
    let mut h = FakeHost::new();
    h.commands_succeed = true;
    h
}

fn es() -> Catalog {
    Catalog::new(Lang::Es).unwrap()
}

const FULL: &str = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"full\"\n";
const VALIDATOR: &str = "schema_version = 1\nnetwork = \"mainnet\"\nnode_type = \"validator\"\n";

/// A machine with a full node first and a validator beside it.
fn pair() -> FakeHost {
    let h = host();
    let mut f = h.files.borrow_mut();
    f.insert(DEFAULT_CONFIG.to_owned(), Ok(FULL.to_owned()));
    f.insert(
        "/etc/radixd/validator.toml".to_owned(),
        Ok(VALIDATOR.to_owned()),
    );
    drop(f);
    h
}

#[test]
fn start_and_restart_wait_for_the_node_and_stop_only_asks_systemd() {
    let h = host();
    h.files.borrow_mut().insert(
        DEFAULT_CONFIG.to_owned(),
        Ok("schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n".to_owned()),
    );
    let out = systemd_action("radix-cli", "start", None, Vec::new(), &es(), &h);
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
    let out = systemd_action("radix-cli", "start", None, Vec::new(), &es(), &h);
    assert_eq!(out.code, exit::OK);
    assert!(out.stdout.contains("SYNCING"));

    for action in ["stop", "restart"] {
        let out = systemd_action("radix-cli", action, None, Vec::new(), &es(), &h);
        assert_eq!(out.code, exit::OK);
        assert_eq!(
            h.ran.borrow().last().unwrap(),
            &format!("systemctl {action} radixd")
        );
    }

    let mut down = host();
    down.commands_succeed = false;
    let out = systemd_action("radix-cli", "stop", None, Vec::new(), &es(), &down);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("systemctl stop radixd"));

    let no_config = host();
    let out = systemd_action("radix-cli", "start", None, Vec::new(), &es(), &no_config);
    assert_ne!(out.code, exit::OK);
}

#[test]
fn the_second_node_is_started_by_type_and_never_enabled() {
    let h = pair();
    let _ = systemd_action("b", "start", Some("validator"), Vec::new(), &es(), &h);
    assert_eq!(
        h.ran.borrow()[..2],
        [
            "systemctl daemon-reload",
            "systemctl start radixd-validator"
        ]
    );
    let _ = systemd_action("b", "stop", Some("validator"), Vec::new(), &es(), &h);
    assert_eq!(
        h.ran.borrow().last().unwrap(),
        "systemctl stop radixd-validator"
    );
}

#[test]
fn without_a_type_stop_and_restart_act_on_the_node_that_is_running() {
    let last = |h: &FakeHost, action: &str| {
        let _ = crate::run(argv(&["b", "systemd", action]), Vec::new(), &es(), h);
        let ran = h.ran.borrow();
        let asked = ran.iter().rfind(|r| !r.contains("is-active"));
        asked.cloned().unwrap()
    };
    let is_active = |unit: &str| format!("systemctl is-active --quiet {unit}");
    let h = pair();
    let mut commands = h.commands.borrow_mut();
    commands.insert(is_active("radixd"), FAILS.into());
    commands.insert(is_active("radixd-full"), FAILS.into());
    drop(commands);
    assert_eq!(last(&h, "restart"), "systemctl restart radixd-validator");
    assert_eq!(last(&h, "stop"), "systemctl stop radixd-validator");
    // A type given is the one obeyed, whichever runs.
    let words = argv(&["b", "systemd", "stop", "--type=full"]);
    let _ = crate::run(words, Vec::new(), &es(), &h);
    assert_eq!(h.ran.borrow().last().unwrap(), "systemctl stop radixd");
    // `start` is how the first node is asked for.
    assert_eq!(last(&h, "start"), "systemctl enable --now radixd");

    // The first one runs, or none does: the first.
    let h = pair();
    assert_eq!(last(&h, "restart"), "systemctl restart radixd");
    for unit in ["radixd", "radixd-full", "radixd-validator"] {
        let mut commands = h.commands.borrow_mut();
        commands.insert(is_active(unit), FAILS.into());
    }
    assert_eq!(last(&h, "stop"), "systemctl stop radixd");
    // One that fell and waits for systemd's next try is the running one too.
    let show = "systemctl show -p ActiveState --value radixd-validator";
    let mut commands = h.commands.borrow_mut();
    commands.insert(show.to_owned(), "activating\n".to_owned());
    drop(commands);
    assert_eq!(last(&h, "restart"), "systemctl restart radixd-validator");
}

#[test]
fn the_first_node_is_named_by_its_type_too() {
    let h = pair();
    let _ = systemd_action("b", "start", Some("full"), Vec::new(), &es(), &h);
    assert_eq!(h.ran.borrow()[1], "systemctl enable --now radixd");
}

#[test]
fn a_type_this_machine_does_not_have_is_refused_before_systemctl() {
    let h = host();
    h.files
        .borrow_mut()
        .insert(DEFAULT_CONFIG.to_owned(), Ok(FULL.to_owned()));
    for kind in ["validator", "archive", "../x"] {
        let out = systemd_action("b", "start", Some(kind), Vec::new(), &es(), &h);
        assert_eq!(out.code, exit::CRITICAL);
        assert!(out.stderr.contains(kind), "{out:?}");
    }
    assert!(h.ran.borrow().is_empty());
}

fn status_answer(uptime_seconds: u64, restarts: u64) -> String {
    encode(&radixd_admin_core::Status {
        schema: radixd_admin_core::SCHEMA,
        version: "0.0.1".into(),
        phase: "waiting".into(),
        health: None,
        pid: None,
        restarts,
        uptime_seconds,
        pending_restart: Vec::new(),
    })
}

fn with_config(h: FakeHost) -> FakeHost {
    h.files
        .borrow_mut()
        .insert(DEFAULT_CONFIG.to_owned(), Ok(FULL.to_owned()));
    h
}

#[test]
fn a_service_that_is_not_running_ends_the_wait() {
    let h = with_config(FakeHost::new());
    for step in ["systemctl daemon-reload", "systemctl enable --now radixd"] {
        h.commands.borrow_mut().insert(step.into(), String::new());
    }
    let out = systemd_action("b", "start", None, Vec::new(), &es(), &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(
        out.stderr.contains("journalctl -u radixd -n 50"),
        "{}",
        out.stderr
    );
    assert_eq!(h.paused.get(), START_PAUSE_SECONDS);
}

#[test]
fn a_node_that_stops_while_starting_ends_the_wait() {
    let mut h = with_config(host());
    h.answer = Ok(status_answer(3, 1));
    let out = systemd_action("b", "restart", None, Vec::new(), &es(), &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(
        out.stderr.contains("journalctl -u radixd -n 100"),
        "{}",
        out.stderr
    );
    assert_eq!(h.paused.get(), 0);
    assert_eq!(h.ran.borrow()[0], "systemctl restart radixd");
}

#[test]
fn restarts_from_before_the_wait_do_not_count() {
    let mut h = with_config(host());
    // `start` on a radixd running for an hour: its old restarts are not this start's.
    h.answer = Ok(status_answer(3600, 4));
    let out = systemd_action("b", "start", None, Vec::new(), &es(), &h);
    assert_eq!(out.code, exit::WARNING);
    assert!(out.stderr.contains("journalctl -u radixd"));
    assert_eq!(
        h.paused.get(),
        u64::from(START_CHECKS) * START_PAUSE_SECONDS
    );
}
