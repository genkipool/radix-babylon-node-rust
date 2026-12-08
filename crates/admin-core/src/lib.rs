//! The administration core shared by the CLI and (later) MCP (plan §3.1, §3.7, F1-6).
//!
//! Pure: requests and answers are values, encoded as one JSON object per line. The service end
//! (`radixd run`) and the client end (`radix-cli`) only move bytes over the local Unix
//! socket, which is 0600 and never on the network.
//!
//! Versioned: every answer carries `schema`, and `--json` output is exactly the answer, so a
//! script can rely on its fields.
#![deny(clippy::pedantic)]

mod metrics;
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
}

/// The state `status` shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// Answer schema.
    pub schema: u32,
    /// `radixd`'s own version.
    pub version: String,
    /// `waiting`, `booting`, `running`, `stopping` or `stopped`.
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
    /// A stable code: `bad-request` or `too-long`.
    pub error: String,
}

/// How healthy the node is, for exit codes: 0 healthy, 1 warning, 2 critical (plan §3.1).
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
        ("running", Some("out_of_sync" | "unreachable")) | ("stopped" | "stopping", _) => {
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
    // serde ignores `deny_unknown_fields` on the unit variants of a tagged enum, so the shape is
    // checked by hand: exactly one key, `method`.
    let value: serde_json::Value =
        serde_json::from_str(line.trim()).map_err(|_| refuse_with("bad-request"))?;
    let only_method = value
        .as_object()
        .is_some_and(|o| o.len() == 1 && o.contains_key("method"));
    if !only_method {
        return Err(refuse_with("bad-request"));
    }
    serde_json::from_value(value).map_err(|_| refuse_with("bad-request"))
}

fn refuse_with(code: &str) -> Refusal {
    Refusal {
        schema: SCHEMA,
        error: code.to_owned(),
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

#[cfg(test)]
mod tests;
