//! Which `Host` headers the API answers, against DNS rebinding: a web page on a name its owner
//! points at 127.0.0.1 is same-origin with that name, so the browser would let it read the
//! answers. While the API listens on loopback only, a request is answered when it names this
//! machine (`localhost`, a `*.localhost` name, a loopback address) or a name the operator
//! added (`[index] api_hosts`; `"*"` answers any). A request without `Host` comes from no
//! browser and is answered.

use std::net::IpAddr;

/// The names answered besides this machine's own, as `[index] api_hosts` lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostRule {
    extra: Vec<String>,
    any: bool,
}

impl HostRule {
    /// The rule for `names` (case is ignored; `"*"` answers any host).
    #[must_use]
    pub fn new(names: &[String]) -> Self {
        Self {
            extra: names.iter().map(|n| normal(n)).collect(),
            any: names.iter().any(|n| n == "*"),
        }
    }

    /// Whether a request with this `Host` header value is answered.
    #[must_use]
    pub fn allows(&self, host: Option<&[u8]>) -> bool {
        let Some(host) = host else {
            return true;
        };
        if self.any {
            return true;
        }
        let Ok(host) = std::str::from_utf8(host) else {
            return false;
        };
        let name = normal(without_port(host));
        if let Ok(ip) = name
            .strip_prefix('[')
            .and_then(|n| n.strip_suffix(']'))
            .unwrap_or(&name)
            .parse::<IpAddr>()
        {
            return ip.is_loopback() || self.extra.contains(&name);
        }
        name == "localhost" || name.ends_with(".localhost") || self.extra.contains(&name)
    }
}

/// The answer to a request whose `Host` is not answered: 403, with a code and no words, as
/// no browser page may read it anyway.
#[must_use]
pub fn refused() -> axum::response::Response {
    use axum::response::IntoResponse as _;
    (
        axum::http::StatusCode::FORBIDDEN,
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        r#"{"code":"host_not_allowed"}"#,
    )
        .into_response()
}

/// `host` without a trailing `:port` (an IPv6 address keeps its brackets).
fn without_port(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port))
            if port.bytes().all(|b| b.is_ascii_digit())
                && (!name.contains(':') || name.ends_with(']')) =>
        {
            name
        }
        _ => host,
    }
}

/// Lower case, without the trailing dot of a fully qualified name.
fn normal(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
