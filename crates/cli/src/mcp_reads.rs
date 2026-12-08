//! The read tools that summarise the node's own APIs for an agent (plan §3.7): synchronisation,
//! peers and metrics. Pure: they take the bodies the APIs answered and return small JSON values.
//!
//! Peers are third-party data: only counts and versions are returned, never their addresses or
//! keys, and nothing here is ever an instruction.

use serde_json::{Value, json};

/// The most samples `metrics` returns, so one answer stays readable.
pub const MAX_SAMPLES: usize = 200;

/// The System API base (`…/system`) from the health URL (`…/system/health`).
#[must_use]
pub fn system_base(health_url: &str) -> &str {
    health_url.strip_suffix("/health").unwrap_or(health_url)
}

/// `network-sync-status` and the health, as one answer: where the ledger is, where the network
/// is and how far behind.
#[must_use]
pub fn sync_summary(sync_body: Option<&str>, health_body: Option<&str>) -> Option<Value> {
    let doc: Value = serde_json::from_str(sync_body?).ok()?;
    let status = doc.get("sync_status")?;
    let current = status.get("current_state_version")?.as_u64()?;
    let target = status.get("target_state_version")?.as_u64()?;
    let health = health_body
        .and_then(|b| serde_json::from_str::<Value>(b).ok())
        .and_then(|h| h.get("status")?.as_str().map(str::to_owned));
    Some(json!({
        "schema": 1,
        "current_state_version": current,
        "target_state_version": target,
        "versions_behind": target.saturating_sub(current),
        "health": health,
    }))
}

/// Counts of peers and of their inbound and outbound channels, and how many run each version.
#[must_use]
pub fn peers_summary(body: Option<&str>) -> Option<Value> {
    let doc: Value = serde_json::from_str(body?).ok()?;
    let peers = doc.get("peers")?.as_array()?;
    let (mut inbound, mut outbound) = (0_u64, 0_u64);
    let mut versions = serde_json::Map::new();
    for peer in peers {
        let channels = peer.get("channels").and_then(Value::as_array);
        for channel in channels.into_iter().flatten() {
            match channel.get("type").and_then(Value::as_str) {
                Some("IN") => inbound += 1,
                Some("OUT") => outbound += 1,
                _ => {}
            }
        }
        let version = channels
            .and_then(|c| c.first())
            .and_then(|c| c.pointer("/application_version/version"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let count = versions.get(version).and_then(Value::as_u64).unwrap_or(0);
        versions.insert(version.to_owned(), json!(count + 1));
    }
    Some(json!({
        "schema": 1,
        "peers": peers.len(),
        "inbound_channels": inbound,
        "outbound_channels": outbound,
        "versions": versions,
    }))
}

/// The node's Prometheus samples whose name starts with `prefix`, as `name{labels} → value`, at
/// most [`MAX_SAMPLES`]; `truncated` says when there were more.
#[must_use]
pub fn metrics_summary(text: &str, prefix: &str) -> Value {
    let mut samples = serde_json::Map::new();
    let mut truncated = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || !line.starts_with(prefix) {
            continue;
        }
        let Some((series, value)) = line.rsplit_once(' ') else {
            continue;
        };
        let Ok(number) = value.parse::<f64>() else {
            continue;
        };
        if samples.len() == MAX_SAMPLES {
            truncated = true;
            break;
        }
        samples.insert(series.to_owned(), json!(number));
    }
    json!({ "schema": 1, "prefix": prefix, "samples": samples, "truncated": truncated })
}

#[cfg(test)]
#[path = "mcp_reads_tests.rs"]
mod tests;
