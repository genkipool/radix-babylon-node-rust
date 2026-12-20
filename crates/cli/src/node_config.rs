//! The Java node's own `.config` file (Java properties), read for the few values radixd needs:
//! the network, whether it is a validator, where the ledger is, and the System API address.

use radixd_config::{Network, NodeType};

use crate::api_listen::Listen;

/// The values radixd reads from the node's `.config`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeConfig {
    /// `network.id`.
    pub(crate) network_id: Option<u32>,
    /// `consensus.validator_address` is set.
    pub(crate) validator: bool,
    /// `db.location`.
    pub(crate) db_location: Option<String>,
    /// Every `api.<name>.bind_address` the file sets, as `(name, address)`.
    pub(crate) api_binds: Vec<(String, String)>,
    /// Every valid `api.<name>.port` the file sets, as `(name, port)`.
    pub(crate) api_ports: Vec<(String, u16)>,
    /// `network.p2p.listen_port`.
    pub(crate) p2p_port: Option<u16>,
}

/// The node's APIs with their default ports (`RadixNodeModule.java:117-126` at v1.4.0.0); every
/// one listens on [`NODE_DEFAULT_BIND`] by default.
pub(crate) const NODE_APIS: [(&str, u16); 4] = [
    ("core", 3333),
    ("system", 3334),
    ("prometheus", 3335),
    ("engine_state", 3336),
];
/// Where the node's APIs listen when `api.<name>.bind_address` is not set.
pub(crate) const NODE_DEFAULT_BIND: &str = "127.0.0.1";
/// The node's default P2P port (`P2PConfig.java` at v1.4.0.0).
pub(crate) const DEFAULT_P2P_PORT: u16 = 30000;

/// Reads the properties. As in Java, `#` and `!` start comments, `=` or `:` separate key and
/// value, and a later key wins.
#[must_use]
pub fn read_properties(text: &str) -> NodeConfig {
    let mut out = NodeConfig::default();
    for (key, value) in text.lines().filter_map(split_line) {
        let api_key = |suffix: &str| key.strip_prefix("api.")?.strip_suffix(suffix);
        if let Some(api) = api_key(".bind_address") {
            out.api_binds.retain(|(name, _)| name != api);
            if !value.is_empty() {
                out.api_binds.push((api.to_owned(), value.to_owned()));
            }
        }
        if let Some(api) = api_key(".port") {
            out.api_ports.retain(|(name, _)| name != api);
            if let Ok(port) = value.parse() {
                out.api_ports.push((api.to_owned(), port));
            }
        }
        match key {
            "network.id" => out.network_id = value.parse().ok(),
            "consensus.validator_address" => out.validator = !value.is_empty(),
            "db.location" => out.db_location = Some(value.to_owned()).filter(|v| !v.is_empty()),
            "network.p2p.listen_port" => out.p2p_port = value.parse().ok(),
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

    /// `api.<api>.bind_address`, if the file sets one.
    fn api_bind(&self, api: &str) -> Option<&str> {
        let found = self.api_binds.iter().find(|(name, _)| name == api);
        found.map(|(_, bind)| bind.as_str())
    }

    /// The port of `api`, one of [`NODE_APIS`]: `api.<api>.port`, else the node's default.
    /// `None` for any other name.
    fn api_port(&self, api: &str) -> Option<u16> {
        let (_, default) = NODE_APIS.iter().find(|(name, _)| *name == api)?;
        let set = self.api_ports.iter().find(|(name, _)| name == api);
        Some(set.map_or(*default, |(_, port)| *port))
    }

    /// Where the node API `api` (one of [`NODE_APIS`]) listens.
    #[must_use]
    pub(crate) fn listen(&self, api: &str) -> Option<Listen> {
        Some(Listen {
            host: self.api_bind(api).unwrap_or(NODE_DEFAULT_BIND).to_owned(),
            port: self.api_port(api)?,
        })
    }

    /// The base URL (`http://host:port`) of the node API `api` (one of [`NODE_APIS`]), on
    /// loopback when it listens on every address.
    fn api_url(&self, api: &str) -> String {
        let port = self.api_port(api).unwrap_or_default();
        format!("http://{}:{port}", reach(self.api_bind(api)))
    }

    /// The System API's base URL (`http://host:port`), on loopback when it listens on every
    /// address.
    #[must_use]
    pub fn system_api(&self) -> String {
        self.api_url("system")
    }

    /// The Core API's base URL (`http://host:port`), which the index follows, on loopback when it
    /// listens on every address.
    #[must_use]
    pub fn core_api(&self) -> String {
        self.api_url("core")
    }

    /// The node's metrics, on loopback when the API listens on every address.
    #[must_use]
    pub fn metrics_url(&self) -> String {
        format!("{}/prometheus/metrics", self.api_url("prometheus"))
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

/// A property line's key and value, trimmed, or `None` for a blank line, a comment or a line
/// with no separator. As in Java, `#` and `!` start comments and `=` or `:` separates.
fn split_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
        return None;
    }
    let (key, value) = line.split_once(['=', ':'])?;
    Some((key.trim(), value.trim()))
}

/// The key of a property line, or `None` for a blank line or a comment.
fn line_key(line: &str) -> Option<&str> {
    split_line(line).map(|(key, _)| key)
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
