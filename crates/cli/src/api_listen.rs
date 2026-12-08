//! Where an API listens: the node's APIs from its `.config`, radixd's metrics from
//! `radixd.toml`, and the ports already taken.

use std::net::{IpAddr, SocketAddr};

use crate::node_config::{DEFAULT_P2P_PORT, property, read_properties};

/// The node's APIs with their default ports (`RadixNodeModule.java:117-126` at v1.4.0.0); every
/// one listens on 127.0.0.1 by default.
pub(crate) const NODE_APIS: [(&str, u16); 4] = [
    ("core", 3333),
    ("system", 3334),
    ("prometheus", 3335),
    ("engine_state", 3336),
];
const NODE_DEFAULT_BIND: &str = "127.0.0.1";
pub(crate) const METRICS: &str = "metrics";

/// Where one API listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listen {
    pub(crate) host: String,
    pub(crate) port: u16,
}

impl Listen {
    /// `host:port`, with an IPv6 host in brackets.
    pub(crate) fn address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Whether only this machine can reach it.
    pub(crate) fn is_local(&self) -> bool {
        self.host == "localhost" || self.host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }
}

/// Where the node API `api` listens, from the node's `.config` text.
pub(crate) fn node_listen(text: &str, api: &str, default_port: u16) -> Listen {
    let host = property(text, &format!("api.{api}.bind_address"))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| NODE_DEFAULT_BIND.to_owned());
    let port = property(text, &format!("api.{api}.port"))
        .and_then(|p| p.parse().ok())
        .unwrap_or(default_port);
    Listen { host, port }
}

/// `IP:port`, `[IPv6]:port` or a bare IP (the port then stays `port`). Names are refused: the
/// node binds what it is given, and a name could resolve elsewhere tomorrow.
pub(crate) fn parse_listen(text: &str, port: u16) -> Option<Listen> {
    let (ip, port) = match text.parse::<SocketAddr>() {
        Ok(a) => (a.ip(), a.port()),
        Err(_) => (text.trim_matches(['[', ']']).parse::<IpAddr>().ok()?, port),
    };
    (port != 0).then(|| Listen {
        host: ip.to_string(),
        port,
    })
}

/// Every port in use, by its owner, so a change cannot put two listeners on one port.
pub(crate) struct Ports(pub(crate) Vec<(String, u16)>);

impl Ports {
    pub(crate) fn of(node_text: &str, metrics_bind: &str) -> Self {
        let mut v: Vec<(String, u16)> = NODE_APIS
            .iter()
            .map(|(api, port)| ((*api).to_owned(), node_listen(node_text, api, *port).port))
            .collect();
        let p2p = read_properties(node_text)
            .p2p_port
            .unwrap_or(DEFAULT_P2P_PORT);
        v.push(("p2p".to_owned(), p2p));
        if let Some(m) = parse_listen(metrics_bind, 0) {
            v.push((METRICS.to_owned(), m.port));
        }
        Self(v)
    }

    pub(crate) fn taken(&self, port: u16, api: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(owner, p)| *p == port && owner != api)
            .map(|(owner, _)| owner.as_str())
    }
}
