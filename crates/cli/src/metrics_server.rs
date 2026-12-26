//! The metrics endpoint: its own threads, so a slow scrape or a slow Java node never stalls
//! supervision. Each scrape joins radixd's last status with the node's metrics, read then.
//!
//! Each connection has its own thread, at most [`MAX_CONNECTIONS`] at once (more are closed at
//! once), and [`CLIENT_TIME`] in all to send its head, so a client that trickles bytes cannot
//! hold the endpoint. A `Host` this machine does not answer gets 403 (DNS rebinding).

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use radix_babylon_node_rust::{
    MAX_REQUEST_HEAD, MetricsRoute, host_allowed, http_response, metrics_body, metrics_route,
};
use radixd_admin_core::{HostRule, Status, prometheus_text};

/// The whole time a client has to send its request head, and then for each write.
const CLIENT_TIME: Duration = Duration::from_secs(2);
const NODE_TIME: Duration = Duration::from_secs(3);
/// Connections answered at once; one more is closed without an answer.
const MAX_CONNECTIONS: usize = 16;

/// The status the supervisor's loop last wrote, read by each scrape.
pub(crate) type SharedStatus = Arc<Mutex<Option<Status>>>;

/// What every connection's thread shares.
struct Endpoint {
    agent: ureq::Agent,
    node_url: String,
    status: SharedStatus,
    hosts: HostRule,
    open: AtomicUsize,
}

/// One connection counted in [`Endpoint::open`] until dropped.
struct Slot(Arc<Endpoint>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Binds `bind` and answers scrapes until the process ends.
pub(crate) fn start(
    bind: &str,
    node_url: String,
    status: SharedStatus,
    hosts: HostRule,
) -> std::io::Result<()> {
    serve(TcpListener::bind(bind)?, node_url, status, hosts)
}

/// Answers scrapes on `listener` until the process ends.
fn serve(
    listener: TcpListener,
    node_url: String,
    status: SharedStatus,
    hosts: HostRule,
) -> std::io::Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(NODE_TIME))
        .build()
        .into();
    let endpoint = Arc::new(Endpoint {
        agent,
        node_url,
        status,
        hosts,
        open: AtomicUsize::new(0),
    });
    std::thread::Builder::new()
        .name("metrics".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    // Out of descriptors and the like: wait a little rather than spin.
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if endpoint.open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                    endpoint.open.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let slot = Slot(Arc::clone(&endpoint));
                // A thread that cannot start drops its slot and the connection.
                let _ = std::thread::Builder::new()
                    .name("metrics-conn".into())
                    .spawn(move || {
                        let _ = answer(stream, &slot.0);
                    });
            }
        })?;
    Ok(())
}

