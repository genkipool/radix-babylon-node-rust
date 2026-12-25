//! Where an API listens: the node's APIs from its `.config`, radixd's metrics from
//! `radixd.toml`, and the ports already taken.

use std::net::{IpAddr, SocketAddr};

use crate::node_config::{DEFAULT_P2P_PORT, NODE_APIS, read_properties};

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
        is_local_host(&self.host)
    }
}

/// Whether a bind address only listens on this machine: `localhost` or a loopback IP in any
/// spelling (`127.x.y.z`, `::1`, `0:0:0:0:0:0:0:1`, with or without brackets). The one rule for
/// `doctor` and `api`, so they never disagree about the same `.config`.
pub(crate) fn is_local_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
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
        let node = read_properties(node_text);
        let mut v: Vec<(String, u16)> = NODE_APIS
            .iter()
            .filter_map(|(api, _)| Some(((*api).to_owned(), node.listen(api)?.port)))
            .collect();
        let p2p = node.p2p_port.unwrap_or(DEFAULT_P2P_PORT);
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
