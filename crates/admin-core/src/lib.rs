//! The administration core shared by the CLI and MCP.
//!
//! Pure: requests and answers are values, encoded as one JSON object per line. The service end
//! (`radixd run`) and the client end (`radix-cli`) only move bytes over the local Unix
//! socket, which is 0600 and never on the network.
//!
//! Versioned: every answer carries `schema`, and `--json` output is exactly the answer, so a
//! script can rely on its fields.
#![warn(missing_docs)]
#![deny(clippy::pedantic)]

mod host;
mod metrics;
pub use host::HostRule;
pub use metrics::{PROMETHEUS_CONTENT_TYPE, prometheus_text};

use radixd_supervisor::{Health, Phase};
use serde::{Deserialize, Serialize};

/// The schema version of every answer.
pub const SCHEMA: u32 = 1;

/// The longest request line the service reads, so a client cannot make it buffer without end.
pub const MAX_REQUEST_BYTES: usize = 4096;

/// What a client asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Request {
    /// One screen of state.
    Status,
    /// Stop the node and start it again at once.
    NodeRestart,
    /// Stop the node and keep it stopped; `radixd` keeps running.
    NodeStop,
    /// Start a node stopped by `node_stop`.
    NodeStart,
    /// Change one `radixd.toml` setting and reload. The service decides from the key whether the
    /// caller may.
    ConfigSet {
        /// The dotted key.
        key: String,
        /// The new value, as `config set` takes it.
        value: String,
    },
}

impl Request {
    /// The request's method name, as the audit record writes it.
    #[must_use]
    pub fn method(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::NodeRestart => "node_restart",
            Self::NodeStop => "node_stop",
            Self::NodeStart => "node_start",
            Self::ConfigSet { .. } => "config_set",
        }
    }

    /// Whether the request changes something (and so is recorded).
    #[must_use]
    pub fn is_action(&self) -> bool {
        !matches!(self, Self::Status)
    }
}

/// An action carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Done {
    /// Answer schema.
    pub schema: u32,
    /// The method carried out.
    pub done: String,
    /// The phase right after it, as `status` names it.
    pub phase: String,
    /// For `config_set`: settings changed that only a restart applies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_restart: Vec<String>,
}

/// The state `status` shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// Answer schema.
    pub schema: u32,
    /// `radixd`'s own version.
    pub version: String,
    /// `waiting`, `booting`, `running`, `stopping`, `held` (stopped by the operator) or `stopped`.
    pub phase: String,
    /// The node's last health answer: `up`, `syncing`, `out_of_sync`, `booting_pre_genesis`,
    /// `unknown`, `unreachable`, or absent before the first probe.
    pub health: Option<String>,
    /// The Java node's process id, when it runs.
    pub pid: Option<u32>,
    /// Restarts since `radixd` started.
    pub restarts: u64,
    /// Seconds since `radixd` started.
    pub uptime_seconds: u64,
    /// Settings changed in the file (and reloaded) that only a restart applies, as dotted keys.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_restart: Vec<String>,
}

/// A refused request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    /// Answer schema.
    pub schema: u32,
    /// A stable code: `bad-request`, `too-long`, `not-root` (a dangerous change from anyone but
    /// root), `no-audit` (the action could not be recorded), `config-refused` (the file or the
    /// new value), `config-syntax` (the file itself is not valid TOML), `config-read` or
    /// `config-write` (the file could not be read or written) or `config-hidden` (an environment
    /// variable overrides the key, so the change would do nothing).
    pub error: String,
    /// What the system said, in the service's words, when that is what stopped it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// How healthy the node is, for exit codes: 0 healthy, 1 warning, 2 critical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    /// Running and `UP`.
    Healthy = 0,
    /// Booting, syncing, restarting: works, but deserves a look.
    Warning = 1,
    /// Not running, out of sync or not answering after being up.
    Critical = 2,
}

/// The phase as `status` names it.
#[must_use]
pub fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::Waiting { .. } => "waiting",
        Phase::Booting => "booting",
        Phase::Running { .. } => "running",
        Phase::Stopping { .. } => "stopping",
        Phase::Held => "held",
        Phase::Stopped => "stopped",
    }
}

/// The health as `status` names it.
#[must_use]
pub fn health_name(health: Health) -> &'static str {
    match health {
        Health::Up => "up",
        Health::Syncing => "syncing",
        Health::OutOfSync => "out_of_sync",
        Health::BootingPreGenesis => "booting_pre_genesis",
        Health::Unknown => "unknown",
        Health::Unreachable => "unreachable",
    }
}

/// The verdict for a status.
#[must_use]
pub fn verdict(status: &Status) -> Verdict {
    match (status.phase.as_str(), status.health.as_deref()) {
        ("running", Some("up")) if status.pending_restart.is_empty() => Verdict::Healthy,
        ("running", Some("out_of_sync" | "unreachable")) | ("stopped" | "stopping" | "held", _) => {
            Verdict::Critical
        }
        _ => Verdict::Warning,
    }
}

/// Reads one request line. Anything else is a [`Refusal`], never a panic.
///
/// # Errors
/// The refusal to send back.
pub fn parse_request(line: &str) -> Result<Request, Refusal> {
    if line.len() > MAX_REQUEST_BYTES {
        return Err(refuse_with("too-long"));
    }
    // serde ignores `deny_unknown_fields` on the variants of a tagged enum, so the shape is
    // checked by hand: `method`, plus `key` and `value` for `config_set` only.
    let value: serde_json::Value =
        serde_json::from_str(line.trim()).map_err(|_| refuse_with("bad-request"))?;
    let request: Request =
        serde_json::from_value(value.clone()).map_err(|_| refuse_with("bad-request"))?;
    let fields = if matches!(request, Request::ConfigSet { .. }) {
        3
    } else {
        1
    };
    if value.as_object().map(serde_json::Map::len) != Some(fields) {
        return Err(refuse_with("bad-request"));
    }
    Ok(request)
}

/// A refusal with its stable code.
#[must_use]
pub fn refuse_with(code: &str) -> Refusal {
    Refusal {
        schema: SCHEMA,
        error: code.to_owned(),
        reason: None,
    }
}

/// A refusal because of something the system said.
#[must_use]
pub fn refuse_because(code: &str, reason: String) -> Refusal {
    Refusal {
        reason: Some(reason),
        ..refuse_with(code)
    }
}

/// One answer line (without the newline).
#[must_use]
pub fn encode<T: Serialize>(answer: &T) -> String {
    // The answer types are plain structs of strings and numbers: encoding them cannot fail, and
    // an empty line would read as `bad-answer` on the client rather than as a crash here.
    serde_json::to_string(answer).unwrap_or_default()
}

/// Reads a `status` answer line.
///
/// # Errors
/// The refusal code when the service refused, or `bad-answer` when the line is neither.
pub fn parse_status(line: &str) -> Result<Status, String> {
    serde_json::from_str::<Status>(line).map_err(|_| {
        serde_json::from_str::<Refusal>(line).map_or_else(|_| "bad-answer".to_owned(), |r| r.error)
    })
}

/// Reads the answer to an action.
///
/// # Errors
/// The refusal when the service refused, or a `bad-answer` one when the line is neither.
pub fn parse_done(line: &str) -> Result<Done, Refusal> {
    serde_json::from_str::<Done>(line)
        .map_err(|_| serde_json::from_str(line).unwrap_or_else(|_| refuse_with("bad-answer")))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod action_tests;

#[cfg(test)]
mod fuzz_tests;
