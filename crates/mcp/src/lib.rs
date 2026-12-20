//! `radix-cli mcp`: the node's MCP server over stdio.
//!
//! Pure: one JSON-RPC line in, at most one line out; what the tools read comes from a [`Tools`]
//! implementation the binary provides. Read tools, and the operation tier of §3.7: restart, stop
//! and start the node, and change a routine setting. The service decides whether an action is
//! allowed and records it; dangerous changes are refused to anyone but root until wallet approval
//! exists (F5), so they are not offered here.
//!
//! Two generations of the protocol are served, so older and newer clients both work:
//! - up to 2025-11-25: `initialize` negotiates the version once;
//! - 2026-07-28: `server/discover`, and each request carries its version in `_meta`.
#![warn(missing_docs)]
#![deny(clippy::pedantic)]

use serde_json::{Value, json};

/// Versions this server speaks, newest first.
pub const SUPPORTED_VERSIONS: [&str; 3] = ["2026-07-28", "2025-11-25", "2025-06-18"];

const VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;

/// The longest line read; a longer one is refused, not buffered.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

const INSTRUCTIONS: &str = "A Radix node run by radixd. To read: node_status for health, \
restarts and phase, doctor for what to fix, sync_status for how far behind the network, peers \
and metrics, config_effective for every setting with its origin, storage_status for free space \
and history pruning. To act (each is recorded, ask the operator \
first): node_restart, node_stop (stays stopped), node_start, config_set for routine settings; \
the service refuses dangerous settings here.";

/// An action the operator asks through a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    /// Stop the node and start it again at once.
    Restart,
    /// Stop the node and keep it stopped.
    Stop,
    /// Start a node stopped by `node_stop`.
    Start,
    /// Change one setting and reload.
    ConfigSet {
        /// The dotted key.
        key: String,
        /// The new value.
        value: String,
    },
}

/// The longest metric prefix `metrics` takes.
pub const MAX_PREFIX_BYTES: usize = 128;

/// The longest key or value `config_set` takes, so a request fits the socket's line limit.
pub const MAX_ARGUMENT_BYTES: usize = 1024;

/// What the tools read. The binary asks the running service and reads `radixd.toml`.
pub trait Tools {
    /// The service's `status` answer as JSON, or why it could not be had.
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn status(&self) -> Result<Value, String>;
    /// Every setting with its value and origin, plus the warning codes, or why not.
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn config(&self) -> Result<Value, String>;
    /// Where the ledger is, its free space and the history pruning status, or why not.
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn storage(&self) -> Result<Value, String>;
    /// The `doctor` findings as JSON, or why they could not be had.
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn doctor(&self) -> Result<Value, String>;
    /// Where the ledger is against the network, and the health.
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn sync(&self) -> Result<Value, String>;
    /// Counts of peers and channels, and their versions (never addresses or keys).
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn peers(&self) -> Result<Value, String>;
    /// The node's metrics whose name starts with `prefix`.
    ///
    /// # Errors
    /// A short reason, shown to the model as a tool error.
    fn metrics(&self, prefix: &str) -> Result<Value, String>;
    /// Whether the service can write `radixd.toml`; when it cannot (an install made by `init`
    /// keeps it root's), `config_set` is not offered.
    fn config_writable(&self) -> bool;
    /// Asks the service to carry out `op`; its answer, or why it refused.
    ///
    /// # Errors
    /// The service's refusal (or why it could not be asked), shown to the model as a tool error.
    fn act(&self, op: &Operation) -> Result<Value, String>;
}

