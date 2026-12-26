use super::*;

/// A node's health endpoint stand-in: answers every request with `status` and `body`.
fn health_server(status: &'static str, body: &'static str) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/system/health", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 1024];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = std::io::Write::write_all(
                &mut stream,
                format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
    });
    url
}

fn status(dir: &std::path::Path) -> serde_json::Value {
    let out = super::common::radixd()
        .args([
            "status",
            "--json",
            dir.join("radixd.toml").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_default()
}

/// The first probe comes 10 s after the node starts; its answer is said once and shown by
/// `radixd status`.
#[test]
fn the_node_s_health_is_probed_said_and_shown_in_the_status() {
    let dir = waiting_node("exit 0");
    let url = health_server("200 OK", r#"{"status":"SYNCING"}"#);
    let child = radixd_with(dir.path(), 5, "enabled = false\n", &url);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen = serde_json::Value::Null;
    while Instant::now() < deadline {
        seen = status(dir.path());
        if seen["health"] == "syncing" {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(10));
    assert_eq!(code, 0, "{err}");
    assert_eq!(seen["health"], "syncing", "{seen} {err}");
    assert_eq!(
        err.matches("The Java node answers and is catching up with the network.")
            .count(),
        1,
        "{err}"
    );
}

/// What the first probe, 10 s after the node starts, says of the health endpoint at `url`.
fn first_word_on(url: &str) -> String {
    let dir = waiting_node("exit 0");
    let child = radixd_with(dir.path(), 5, "enabled = false\n", url);
    common::wait_until("the first probe", || {
        !status(dir.path())["health"].is_null()
    });
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(10));
    assert_eq!(code, 0, "{err}");
    err
}

/// An address where something else answers is not a node that is still starting.
#[test]
fn a_health_address_that_answers_with_an_error_is_told_as_that() {
    let url = health_server("404 Not Found", "{}");
    let err = first_word_on(&url);
    assert!(
        err.contains(&format!("at {url}, but with HTTP status 404")),
        "{err}"
    );
    assert!(!err.contains("does not answer"), "{err}");
}

#[test]
fn a_health_address_nobody_answers_is_named_with_the_reason() {
    let url = "http://127.0.0.1:9/system/health";
    let err = first_word_on(url);
    assert!(
        err.contains(&format!("does not answer its health check at {url} yet (")),
        "{err}"
    );
    assert!(err.contains("refused"), "{err}");
}

/// A node program that cannot be started counts as an exit: said, with the reason, and tried
/// again after the back-off, without repeating it at every try.
#[test]
fn a_node_that_cannot_start_is_said_and_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let child = radixd_with_index(dir.path(), 5, "enabled = false\n");
    common::wait_until("the third try", || {
        status(dir.path())["restarts"].as_u64() >= Some(3)
    });
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(5));
    assert_eq!(code, 0, "{err}");
    let told = err.matches("Could not start the Java node (").count();
    assert_eq!(told, 1, "{err}");
    assert_eq!(err.matches("Restarting in").count(), 1, "{err}");
}
