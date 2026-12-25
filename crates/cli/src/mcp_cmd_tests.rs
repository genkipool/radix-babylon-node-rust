use radixd_i18n::Lang;
use radixd_mcp::Tools as _;

use super::HostTools;
use crate::AskError;
use crate::tests::{FakeHost, catalog};

const VALIDATOR: &str = "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"validator\"\n[index]\nenabled = true\n";

#[test]
fn config_tool_lists_values_origins_and_warning_codes() {
    let host = FakeHost::of(VALIDATOR);
    let c = catalog(Lang::En);
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    let v = tools.config().unwrap();
    assert_eq!(v["values"]["node_type"]["value"], "validator");
    assert_eq!(v["values"]["node_type"]["origin"], "file");
    assert_eq!(v["values"]["iroh.serve"]["origin"], "default");
    assert_eq!(v["warnings"][0], "validator-index");
    let env = vec![("RADIXD_NETWORK".into(), "mainnet".into())];
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: env,
        catalog: &c,
    };
    assert_eq!(
        tools.config().unwrap()["values"]["network"]["origin"],
        "env"
    );
}

#[test]
fn status_tool_asks_the_service_or_says_why_not() {
    let mut host = FakeHost::of(VALIDATOR);
    let c = catalog(Lang::En);
    host.answer = Ok(r#"{"schema":1,"version":"0","phase":"running","health":"up","pid":1,"restarts":0,"uptime_seconds":1}"#.into());
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    assert_eq!(tools.status().unwrap()["health"], "up");
    host.answer = Err(AskError::NotRunning);
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(tools.status().unwrap_err().contains("not running"));
    host.answer = Ok(r#"{"schema":1,"error":"bad-request"}"#.into());
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(
        tools
            .status()
            .unwrap_err()
            .contains("did not understand the request")
    );
    let tools = HostTools {
        host: &host,
        path: "missing".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(tools.status().unwrap_err().contains("does not exist"));
    assert!(tools.config().is_err());
}

#[test]
fn storage_tool_reads_the_same_facts_as_the_cli_or_says_why_not() {
    let host = FakeHost::of(
        "schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n[java]\nconfig_file = \"/n.config\"\n",
    );
    host.files
        .borrow_mut()
        .insert("/n.config".into(), Ok("db.location=/data\n".into()));
    let c = catalog(Lang::En);
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    let v = tools.storage().unwrap();
    assert_eq!(v["ledger"], "/data");
    assert_eq!(
        v["status_file"],
        "/data/state_manager/history_pruning_status.json"
    );
    assert_eq!(v["pruning"], serde_json::Value::Null);
    let missing = HostTools {
        host: &host,
        path: "/nope.toml".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(missing.storage().unwrap_err().contains("/nope.toml"));
}

#[test]
fn config_set_is_offered_only_where_the_service_can_write_the_file() {
    let host = FakeHost::new();
    let c = catalog(Lang::En);
    let at = |path: &str| HostTools {
        host: &host,
        path: path.into(),
        vars: vec![],
        catalog: &c,
    };
    // Root's file in root's folder, as init lays it out; anything else the service may replace.
    assert!(super::root_only(0, 0, 0o40755));
    assert!(!super::root_only(1000, 0, 0o40755));
    assert!(!super::root_only(0, 1000, 0o40755));
    assert!(!super::root_only(0, 0, 0o40775));
    assert!(!super::root_only(0, 0, 0o40757));
    assert!(at("/no/such/radixd.toml").config_writable());
    let list = radixd_mcp::handle(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        &at("/no/such/radixd.toml"),
    )
    .unwrap();
    assert!(list.contains("\"config_set\""), "{list}");
}

#[test]
fn peers_and_sync_find_the_system_api_whatever_the_health_url_ends_with() {
    const PEERS: &str = r#"{"peers":[{"peer_id":"node_rdx1a","channels":[{"type":"OUT"}]}]}"#;
    const SYNC: &str = r#"{"sync_status":{"current_state_version":5,"target_state_version":7}}"#;
    for health in ["http://h:1/system/health", "http://h:1/system/health/"] {
        let host = FakeHost::of(&format!("{VALIDATOR}[java]\nhealth_url = \"{health}\"\n"));
        host.http
            .borrow_mut()
            .insert("http://h:1/system/peers".into(), PEERS.into());
        host.http
            .borrow_mut()
            .insert("http://h:1/system/network-sync-status".into(), SYNC.into());
        let c = catalog(Lang::En);
        let tools = HostTools {
            host: &host,
            path: "f".into(),
            vars: vec![],
            catalog: &c,
        };
        assert_eq!(tools.peers().unwrap()["peers"], 1, "{health}");
        assert_eq!(tools.sync().unwrap()["versions_behind"], 2, "{health}");
    }
}

#[test]
fn a_bad_line_is_answered_and_the_next_one_still_read() {
    let good = r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
    let max = radixd_mcp::MAX_LINE_BYTES;
    // Cut inside a character, cut in the middle of plain text, and not UTF-8 at all.
    let accents = "\u{f1}".repeat(max);
    let letters = "y".repeat(3 * max);
    let mut input = Vec::new();
    for line in [
        accents.as_bytes(),
        letters.as_bytes(),
        b"\xff{}",
        good.as_bytes(),
    ] {
        input.extend_from_slice(line);
        input.push(b'\n');
    }
    let host = FakeHost::of(VALIDATOR);
    let c = catalog(Lang::En);
    let tools = HostTools {
        host: &host,
        path: "f".into(),
        vars: vec![],
        catalog: &c,
    };
    let mut input = input.as_slice();
    let answers: Vec<String> = std::iter::from_fn(|| super::next_line(&mut input))
        .map(|l| radixd_mcp::handle(&l, &tools).unwrap())
        .collect();
    assert_eq!(answers.len(), 4, "{answers:?}");
    assert!(answers[0].contains("line too long") && answers[1].contains("line too long"));
    assert!(answers[2].contains("-32700"), "{}", answers[2]);
    assert!(answers[3].contains("\"id\":7") && answers[3].contains("result"));
}

#[test]
fn a_line_as_long_as_allowed_is_read_whole_with_or_without_its_end() {
    let max = radixd_mcp::MAX_LINE_BYTES;
    let line = "y".repeat(max);
    for end in ["", "\n"] {
        let text = format!("{line}{end}");
        let mut input = text.as_bytes();
        assert_eq!(super::next_line(&mut input).as_deref(), Some(line.as_str()));
        assert_eq!(super::next_line(&mut input), None);
    }
    let over = format!("{line}y\nnext");
    let mut input = over.as_bytes();
    assert_eq!(super::next_line(&mut input).map(|l| l.len()), Some(max + 1));
    assert_eq!(super::next_line(&mut input).as_deref(), Some("next"));
}