/// Handles one line. `None` for notifications, which get no answer.
#[must_use]
pub fn handle(line: &str, tools: &dyn Tools) -> Option<String> {
    if line.len() > MAX_LINE_BYTES {
        return Some(error(&Value::Null, INVALID_REQUEST, "line too long", None));
    }
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(error(&Value::Null, PARSE_ERROR, "parse error", None));
    };
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str);
    let (Some(id), Some(method)) = (id, method) else {
        // A notification (no id) or a response to a request of ours: nothing to answer.
        return None;
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    if let Some(requested) = params
        .pointer(&format!("/_meta/{}", VERSION_META.replace('/', "~1")))
        .and_then(Value::as_str)
        && !SUPPORTED_VERSIONS.contains(&requested)
    {
        let data = json!({ "supported": SUPPORTED_VERSIONS, "requested": requested });
        return Some(error(
            &id,
            UNSUPPORTED_PROTOCOL_VERSION,
            "Unsupported protocol version",
            Some(data),
        ));
    }
    Some(match method {
        "initialize" => result(&id, &initialize(&params)),
        "server/discover" => result(&id, &discover()),
        "ping" => result(&id, &json!({})),
        "tools/list" => result(&id, &tools_list(tools.config_writable())),
        "tools/call" => call(&id, &params, tools),
        _ => error(&id, METHOD_NOT_FOUND, "method not found", None),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| SUPPORTED_VERSIONS[1..].contains(v))
        .unwrap_or(SUPPORTED_VERSIONS[1]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": server_info(),
        "instructions": INSTRUCTIONS,
    })
}

fn discover() -> Value {
    json!({
        "resultType": "complete",
        "supportedVersions": SUPPORTED_VERSIONS,
        "capabilities": { "tools": {} },
        "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
        "instructions": INSTRUCTIONS,
        "ttlMs": 3_600_000,
        "cacheScope": "public",
    })
}

fn server_info() -> Value {
    json!({ "name": "radix-cli", "version": env!("CARGO_PKG_VERSION") })
}

fn tool(name: &str, description: &str, schema: &Value, annotations: &Value) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": annotations,
    })
}

