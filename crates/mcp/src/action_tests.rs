//! The operation tools: what reaches the service, and what does not.

use std::cell::RefCell;

use serde_json::{Value, json};

use super::*;

#[derive(Default)]
struct Recorder {
    asked: RefCell<Vec<Operation>>,
}

impl Tools for Recorder {
    fn config_writable(&self) -> bool {
        true
    }
    fn status(&self) -> Result<Value, String> {
        Ok(json!({}))
    }
    fn config(&self) -> Result<Value, String> {
        Ok(json!({}))
    }
    fn storage(&self) -> Result<Value, String> {
        Ok(json!({}))
    }
    fn doctor(&self) -> Result<Value, String> {
        Ok(json!({ "worst": "warning" }))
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
        self.asked.borrow_mut().push(op.clone());
        match op {
            Operation::ConfigSet { key, .. } if key == "public_http" => {
                Err("refused: not-root".to_owned())
            }
            _ => Ok(json!({ "done": "yes" })),
        }
    }
}

fn call(tools: &Recorder, name: &str, args: &Value) -> Value {
    let line = json!({
        "jsonrpc": "2.0", "id": 9, "method": "tools/call",
        "params": { "name": name, "arguments": args },
    });
    serde_json::from_str(&handle(&line.to_string(), tools).unwrap()).unwrap()
}

#[test]
fn each_action_tool_asks_the_service_once() {
    let r = Recorder::default();
    for name in ["node_restart", "node_stop", "node_start"] {
        let answer = call(&r, name, &json!({}));
        assert_eq!(answer["result"]["isError"], false, "{name}");
    }
    let answer = call(
        &r,
        "config_set",
        &json!({ "key": "metrics.enabled", "value": "false" }),
    );
    assert_eq!(answer["result"]["structuredContent"]["done"], "yes");
    assert_eq!(
        *r.asked.borrow(),
        [
            Operation::Restart,
            Operation::Stop,
            Operation::Start,
            Operation::ConfigSet {
                key: "metrics.enabled".to_owned(),
                value: "false".to_owned()
            }
        ]
    );
    let answer = call(&r, "doctor", &json!({}));
    assert_eq!(answer["result"]["structuredContent"]["worst"], "warning");
}

#[test]
fn a_refusal_from_the_service_is_a_tool_error() {
    let r = Recorder::default();
    let answer = call(
        &r,
        "config_set",
        &json!({ "key": "public_http", "value": "true" }),
    );
    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(answer["result"]["content"][0]["text"], "refused: not-root");
}

#[test]
fn malformed_arguments_never_reach_the_service() {
    let r = Recorder::default();
    let long = "x".repeat(MAX_ARGUMENT_BYTES + 1);
    for args in [
        json!({ "key": "metrics.enabled" }),
        json!({ "key": "metrics.enabled", "value": false }),
        json!({ "key": "metrics.enabled", "value": "false", "extra": "1" }),
        json!({ "key": long, "value": "1" }),
        json!({ "key": "a", "value": long }),
        json!("key=value"),
        json!({}),
    ] {
        let answer = call(&r, "config_set", &args);
        assert_eq!(answer["result"]["isError"], true, "{args}");
    }
    for name in ["node_restart", "node_stop", "node_start", "doctor"] {
        let answer = call(&r, name, &json!({ "x": 1 }));
        assert_eq!(answer["result"]["isError"], true, "{name}");
    }
    assert!(r.asked.borrow().is_empty());
}

#[test]
fn the_read_tools_reach_the_node_and_metrics_takes_only_a_prefix() {
    let r = Recorder::default();
    let got = |name: &str, args: &Value| call(&r, name, args)["result"].clone();
    assert_eq!(
        got("sync_status", &json!({}))["structuredContent"]["versions_behind"],
        0
    );
    assert_eq!(got("peers", &json!({}))["structuredContent"]["peers"], 3);
    assert_eq!(
        got("metrics", &json!({}))["structuredContent"]["prefix"],
        ""
    );
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"metrics"}}"#;
    let v: Value = serde_json::from_str(&handle(line, &r).unwrap()).unwrap();
    assert_eq!(v["result"]["structuredContent"]["prefix"], "");
    let v = got("metrics", &json!({ "prefix": "rn_bft_" }));
    assert_eq!(v["structuredContent"]["prefix"], "rn_bft_");
    for bad in [
        json!({ "prefix": 1 }),
        json!({ "prefix": "a", "x": 1 }),
        json!({ "other": "a" }),
        json!({ "prefix": "p".repeat(MAX_PREFIX_BYTES + 1) }),
        json!("rn_"),
    ] {
        assert_eq!(got("metrics", &bad)["isError"], true, "{bad}");
    }
    for name in ["sync_status", "peers"] {
        assert_eq!(got(name, &json!({ "x": 1 }))["isError"], true, "{name}");
    }
}

#[test]
fn a_service_that_can_write_its_file_is_offered_config_set() {
    let tools = Recorder::default();
    assert!(tools.config_writable());
    let list = handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#, &tools).unwrap();
    assert!(list.contains("\"config_set\""), "{list}");
}