fn answer(mut stream: TcpStream, endpoint: &Endpoint) -> std::io::Result<()> {
    stream.set_write_timeout(Some(CLIENT_TIME))?;
    let head = read_head(&mut stream, Instant::now() + CLIENT_TIME)?;
    let route = if host_allowed(&head, &endpoint.hosts) {
        metrics_route(&head)
    } else {
        MetricsRoute::HostNotAllowed
    };
    let body = if route == MetricsRoute::Metrics {
        let own = (endpoint.status.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(prometheus_text)
            .unwrap_or_default();
        let node = (endpoint.agent.get(&endpoint.node_url).call())
            .ok()
            .and_then(|mut r| r.body_mut().read_to_string().ok());
        metrics_body(&own, node.as_deref())
    } else {
        String::new()
    };
    stream.write_all(http_response(route, &body).as_bytes())
}

/// Reads up to the blank line ending the head, or [`MAX_REQUEST_HEAD`] bytes, by `deadline`.
fn read_head(stream: &mut TcpStream, deadline: Instant) -> std::io::Result<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while head.len() < MAX_REQUEST_HEAD && !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        stream.set_read_timeout(Some(left))?;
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
            let _ = read_head(&mut s, Instant::now() + CLIENT_TIME);
            let _ = s.write_all(http_response(MetricsRoute::Metrics, body).as_bytes());
        });
        url
    }

    /// Where no Java node answers: the discard port, which nothing here listens on.
    const NO_NODE: &str = "http://127.0.0.1:9/m";

    /// An endpoint on a port of its own, held from the start: one let go to be bound again could
    /// be taken by another test in between.
    fn serving(node_url: &str, status: Option<Status>, hosts: HostRule) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let status = Arc::new(Mutex::new(status));
        serve(listener, node_url.to_owned(), status, hosts).unwrap();
        addr
    }

    fn get(addr: &str, request: &str) -> String {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn open() -> HostRule {
        HostRule::default()
    }

    /// An endpoint whose Java node is not there, so a scrape answers at once.
    fn endpoint(hosts: HostRule) -> String {
        serving(NO_NODE, None, hosts)
    }

    /// Reads until the server closes (or resets) the connection; how long that took.
    fn time_to_close(mut s: TcpStream) -> Duration {
        let began = Instant::now();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut sink = Vec::new();
        let _ = s.read_to_end(&mut sink);
        began.elapsed()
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
        let node = fake_node("rn_ledger_state_version 5\n");
        let addr = serving(&node, Some(scraped_status()), open());
        let answer = get(&addr, "GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(answer.contains("\nradixd_java_restarts_total 2\n"));
        assert!(answer.contains("\nradixd_node_metrics_up 1\n"));
        assert!(answer.ends_with("\nrn_ledger_state_version 5\n"));
        let other = get(&addr, "GET /x HTTP/1.1\r\n\r\n");
        assert!(other.starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn a_silent_node_and_no_status_yet_still_answer() {
        let addr = endpoint(open());
        let answer = get(&addr, "GET /metrics HTTP/1.1\r\n\r\n");
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(answer.ends_with(&format!("\r\n\r\n{}", metrics_body("", None))));
        // A client that sends nothing and hangs up is dropped without an answer.
        drop(TcpStream::connect(&addr).unwrap());
        assert!(get(&addr, "GET /metrics HTTP/1.1\r\n\r\n").contains("metrics_up 0"));
    }

    #[test]
    fn a_host_this_machine_does_not_answer_is_refused() {
        let addr = endpoint(HostRule::new(&["radix.lan".to_owned()]));
        let refused = get(&addr, "GET /metrics HTTP/1.1\r\nHost: evil.example\r\n\r\n");
        assert!(
            refused.starts_with("HTTP/1.1 403 Forbidden\r\n"),
            "{refused}"
        );
        assert!(!refused.contains("metrics_up"));
        for host in ["localhost:3399", "127.0.0.1", "radix.lan"] {
            let ok = get(
                &addr,
                &format!("GET /metrics HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            );
            assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"), "{host}");
        }
    }

    #[test]
    fn a_client_trickling_its_head_neither_stays_nor_delays_a_scrape() {
        let addr = endpoint(open());
        // One byte every 0.5 s: each read is in time, the whole head is not.
        let mut slow = TcpStream::connect(&addr).unwrap();
        let trickle = slow.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut trickle = trickle;
            for b in b"GET /metrics HTTP/1.1\r\nX: aaaaaaaaaaaaaaaaaaaa" {
                if trickle.write_all(&[*b]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        slow.write_all(b"G").unwrap();
        let began = Instant::now();
        assert!(get(&addr, "GET /metrics HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "{:?}",
            began.elapsed()
        );
        let closed = time_to_close(slow);
        assert!(
            closed < CLIENT_TIME + Duration::from_millis(900),
            "{closed:?}"
        );
    }

    #[test]
    fn connections_past_the_cap_are_closed_at_once_and_the_cap_frees_itself() {
        let addr = endpoint(open());
        let idle: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| TcpStream::connect(&addr).unwrap())
            .collect();
        // Let the endpoint take all of them before the one too many.
        std::thread::sleep(Duration::from_millis(300));
        let extra = TcpStream::connect(&addr).unwrap();
        assert!(time_to_close(extra) < Duration::from_millis(500));
        // The idle ones are closed when their time is up; then scrapes are answered again.
        std::thread::sleep(CLIENT_TIME + Duration::from_millis(300));
        assert!(get(&addr, "GET /metrics HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
        drop(idle);
    }

    #[test]
    fn an_address_in_use_is_an_error() {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = held.local_addr().unwrap().to_string();
        assert!(start(&addr, String::new(), Arc::new(Mutex::new(None)), open()).is_err());
    }

    #[test]
    fn a_head_is_not_read_past_its_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let ended = read_head(&mut stream, Instant::now()).unwrap_err();
        assert_eq!(ended.kind(), std::io::ErrorKind::TimedOut);
    }
}