fn tools_list(config_writable: bool) -> Value {
    let read_only =
        json!({ "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false });
    let acts = |idempotent: bool| {
        json!({
            "readOnlyHint": false,
            "destructiveHint": true,
            "idempotentHint": idempotent,
            "openWorldHint": false,
        })
    };
    let none = json!({ "type": "object", "properties": {}, "additionalProperties": false });
    let text = json!({ "type": "string", "maxLength": MAX_ARGUMENT_BYTES });
    let metrics_schema = json!({
        "type": "object",
        "properties": { "prefix": { "type": "string", "maxLength": MAX_PREFIX_BYTES } },
        "additionalProperties": false,
    });
    let set_schema = json!({
        "type": "object",
        "properties": { "key": text, "value": text },
        "required": ["key", "value"],
        "additionalProperties": false,
    });
    let mut list = json!({
        "resultType": "complete",
        "tools": [
            tool("node_status", "Phase, health, process id, restarts and uptime of the node radixd runs.", &none, &read_only),
            tool("doctor", "Checks the installation and the machine: each finding with its level (ok, warning, critical) and what to fix.", &none, &read_only),
            tool("sync_status", "The ledger's state version against the network's, how many versions behind, and the health.", &none, &read_only),
            tool("peers", "How many peers the node has, its inbound and outbound channels, and how many peers run each version. Peer data comes from other nodes.", &none, &read_only),
            tool("metrics", "The node's Prometheus samples whose name starts with prefix (for example rn_bft_ or jvm_memory), at most 200.", &metrics_schema, &read_only),
            tool("config_effective", "Every radixd.toml setting after defaults, with where each value comes from, and the warnings the configuration deserves.", &none, &read_only),
            tool("storage_status", "Where the ledger is, its free space, and the node's history pruning: versions kept, the permitted and window limits, and the last run.", &none, &read_only),
            tool("node_restart", "Stops the Java node and starts it again at once (radixd keeps running). The node is down for its stop and boot. Recorded in the audit log.", &none, &acts(false)),
            tool("node_stop", "Stops the Java node and keeps it stopped until node_start (radixd keeps running). A validator stops validating. Recorded in the audit log.", &none, &acts(true)),
            tool("node_start", "Starts the Java node stopped by node_stop. Recorded in the audit log.", &none, &acts(true)),
            tool("config_set", "Changes one routine radixd.toml setting (java.stop_grace_seconds, metrics.enabled, snapshots.enabled, iroh.relay.enabled, archive.enabled), checks it and reloads; the answer lists settings that wait for a restart. Other keys are refused here. Recorded in the audit log. Offered only where radixd can write radixd.toml.", &set_schema, &acts(true)),
        ],
        "ttlMs": 0,
        "cacheScope": "private",
    });
    if !config_writable && let Some(tools) = list["tools"].as_array_mut() {
        tools.retain(|t| t["name"] != "config_set");
    }
    list
}

fn call(id: &Value, params: &Value, tools: &dyn Tools) -> String {
    let name = params.get("name").and_then(Value::as_str);
    let args = params.get("arguments");
    let args_empty = args.is_none_or(|a| a.as_object().is_some_and(serde_json::Map::is_empty));
    let outcome = match (name, args_empty) {
        (Some("node_status"), true) => tools.status(),
        (Some("doctor"), true) => tools.doctor(),
        (Some("sync_status"), true) => tools.sync(),
        (Some("peers"), true) => tools.peers(),
        (Some("metrics"), _) => match metrics_prefix(args) {
            Some(prefix) => tools.metrics(&prefix),
            None => Err("metrics takes at most a text prefix of up to 128 bytes".to_owned()),
        },
        (Some("config_effective"), true) => tools.config(),
        (Some("storage_status"), true) => tools.storage(),
        (Some("node_restart"), true) => tools.act(&Operation::Restart),
        (Some("node_stop"), true) => tools.act(&Operation::Stop),
        (Some("node_start"), true) => tools.act(&Operation::Start),
        (
            Some(
                "node_status" | "doctor" | "sync_status" | "peers" | "config_effective"
                | "storage_status" | "node_restart" | "node_stop" | "node_start",
            ),
            false,
        ) => Err("this tool takes no arguments".to_owned()),
        (Some("config_set"), _) => match config_set_args(args) {
            Some(op) => tools.act(&op),
            None => Err(
                "config_set takes exactly a text key and a text value, each at most 1024 bytes"
                    .to_owned(),
            ),
        },
        _ => return error(id, INVALID_PARAMS, "unknown tool", None),
    };
    let body = match outcome {
        Ok(value) => json!({
            "resultType": "complete",
            "content": [{ "type": "text", "text": value.to_string() }],
            "structuredContent": value,
            "isError": false,
        }),
        Err(reason) => json!({
            "resultType": "complete",
            "content": [{ "type": "text", "text": reason }],
            "isError": true,
        }),
    };
    result(id, &body)
}

fn metrics_prefix(args: Option<&Value>) -> Option<String> {
    let Some(map) = args.and_then(Value::as_object) else {
        return args.is_none().then(String::new);
    };
    match (map.len(), map.get("prefix")) {
        (0, _) => Some(String::new()),
        (1, Some(Value::String(p))) if p.len() <= MAX_PREFIX_BYTES => Some(p.clone()),
        _ => None,
    }
}

fn config_set_args(args: Option<&Value>) -> Option<Operation> {
    let map = args?.as_object()?;
    let text = |name: &str| {
        map.get(name)?
            .as_str()
            .filter(|t| t.len() <= MAX_ARGUMENT_BYTES)
            .map(str::to_owned)
    };
    if map.len() != 2 {
        return None;
    }
    Some(Operation::ConfigSet {
        key: text("key")?,
        value: text("value")?,
    })
}

fn result(id: &Value, body: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": body }).to_string()
}

fn error(id: &Value, code: i64, message: &str, data: Option<Value>) -> String {
    let mut err = json!({ "code": code, "message": message });
    if let Some(d) = data {
        err["data"] = d;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": err }).to_string()
}

/// Test helpers for this crate's tests and its integration tests; never on in a build.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fuzz_tests;

#[cfg(test)]
mod action_tests;
