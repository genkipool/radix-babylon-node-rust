//! `storage status [--json] [file]`: where the ledger is, how much room it has, and how far the
//! node's history pruning has got. Read-only. The pruning part comes from the
//! status file the node's pruner writes after every run, next to its permission file.

use std::ffi::OsString;

use radixd_i18n::{Arg, Catalog};
use serde_json::{Value, json};

use crate::host::Host;
use crate::node_config::{NodeConfig, read_properties};
use crate::units::whole_gigabytes;
use crate::{DEFAULT_CONFIG, Outcome, exit, line, load_config};

/// The status file's name, next to the permission file (the node's `history_pruner.rs`).
const STATUS_FILE: &str = "history_pruning_status.json";
/// The variable that moves the permission file, and with it the status file.
const ALLOWED_FILE_VAR: &str = "RADIXDLT_HISTORY_PRUNING_ALLOWED_FILE";
/// A pruner runs every minute by default: older than this, it has stopped.
const STALE_SECONDS: u64 = 15 * 60;

/// What `storage status` found.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Storage {
    pub(crate) ledger: Option<String>,
    pub(crate) free_bytes: Option<u64>,
    pub(crate) status_file: Option<String>,
    /// The pruner's own status, as it wrote it; `None` when there is none.
    pub(crate) pruning: Option<Value>,
    pub(crate) now_unix: u64,
}

/// Where the pruner writes its status: next to the permission file named in the environment
/// file, else in the node's own database directory.
pub(crate) fn status_file(database: Option<&str>, environment: Option<&str>) -> Option<String> {
    let moved = environment.and_then(|text| {
        text.lines().find_map(|l| {
            let value = l.trim().strip_prefix(ALLOWED_FILE_VAR)?.strip_prefix('=')?;
            let value = value.trim().trim_matches('"');
            let dir = std::path::Path::new(value).parent()?.to_str()?;
            (!dir.is_empty()).then(|| format!("{dir}/{STATUS_FILE}"))
        })
    });
    moved.or_else(|| database.map(|d| format!("{}/{STATUS_FILE}", d.trim_end_matches('/'))))
}

/// Gathers the facts, or the refusal when the configuration cannot be read.
pub(crate) fn gather(
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<Storage, Outcome> {
    let checked = load_config(path, vars, catalog, &|p| host.read(p))?;
    let java = &checked.config.java;
    let read = |p: Option<&str>| p.and_then(|p| host.read(p).ok());
    let node = read(java.config_file()).map(|t| read_properties(&t));
    let database = node.as_ref().and_then(NodeConfig::state_manager_dir);
    let ledger = node.and_then(|n| n.db_location);
    let environment = read(java.environment_file());
    let status_file = status_file(database.as_deref(), environment.as_deref());
    let pruning = status_file
        .as_deref()
        .and_then(|p| host.read(p).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| v.get("schema").and_then(Value::as_u64) == Some(1));
    Ok(Storage {
        free_bytes: ledger.as_deref().and_then(|l| host.free_bytes(l)),
        ledger,
        status_file,
        pruning,
        now_unix: host.now_unix(),
    })
}

/// The JSON form, shared by `--json` and the MCP tool `storage_status`.
pub(crate) fn storage_json(s: &Storage) -> Value {
    json!({
        "schema": 1,
        "ledger": s.ledger,
        "free_bytes": s.free_bytes,
        "status_file": s.status_file,
        "pruning": s.pruning,
    })
}

/// Whether the pruner's last run is too old to trust.
fn stale(s: &Storage) -> bool {
    let updated = s
        .pruning
        .as_ref()
        .and_then(|p| p.get("updated_unix")?.as_u64());
    updated.is_some_and(|u| s.now_unix.saturating_sub(u) > STALE_SECONDS)
}

/// The sentences for the operator.
pub(crate) fn render(s: &Storage, catalog: &Catalog) -> String {
    let text = |id: &str, args: &[(&str, Arg<'_>)]| line(catalog.text(id, args));
    let mut out = match (&s.ledger, s.free_bytes) {
        (Some(l), Some(b)) => text(
            "storage-ledger",
            &[
                ("path", Arg::Text(l)),
                ("gb", Arg::Count(whole_gigabytes(b))),
            ],
        ),
        (Some(l), None) => text("doctor-disk-unknown", &[("path", Arg::Text(l))]),
        (None, _) => text("storage-ledger-unknown", &[]),
    };
    let Some(p) = &s.pruning else {
        let at = s.status_file.as_deref().unwrap_or("-");
        out.push_str(&text("storage-pruning-off", &[("path", Arg::Text(at))]));
        return out;
    };
    let num = |k: &str| p.get(k).and_then(Value::as_u64);
    let first = num("first_kept_version").unwrap_or(0);
    out.push_str(&text(
        "storage-pruning-kept",
        &[
            ("epochs", Arg::Count(num("keep_epochs").unwrap_or(0))),
            ("first", Arg::Count(first)),
        ],
    ));
    match (num("floor"), num("allowed")) {
        (_, None) => out.push_str(&text("storage-pruning-no-permission", &[])),
        (None, _) => out.push_str(&text("storage-pruning-young", &[])),
        (Some(floor), Some(allowed)) => {
            let target = floor.min(allowed);
            if target > first {
                out.push_str(&text(
                    "storage-pruning-left",
                    &[
                        ("left", Arg::Count(target - first)),
                        ("target", Arg::Count(target)),
                    ],
                ));
            } else {
                out.push_str(&text("storage-pruning-done", &[]));
            }
        }
    }
    let ago = |unix: u64| Arg::Count(s.now_unix.saturating_sub(unix) / 60);
    let last = p.get("last_prune").filter(|l| !l.is_null());
    let last_num = |k: &str| last.and_then(|l| l.get(k)?.as_u64()).unwrap_or(0);
    if last.is_some() {
        out.push_str(&text(
            "storage-pruning-last",
            &[
                ("minutes", ago(last_num("unix"))),
                ("pruned", Arg::Count(last_num("transactions"))),
                ("ms", Arg::Count(last_num("ms"))),
            ],
        ));
    } else {
        out.push_str(&text("storage-pruning-none-yet", &[]));
    }
    if stale(s) {
        out.push_str(&text(
            "storage-pruning-stale",
            &[("minutes", ago(num("updated_unix").unwrap_or(0)))],
        ));
    }
    out
}

pub(crate) fn storage_status(
    json: bool,
    path: Option<&str>,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let s = match gather(path.unwrap_or(DEFAULT_CONFIG), vars, catalog, host) {
        Ok(s) => s,
        Err(refused) => return refused,
    };
    let code = if stale(&s) { exit::WARNING } else { exit::OK };
    if json {
        Outcome::out(code, line(storage_json(&s).to_string()))
    } else {
        Outcome::out(code, render(&s, catalog))
    }
}

#[cfg(test)]
#[path = "storage_cmd_tests.rs"]
mod tests;
