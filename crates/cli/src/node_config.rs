//! The Java node's own `.config` file (Java properties), read for the few values radixd needs:
//! the network, whether it is a validator, where the ledger is, and the System API address.

use radixd_config::{Network, NodeType};

/// The values radixd reads from the node's `.config`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeConfig {
    /// `network.id`.
    pub(crate) network_id: Option<u32>,
    /// `consensus.validator_address` is set.
    pub(crate) validator: bool,
    /// `db.location`.
    pub(crate) db_location: Option<String>,
    /// `api.system.bind_address`.
    pub(crate) system_bind: Option<String>,
    /// `api.system.port`.
    pub(crate) system_port: Option<u16>,
    /// Every `api.<name>.bind_address` the file sets, as `(name, address)`.
    pub(crate) api_binds: Vec<(String, String)>,
    /// `network.p2p.listen_port`.
    pub(crate) p2p_port: Option<u16>,
    /// `api.prometheus.port`.
    pub(crate) prometheus_port: Option<u16>,
    /// `api.core.port`.
    pub(crate) core_port: Option<u16>,
}

/// The node's default Core API port (`RadixNodeModule.java` at v1.4.0.0).
const DEFAULT_CORE_PORT: u16 = 3333;
/// The node's default System API port (`RadixNodeModule.java` at v1.4.0.0).
const DEFAULT_SYSTEM_PORT: u16 = 3334;
/// The node's default Prometheus API port (`RadixNodeModule.java` at v1.4.0.0).
const DEFAULT_PROMETHEUS_PORT: u16 = 3335;
/// The node's default P2P port (`P2PConfig.java` at v1.4.0.0).
pub(crate) const DEFAULT_P2P_PORT: u16 = 30000;

/// Reads the properties. As in Java, `#` and `!` start comments, `=` or `:` separate key and
/// value, and a later key wins.
#[must_use]
pub fn read_properties(text: &str) -> NodeConfig {
    let mut out = NodeConfig::default();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else {
            continue;
        };
        let value = value.trim();
        if let Some(api) = key
            .trim()
            .strip_prefix("api.")
            .and_then(|r| r.strip_suffix(".bind_address"))
        {
            out.api_binds.retain(|(name, _)| name != api);
            if !value.is_empty() {
                out.api_binds.push((api.to_owned(), value.to_owned()));
            }
        }
        match key.trim() {
            "network.id" => out.network_id = value.parse().ok(),
            "consensus.validator_address" => out.validator = !value.is_empty(),
            "db.location" => out.db_location = Some(value.to_owned()).filter(|v| !v.is_empty()),
            "api.system.bind_address" => {
                out.system_bind = Some(value.to_owned()).filter(|v| !v.is_empty());
            }
            "api.system.port" => out.system_port = value.parse().ok(),
            "network.p2p.listen_port" => out.p2p_port = value.parse().ok(),
            "api.prometheus.port" => out.prometheus_port = value.parse().ok(),
            "api.core.port" => out.core_port = value.parse().ok(),
            _ => {}
        }
    }
    out
}

impl NodeConfig {
    /// The node's own database, `db.location/state_manager` (`node_rust_environment.rs` at
    /// v1.4.0.0), if `db.location` is set.
    #[must_use]
    pub fn state_manager_dir(&self) -> Option<String> {
        self.db_location
            .as_ref()
            .map(|db| format!("{}/state_manager", db.trim_end_matches('/')))
    }
}

/// The host to reach an API that listens on `bind`: loopback for every address (or none set).
fn reach(bind: Option<&str>) -> String {
    match bind {
        None | Some("0.0.0.0" | "localhost") => "127.0.0.1".to_owned(),
        Some("::" | "[::]") => "[::1]".to_owned(),
        Some(h) if h.contains(':') && !h.starts_with('[') => format!("[{h}]"),
        Some(h) => h.to_owned(),
    }
}

impl NodeConfig {
    /// Where radixd probes health: the System API, on loopback when it listens on every address.
    #[must_use]
    pub(crate) fn system_health_url(&self) -> String {
        self.system_url("health")
    }

    /// The node's peers and their channels, on the System API.
    #[must_use]
    pub(crate) fn system_peers_url(&self) -> String {
        self.system_url("peers")
    }

    fn system_url(&self, path: &str) -> String {
        format!("{}/system/{path}", self.system_api())
    }

    /// The System API's base URL (`http://host:port`), on loopback when it listens on every
    /// address.
    #[must_use]
    pub fn system_api(&self) -> String {
        let host = reach(self.system_bind.as_deref());
        let port = self.system_port.unwrap_or(DEFAULT_SYSTEM_PORT);
        format!("http://{host}:{port}")
    }

    /// The Core API's base URL (`http://host:port`), which the index follows, on loopback when it
    /// listens on every address.
    #[must_use]
    pub fn core_api(&self) -> String {
        let bind = self
            .api_binds
            .iter()
            .find(|(api, _)| api == "core")
            .map(|(_, a)| a.as_str());
        let port = self.core_port.unwrap_or(DEFAULT_CORE_PORT);
        format!("http://{}:{port}", reach(bind))
    }

    /// The node's metrics, on loopback when the API listens on every address.
    #[must_use]
    pub fn metrics_url(&self) -> String {
        let bind = self
            .api_binds
            .iter()
            .find(|(api, _)| api == "prometheus")
            .map(|(_, a)| a.as_str());
        let host = reach(bind);
        let port = self.prometheus_port.unwrap_or(DEFAULT_PROMETHEUS_PORT);
        format!("http://{host}:{port}/prometheus/metrics")
    }

    /// The radixd network of `network.id`.
    #[must_use]
    pub(crate) fn network(&self) -> Option<Network> {
        Network::from_id(self.network_id?)
    }

    /// The node type its `consensus` settings make it.
    #[must_use]
    pub(crate) const fn node_type(&self) -> NodeType {
        if self.validator {
            NodeType::Validator
        } else {
            NodeType::Full
        }
    }
}

/// The key of a property line, or `None` for a blank line or a comment.
fn line_key(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
        return None;
    }
    line.split_once(['=', ':']).map(|(k, _)| k.trim())
}

/// The value of `key` (the last line that sets it wins, as in Java).
#[must_use]
pub(crate) fn property(text: &str, key: &str) -> Option<String> {
    text.lines()
        .rev()
        .filter(|l| line_key(l) == Some(key))
        .find_map(|l| l.split_once(['=', ':']).map(|(_, v)| v.trim().to_owned()))
}

fn push_property(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push('=');
    out.push_str(value);
    out.push('\n');
}

/// `text` with every line that sets `key` now setting `value`, or one appended when none does;
/// comments and every other line stay as they were.
#[must_use]
pub(crate) fn set_property(text: &str, key: &str, value: &str) -> String {
    let mut found = false;
    let mut out = String::with_capacity(text.len() + key.len() + value.len() + 2);
    for l in text.lines() {
        if line_key(l) == Some(key) {
            found = true;
            push_property(&mut out, key, value);
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    if !found {
        push_property(&mut out, key, value);
    }
    out
}

#[cfg(test)]
#[path = "node_config_tests.rs"]
mod tests;
