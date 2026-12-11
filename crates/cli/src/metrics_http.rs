//! The metrics endpoint's HTTP side that needs no network: which request was asked for, the
//! answer's bytes, and the body that joins radixd's metrics with the Java node's.

/// What a request asks of the metrics endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricsRoute {
    /// `GET /metrics`, with or without a query.
    Metrics,
    /// `GET` of any other path.
    NotFound,
    /// Another method, or a line that is not HTTP.
    BadRequest,
}

/// The longest request head the endpoint reads.
pub const MAX_REQUEST_HEAD: usize = 8192;

/// Reads the request line of `head`.
#[must_use]
pub fn metrics_route(head: &str) -> MetricsRoute {
    let mut parts = head.lines().next().unwrap_or_default().split(' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("GET"), Some(target), Some(v)) if v.starts_with("HTTP/") => {
            let path = target.split_once('?').map_or(target, |(p, _)| p);
            if path == "/metrics" {
                MetricsRoute::Metrics
            } else {
                MetricsRoute::NotFound
            }
        }
        _ => MetricsRoute::BadRequest,
    }
}

/// A complete HTTP/1.1 answer that closes the connection.
#[must_use]
pub fn http_response(route: MetricsRoute, body: &str) -> String {
    let (status, content_type, body) = match route {
        MetricsRoute::Metrics => ("200 OK", radixd_admin_core::PROMETHEUS_CONTENT_TYPE, body),
        MetricsRoute::NotFound => ("404 Not Found", "text/plain", "not found\n"),
        MetricsRoute::BadRequest => ("400 Bad Request", "text/plain", "bad request\n"),
    };
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

/// radixd's metrics, whether the Java node answered, then the node's own metrics when it did.
#[must_use]
pub fn metrics_body(own: &str, node: Option<&str>) -> String {
    let mut out = String::from(own);
    out.push_str(
        "# HELP radixd_node_metrics_up 1 when the Java node's metrics were read for this scrape.\n\
         # TYPE radixd_node_metrics_up gauge\n",
    );
    out.push_str(if node.is_some() {
        "radixd_node_metrics_up 1\n"
    } else {
        "radixd_node_metrics_up 0\n"
    });
    if let Some(node) = node {
        out.push_str(node);
        if !node.is_empty() && !node.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// Where the Java node serves its metrics, from its `.config` text (empty when unreadable: the
/// node's defaults then apply).
#[must_use]
pub fn node_metrics_url(node_config: &str) -> String {
    crate::node_config::read_properties(node_config).metrics_url()
}

/// The node's Core API and System API base URLs (`http://host:port`), from its `.config`'s text,
/// for the index to follow.
#[must_use]
pub fn node_api_urls(node_config: &str) -> (String, String) {
    let node = crate::node_config::read_properties(node_config);
    (node.core_api(), node.system_api())
}

/// The node's own database named by its `.config` (`db.location/state_manager`), if any.
#[must_use]
pub fn node_db_dir(node_config: &str) -> Option<String> {
    crate::node_config::read_properties(node_config).state_manager_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_get_of_the_metrics_path_is_served() {
        for (head, route) in [
            (
                "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n",
                MetricsRoute::Metrics,
            ),
            ("GET /metrics?x=1 HTTP/1.0\r\n\r\n", MetricsRoute::Metrics),
            ("GET / HTTP/1.1\r\n\r\n", MetricsRoute::NotFound),
            ("GET /metricsx HTTP/1.1\r\n\r\n", MetricsRoute::NotFound),
            ("POST /metrics HTTP/1.1\r\n\r\n", MetricsRoute::BadRequest),
            ("GET /metrics\r\n\r\n", MetricsRoute::BadRequest),
            ("GET /metrics FTP/1\r\n", MetricsRoute::BadRequest),
            ("", MetricsRoute::BadRequest),
        ] {
            assert_eq!(metrics_route(head), route, "{head:?}");
        }
    }

    #[test]
    fn answers_carry_their_length_and_close() {
        let ok = http_response(MetricsRoute::Metrics, "a 1\n");
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok.contains("Content-Type: text/plain; version=0.0.4; charset=utf-8\r\n"));
        assert!(ok.contains("Content-Length: 4\r\nConnection: close\r\n\r\na 1\n"));
        let missing = http_response(MetricsRoute::NotFound, "secret");
        assert!(missing.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(missing.ends_with("\r\n\r\nnot found\n"));
        assert!(!missing.contains("secret"));
        let bad = http_response(MetricsRoute::BadRequest, "");
        assert!(bad.starts_with("HTTP/1.1 400 Bad Request\r\n"));
    }

    #[test]
    fn the_node_s_metrics_follow_radixd_s() {
        assert_eq!(
            metrics_body("own 1\n", Some("node 2")),
            "own 1\n# HELP radixd_node_metrics_up 1 when the Java node's metrics were read for \
             this scrape.\n# TYPE radixd_node_metrics_up gauge\nradixd_node_metrics_up 1\nnode 2\n"
        );
        assert!(metrics_body("", Some("node 2\n")).ends_with("up 1\nnode 2\n"));
        assert!(metrics_body("", Some("")).ends_with("up 1\n"));
        assert!(metrics_body("", None).ends_with("radixd_node_metrics_up 0\n"));
    }

    #[test]
    fn the_node_s_url_comes_from_its_config() {
        assert_eq!(
            node_metrics_url(""),
            "http://127.0.0.1:3335/prometheus/metrics"
        );
        assert_eq!(
            node_metrics_url("api.prometheus.port=9100\n"),
            "http://127.0.0.1:9100/prometheus/metrics"
        );
    }
}
