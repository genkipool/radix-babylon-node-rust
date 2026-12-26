use radixd_i18n::Lang;
use radixd_mcp::{Operation, Tools as _};

use super::*;
use crate::AskError;
use crate::mcp_cmd::HostTools;
use crate::tests::{FakeHost, catalog};

const FULL: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n";

fn host(answer: &str) -> FakeHost {
    let mut h = FakeHost::of(FULL);
    h.answer = Ok(answer.to_owned());
    h
}

#[test]
fn each_node_action_asks_the_service_and_says_the_phase() {
    let c = catalog(Lang::En);
    for (action, method, phase) in [
        ("restart", "node_restart", "stopping"),
        ("stop", "node_stop", "stopping"),
        ("start", "node_start", "waiting"),
    ] {
        let h = host(&format!(
            r#"{{"schema":1,"done":"{method}","phase":"{phase}"}}"#
        ));
        let out = node_action(action, "f", vec![], &c, &h);
        assert_eq!(out.code, exit::OK, "{action}");
        assert!(out.stdout.contains(phase), "{}", out.stdout);
        assert_eq!(*h.ran.borrow(), [format!(r#"ask {{"method":"{method}"}}"#)]);
    }
}

#[test]
fn a_refusal_or_a_silent_service_is_critical_and_explained() {
    let c = catalog(Lang::En);
    let h = host(r#"{"schema":1,"error":"no-audit"}"#);
    let out = node_action("stop", "f", vec![], &c, &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("audit record"), "{}", out.stderr);
    let h = host(r#"{"schema":1,"error":"something-new"}"#);
    let out = node_action("stop", "f", vec![], &c, &h);
    assert!(out.stderr.contains("something-new"), "{}", out.stderr);
    let mut h = FakeHost::of(FULL);
    h.answer = Err(AskError::NotRunning);
    let out = node_action("start", "f", vec![], &c, &h);
    assert_eq!(out.code, exit::CRITICAL);
    assert!(out.stderr.contains("not running"), "{}", out.stderr);
    let h = FakeHost::of("not toml [");
    assert_eq!(
        node_action("start", "f", vec![], &c, &h).code,
        exit::CRITICAL
    );
}

#[test]
fn every_refusal_code_has_a_sentence_in_each_language() {
    for lang in [Lang::En, Lang::Es] {
        let c = catalog(lang);
        for code in [
            "not-root",
            "no-audit",
            "config-refused",
            "config-read",
            "config-write",
            "config-hidden",
            "config-syntax",
            "bad-request",
            "too-long",
        ] {
            let text = refusal_text(code, Some("why"), &c);
            assert!(!text.contains("admin-refused"), "{code}: {text}");
            assert!(!text.contains(code), "{code}: {text}");
            let with_the_reason = ["config-read", "config-write", "config-syntax"].contains(&code);
            assert_eq!(text.contains("why"), with_the_reason, "{code}: {text}");
        }
    }
}

#[test]
fn the_mcp_actions_go_through_the_same_core() {
    let c = catalog(Lang::En);
    let h = host(
        r#"{"schema":1,"done":"config_set","phase":"running","pending_restart":["java.dist_dir"]}"#,
    );
    let tools = HostTools {
        host: &h,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    let v = tools
        .act(&Operation::ConfigSet {
            key: "metrics.enabled".into(),
            value: "false".into(),
        })
        .unwrap();
    assert_eq!(v["pending_restart"][0], "java.dist_dir");
    for op in [Operation::Restart, Operation::Stop, Operation::Start] {
        tools.act(&op).unwrap();
    }
    assert_eq!(
        *h.ran.borrow(),
        [
            r#"ask {"method":"config_set","key":"metrics.enabled","value":"false"}"#,
            r#"ask {"method":"node_restart"}"#,
            r#"ask {"method":"node_stop"}"#,
            r#"ask {"method":"node_start"}"#,
        ]
    );
    let h = host(r#"{"schema":1,"error":"not-root"}"#);
    let tools = HostTools {
        host: &h,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    let why = tools.act(&Operation::Stop).unwrap_err();
    assert!(why.contains("root"), "{why}");
}

#[test]
fn the_doctor_tool_gives_the_findings_or_why_not() {
    let c = catalog(Lang::En);
    let h = FakeHost::of(FULL);
    let tools = HostTools {
        host: &h,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    let v = tools.doctor().unwrap();
    assert_eq!(v["schema"], 1);
    assert!(v["findings"].as_array().is_some_and(|f| !f.is_empty()));
    let h = FakeHost::of("not toml [");
    let tools = HostTools {
        host: &h,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(tools.doctor().unwrap_err().contains("TOML"));
}

#[test]
fn the_node_command_takes_an_action_and_an_optional_file() {
    let c = catalog(Lang::En);
    let h = host(r#"{"schema":1,"done":"node_stop","phase":"stopping"}"#);
    // Without a file it reads the default one.
    let out = node_command("radix-cli", &["stop"], vec![], &c, &h);
    assert!(out.stderr.contains(crate::DEFAULT_CONFIG), "{}", out.stderr);
    assert_eq!(
        node_command("radix-cli", &["stop", "f"], vec![], &c, &h).code,
        exit::OK
    );
    for bad in [&[][..], &["pause"][..], &["stop", "a", "b"][..]] {
        let out = node_command("radix-cli", bad, vec![], &c, &h);
        assert_eq!(out.code, exit::USAGE, "{bad:?}");
        assert!(
            out.stderr.contains("node restart|stop|start"),
            "{}",
            out.stderr
        );
    }
}

const WITH_URLS: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\nhealth_url = \"http://n:3334/system/health\"\nconfig_file = \"node.config\"\n";

#[test]
fn the_read_tools_summarise_the_node_s_own_apis() {
    let c = catalog(Lang::En);
    let h = FakeHost::of(WITH_URLS);
    h.files.borrow_mut().insert(
        "node.config".into(),
        Ok("api.prometheus.port=4337\n".into()),
    );
    let tools = HostTools {
        host: &h,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    // Nothing answers yet: each says where it looked.
    for why in [
        tools.sync().unwrap_err(),
        tools.peers().unwrap_err(),
        tools.metrics("").unwrap_err(),
    ] {
        assert!(why.contains("did not answer"), "{why}");
    }
    let mut http = h.http.borrow_mut();
    http.insert(
        "http://n:3334/system/network-sync-status".into(),
        r#"{"sync_status":{"current_state_version":5,"target_state_version":8}}"#.into(),
    );
    http.insert(
        "http://n:3334/system/health".into(),
        r#"{"status":"SYNCING"}"#.into(),
    );
    http.insert(
        "http://n:3334/system/peers".into(),
        r#"{"peers":[{"channels":[{"type":"IN"}]}]}"#.into(),
    );
    http.insert(
        "http://127.0.0.1:4337/prometheus/metrics".into(),
        "rn_a 1\njvm_b 2\n".into(),
    );
    drop(http);
    assert_eq!(tools.sync().unwrap()["versions_behind"], 3);
    assert_eq!(tools.peers().unwrap()["inbound_channels"], 1);
    let m = tools.metrics("rn_").unwrap();
    assert_eq!(m["samples"].as_object().unwrap().len(), 1, "{m}");
    let bad = FakeHost::of("not toml [");
    let tools = HostTools {
        host: &bad,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(tools.sync().is_err() && tools.peers().is_err() && tools.metrics("").is_err());
}
