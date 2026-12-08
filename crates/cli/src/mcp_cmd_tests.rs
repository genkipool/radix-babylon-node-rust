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
    assert_eq!(v["status_file"], "/data/history_pruning_status.json");
    assert_eq!(v["pruning"], serde_json::Value::Null);
    let missing = HostTools {
        host: &host,
        path: "/nope.toml".into(),
        vars: vec![],
        catalog: &c,
    };
    assert!(missing.storage().unwrap_err().contains("/nope.toml"));
}
