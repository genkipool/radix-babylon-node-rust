use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::*;

#[test]
fn a_line_is_read_up_to_its_newline() {
    let (mut client, server) = UnixStream::pair().unwrap();
    client.write_all(b"{\"method\":\"status\"}\nrest").unwrap();
    let line = read_line_within(&server, 100, Duration::from_secs(1)).unwrap();
    assert_eq!(line, "{\"method\":\"status\"}\n");
}

#[test]
fn a_closed_client_ends_the_line_and_the_limit_caps_it() {
    let (mut client, server) = UnixStream::pair().unwrap();
    client.write_all(&[b'x'; 50]).unwrap();
    drop(client);
    assert_eq!(
        read_line_within(&server, 100, Duration::from_secs(1))
            .unwrap()
            .len(),
        50
    );
    let (mut client, server) = UnixStream::pair().unwrap();
    client.write_all(&[b'x'; 50]).unwrap();
    assert_eq!(
        read_line_within(&server, 20, Duration::from_secs(1))
            .unwrap()
            .len(),
        20
    );
}

/// A client trickling one byte every 20 ms, never sending the newline, is dropped once the whole
/// budget is spent, not after a full line's worth of per-read timeouts.
#[test]
fn a_trickling_client_gets_the_budget_in_all() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let writer = std::thread::spawn(move || {
        for _ in 0..100 {
            if client.write_all(b"x").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let started = Instant::now();
    assert!(read_line_within(&server, 4096, Duration::from_millis(200)).is_err());
    let took = started.elapsed();
    assert!(took < Duration::from_millis(400), "{took:?}");
    drop(server);
    writer.join().unwrap();
}

#[test]
fn a_line_split_over_reads_is_put_together() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let writer = std::thread::spawn(move || {
        client.write_all(b"{\"method\":").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        client.write_all(b"\"status\"}\n").unwrap();
        client
    });
    let line = read_line_within(&server, 100, Duration::from_secs(1)).unwrap();
    assert_eq!(line, "{\"method\":\"status\"}\n");
    drop(writer.join().unwrap());
}

#[test]
fn a_line_may_carry_its_line_ending_past_the_request_limit() {
    assert_eq!(LINE_LIMIT, MAX_REQUEST_BYTES as u64 + 2);
}

#[test]
fn the_socket_takes_a_request_of_the_largest_size_and_refuses_one_byte_more() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin.sock");
    let server = AdminServer::bind(path.to_str().unwrap()).unwrap();
    let base = r#"{"method":"status"}"#;
    let at_limit = format!("{base}{}", " ".repeat(MAX_REQUEST_BYTES - base.len()));
    for (line, ok) in [(at_limit.clone(), true), (format!("{at_limit} "), false)] {
        let mut client = UnixStream::connect(&path).unwrap();
        client.write_all(format!("{line}\n").as_bytes()).unwrap();
        assert!(server.wait(Duration::from_secs(1)));
        let pending = server.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request.is_ok(), ok, "{}", line.len());
    }
}

#[test]
fn wait_says_whether_a_client_is_there_and_waits_when_none_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin.sock");
    let server = AdminServer::bind(path.to_str().unwrap()).unwrap();
    let started = Instant::now();
    assert!(!server.wait(Duration::from_millis(100)));
    assert!(started.elapsed() >= Duration::from_millis(90));
    let _client = UnixStream::connect(&path).unwrap();
    let started = Instant::now();
    assert!(server.wait(Duration::from_secs(2)));
    assert!(started.elapsed() < Duration::from_millis(500));
}
