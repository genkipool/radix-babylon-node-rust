//! `radix-cli mcp`: the node's MCP server over stdio (plan §3.7, F1-6).
//!
//! Pure: one JSON-RPC line in, at most one line out; what the tools read comes from a [`Tools`]
//! implementation the binary provides. Only read tools exist in F1; operation tools come with
//! their approval tiers later (§3.7).
//!
//! Two generations of the protocol are served, so older and newer clients both work:
//! - up to 2025-11-25: `initialize` negotiates the version once;
//! - 2026-07-28: `server/discover`, and each request carries its version in `_meta`.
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

const INSTRUCTIONS: &str = "Read-only view of a Radix node run by radixd: use node_status for \
health, restarts and phase, config_effective for every setting with its origin, and \
storage_status for the ledger's free space and how far history pruning has got.";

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
        "tools/list" => result(&id, &tools_list()),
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

fn tools_list() -> Value {
    let read_only =
        json!({ "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false });
    json!({
        "resultType": "complete",
        "tools": [
            {
                "name": "node_status",
                "description": "Phase, health, process id, restarts and uptime of the node radixd runs.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": read_only,
            },
            {
                "name": "config_effective",
                "description": "Every radixd.toml setting after defaults, with where each value comes from, and the warnings the configuration deserves.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": read_only,
            },
            {
                "name": "storage_status",
                "description": "Where the ledger is, its free space, and the node's history pruning: versions kept, the permitted and window limits, and the last run.",
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": read_only,
            }
        ],
        "ttlMs": 0,
        "cacheScope": "private",
    })
}

fn call(id: &Value, params: &Value, tools: &dyn Tools) -> String {
    let name = params.get("name").and_then(Value::as_str);
    let args_empty = params
        .get("arguments")
        .is_none_or(|a| a.as_object().is_some_and(serde_json::Map::is_empty));
    let outcome = match (name, args_empty) {
        (Some("node_status"), true) => tools.status(),
        (Some("config_effective"), true) => tools.config(),
        (Some("storage_status"), true) => tools.storage(),
        (Some("node_status" | "config_effective" | "storage_status"), false) => {
            Err("this tool takes no arguments".to_owned())
        }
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fuzz_tests;
