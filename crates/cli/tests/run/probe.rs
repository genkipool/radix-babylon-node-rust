use super::*;

/// A node's health endpoint stand-in: answers every request with `body`.
fn health_server(body: &'static str) -> String {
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
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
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
    let out = Command::new(env!("CARGO_BIN_EXE_radixd"))
        .args([
            "status",
            "--json",
            dir.join("radixd.toml").to_str().unwrap(),
        ])
        .env("LANG", "C")
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_default()
}

/// The first probe comes 10 s after the node starts; its answer is said once and shown by
/// `radixd status`.
#[test]
fn the_node_s_health_is_probed_said_and_shown_in_the_status() {
    let dir = tempfile::tempdir().unwrap();
    fake_node(
        dir.path(),
        "trap 'exit 0' TERM; n=0; while kill -0 $PPID 2>/dev/null && [ $n -lt 6000 ]; do n=$((n+1)); sleep 0.1; done",
    );
    let url = health_server(r#"{"status":"SYNCING"}"#);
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
        err.matches("Java node health: syncing.").count(),
        1,
        "{err}"
    );
}

/// A node program that cannot be started counts as an exit: said, with the reason, and tried
/// again after the back-off.
#[test]
fn a_node_that_cannot_start_is_said_and_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let child = radixd_with_index(dir.path(), 5, "enabled = false\n");
    std::thread::sleep(Duration::from_millis(6000));
    term(&child);
    let (code, err) = finish(child, Duration::from_secs(20));
    assert_eq!(code, 0, "{err}");
    assert!(
        err.matches("Could not start the Java node (").count() >= 2,
        "{err}"
    );
    assert!(err.contains("Restarting in 1 s"), "{err}");
}
