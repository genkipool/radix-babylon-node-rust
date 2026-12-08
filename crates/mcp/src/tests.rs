use serde_json::{Value, json};

use super::*;

struct Fake {
    running: bool,
}

impl Tools for Fake {
    /// A stopped fake also stands for a service that cannot write its file.
    fn config_writable(&self) -> bool {
        self.running
    }
    fn status(&self) -> Result<Value, String> {
        if self.running {
            Ok(json!({ "schema": 1, "phase": "running", "health": "up" }))
        } else {
            Err("radixd is not running".to_owned())
        }
    }

    fn config(&self) -> Result<Value, String> {
        Ok(
            json!({ "values": { "node_type": { "value": "full", "origin": "file" } }, "warnings": [] }),
        )
    }

    fn storage(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1, "pruning": { "first_kept_version": 7 } }))
    }

    fn doctor(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1, "worst": "ok", "findings": [] }))
    }

    fn sync(&self) -> Result<Value, String> {
        Ok(json!({ "versions_behind": 0 }))
    }
    fn peers(&self) -> Result<Value, String> {
        Ok(json!({ "peers": 3 }))
    }
    fn metrics(&self, prefix: &str) -> Result<Value, String> {
        Ok(json!({ "prefix": prefix }))
    }
    fn act(&self, op: &Operation) -> Result<Value, String> {
        match op {
            Operation::ConfigSet { key, .. } if key == "public_http" => {
                Err("refused: not-root".to_owned())
            }
            other => Ok(json!({ "done": format!("{other:?}") })),
        }
    }
}

fn ask(line: &str) -> Value {
    serde_json::from_str(&handle(line, &Fake { running: true }).unwrap()).unwrap()
}

#[test]
fn initialize_negotiates_an_older_version_and_lists_tools() {
    let r = ask(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    );
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "radix-cli");
    let r = ask(
        r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
    );
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
    let r = ask(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#);
    let names: Vec<&str> = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "node_status",
            "doctor",
            "sync_status",
            "peers",
            "metrics",
            "config_effective",
            "storage_status",
            "node_restart",
            "node_stop",
            "node_start",
            "config_set"
        ]
    );
    for t in r["result"]["tools"].as_array().unwrap() {
        let reads = [
            "node_status",
            "doctor",
            "sync_status",
            "peers",
            "metrics",
            "config_effective",
            "storage_status",
        ]
        .contains(&t["name"].as_str().unwrap());
        assert_eq!(t["annotations"]["readOnlyHint"], reads, "{}", t["name"]);
        assert_eq!(t["annotations"]["destructiveHint"], !reads, "{}", t["name"]);
        assert_eq!(t["inputSchema"]["additionalProperties"], false);
    }
}

#[test]
fn discover_and_per_request_versions_follow_2026_07_28() {
    let r = ask(
        r#"{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
    );
    assert_eq!(r["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(r["result"]["resultType"], "complete");
    assert!(r["result"]["ttlMs"].is_u64());
    let r = ask(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01"}}}"#,
    );
    assert_eq!(r["error"]["code"], -32022);
    assert_eq!(r["error"]["data"]["requested"], "1900-01-01");
    assert_eq!(r["id"], 2);
}

#[test]
fn tools_answer_with_structured_content_or_a_tool_error() {
    let r = ask(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"node_status","arguments":{}}}"#,
    );
    assert_eq!(r["result"]["structuredContent"]["health"], "up");
    assert_eq!(r["result"]["isError"], false);
    let r = ask(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"config_effective"}}"#,
    );
    assert_eq!(
        r["result"]["structuredContent"]["values"]["node_type"]["origin"],
        "file"
    );
    let r =
        ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"storage_status"}}"#);
    assert_eq!(
        r["result"]["structuredContent"]["pruning"]["first_kept_version"],
        7
    );
    let down: Value = serde_json::from_str(
        &handle(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"node_status"}}"#,
            &Fake { running: false },
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(down["result"]["isError"], true);
    let r = ask(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"node_status","arguments":{"x":1}}}"#,
    );
    assert_eq!(r["result"]["isError"], true);
    let r = ask(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"shutdown"}}"#);
    assert_eq!(r["error"]["code"], -32602);
}

#[test]
fn protocol_errors_and_notifications() {
    assert_eq!(ask("{not json")["error"]["code"], -32700);
    assert_eq!(
        ask(r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#)["error"]["code"],
        -32601
    );
    assert_eq!(
        ask(r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#)["result"],
        json!({})
    );
    let fake = Fake { running: true };
    assert_eq!(
        handle(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            &fake
        ),
        None
    );
    assert_eq!(
        handle(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, &fake),
        None
    );
    assert_eq!(handle(r#"{"jsonrpc":"2.0"}"#, &fake), None);
    let long = format!(r#"{{"x":"{}"}}"#, "y".repeat(MAX_LINE_BYTES));
    assert_eq!(ask(&long)["error"]["code"], -32600);
    // The limit itself is allowed; one byte more is not.
    let base = r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
    let at_limit = format!("{base}{}", " ".repeat(MAX_LINE_BYTES - base.len()));
    assert_eq!(ask(&at_limit)["result"], serde_json::json!({}));
    assert_eq!(ask(&format!("{at_limit} "))["error"]["code"], -32600);
}

#[test]
fn config_set_is_listed_by_default() {
    let list = handle(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        &Fake { running: true },
    )
    .unwrap();
    assert!(list.contains("\"config_set\""), "{list}");
    let list = handle(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        &Fake { running: false },
    )
    .unwrap();
    assert!(!list.contains("\"config_set\""), "{list}");
    assert!(list.contains("\"node_start\""), "{list}");
}
