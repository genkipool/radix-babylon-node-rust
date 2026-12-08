//! The metrics endpoint: its own thread, so a slow scrape or a slow Java node never stalls
//! supervision. Each scrape joins radixd's last status with the node's metrics, read then.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use radix_babylon_node_rust::{
    MAX_REQUEST_HEAD, MetricsRoute, http_response, metrics_body, metrics_route,
};
use radixd_admin_core::{Status, prometheus_text};

const CLIENT_TIME: Duration = Duration::from_secs(2);
const NODE_TIME: Duration = Duration::from_secs(3);

/// The status the supervisor's loop last wrote, read by each scrape.
pub(crate) type SharedStatus = Arc<Mutex<Option<Status>>>;

/// Binds `bind` and answers scrapes in a thread until the process ends.
pub(crate) fn start(bind: &str, node_url: String, status: SharedStatus) -> std::io::Result<()> {
    let listener = TcpListener::bind(bind)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(NODE_TIME))
        .build()
        .into();
    std::thread::Builder::new()
        .name("metrics".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = answer(stream, &agent, &node_url, &status);
            }
        })?;
    Ok(())
}

fn answer(
    mut stream: TcpStream,
    agent: &ureq::Agent,
    node_url: &str,
    status: &SharedStatus,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(CLIENT_TIME))?;
    stream.set_write_timeout(Some(CLIENT_TIME))?;
    let head = read_head(&mut stream)?;
    let route = metrics_route(&head);
    let body = if route == MetricsRoute::Metrics {
        let own = status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(prometheus_text)
            .unwrap_or_default();
        let node = agent
            .get(node_url)
            .call()
            .ok()
            .and_then(|mut r| r.body_mut().read_to_string().ok());
        metrics_body(&own, node.as_deref())
    } else {
        String::new()
    };
    stream.write_all(http_response(route, &body).as_bytes())
}

/// Reads up to the blank line ending the head, or [`MAX_REQUEST_HEAD`] bytes.
fn read_head(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while head.len() < MAX_REQUEST_HEAD && !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..n]);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use radix_babylon_node_rust::metrics_body;
    use std::net::TcpListener;

    /// A one-shot HTTP server standing in for the Java node.
    fn fake_node(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/prometheus/metrics",
            listener.local_addr().unwrap()
        );
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let _ = read_head(&mut s);
            let _ = s.write_all(http_response(MetricsRoute::Metrics, body).as_bytes());
        });
        url
    }

    fn free_port() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    }

    fn get(addr: &str, request: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn scraped_status() -> Status {
        Status {
            schema: 1,
            version: "0.1.0".into(),
            phase: "running".into(),
            health: Some("up".into()),
            pid: Some(7),
            restarts: 2,
            uptime_seconds: 9,
            pending_restart: Vec::new(),
        }
    }

    #[test]
    fn a_scrape_joins_radixd_s_metrics_and_the_node_s() {
        let addr = free_port();
        let shared: SharedStatus = Arc::new(Mutex::new(Some(scraped_status())));
        start(&addr, fake_node("rn_ledger_state_version 5\n"), shared).unwrap();
        let answer = get(&addr, "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(answer.contains("\nradixd_java_restarts_total 2\n"));
        assert!(answer.contains("\nradixd_node_metrics_up 1\n"));
        assert!(answer.ends_with("\nrn_ledger_state_version 5\n"));
        let other = get(&addr, "GET /x HTTP/1.1\r\n\r\n");
        assert!(other.starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn a_silent_node_and_no_status_yet_still_answer() {
        let addr = free_port();
        let dead = format!("http://{}/m", free_port());
        start(&addr, dead, Arc::new(Mutex::new(None))).unwrap();
        let answer = get(&addr, "GET /metrics HTTP/1.1\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(answer.ends_with(&format!("\r\n\r\n{}", metrics_body("", None))));
        // A client that sends nothing and hangs up is dropped without an answer.
        drop(TcpStream::connect(&addr).unwrap());
        assert!(get(&addr, "GET /metrics HTTP/1.1\r\n\r\n").contains("metrics_up 0"));
    }

    #[test]
    fn an_address_in_use_is_an_error() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = held.local_addr().unwrap().to_string();
        assert!(start(&addr, String::new(), Arc::new(Mutex::new(None))).is_err());
    }
}
