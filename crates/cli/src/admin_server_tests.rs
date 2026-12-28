use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use super::*;

fn client_pair() -> (UnixStream, Incoming) {
    let (client, server) = UnixStream::pair().unwrap();
    (client, incoming(server, Instant::now()).unwrap())
}

#[test]
fn a_line_is_read_up_to_its_newline() {
    let (mut client, mut server) = client_pair();
    client.write_all(b"{\"method\":\"status\"}\nrest").unwrap();
    let got = feed(&mut server, 100, Instant::now());
    assert_eq!(got, Progress::Line("{\"method\":\"status\"}\n".into()));
}

#[test]
fn a_closed_client_ends_the_line_and_the_limit_caps_it() {
    let (mut client, mut server) = client_pair();
    client.write_all(&[b'x'; 50]).unwrap();
    drop(client);
    assert_eq!(
        feed(&mut server, 100, Instant::now()),
        Progress::Line("x".repeat(50))
    );
    let (mut client, mut server) = client_pair();
    client.write_all(&[b'x'; 50]).unwrap();
    assert_eq!(
        feed(&mut server, 20, Instant::now()),
        Progress::Line("x".repeat(20))
    );
}

#[test]
fn a_client_with_nothing_yet_waits_until_its_time_is_up() {
    let (mut client, mut server) = client_pair();
    client.write_all(b"{\"meth").unwrap();
    let now = Instant::now();
    assert_eq!(feed(&mut server, 100, now), Progress::Waiting);
    assert_eq!(feed(&mut server, 100, now + CLIENT_TIME), Progress::Gone);
    let (_client, mut server) = client_pair();
    assert_eq!(
        feed(
            &mut server,
            100,
            now + CLIENT_TIME - Duration::from_millis(1)
        ),
        Progress::Waiting
    );
}

#[test]
fn a_line_split_over_reads_is_put_together() {
    let (mut client, mut server) = client_pair();
    client.write_all(b"{\"method\":").unwrap();
    assert_eq!(feed(&mut server, 100, Instant::now()), Progress::Waiting);
    client.write_all(b"\"status\"}\n").unwrap();
    let got = feed(&mut server, 100, Instant::now());
    assert_eq!(got, Progress::Line("{\"method\":\"status\"}\n".into()));
}

/// Many clients trickling bytes without ever ending their line do not delay a good client:
/// it is answered on the first pass after it arrives, and the slow ones are dropped on time.
#[test]
fn slow_clients_however_many_never_hold_a_good_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin.sock");
    let mut server = AdminServer::bind(path.to_str().unwrap()).unwrap();
    let mut slow: Vec<UnixStream> = (0..100)
        .map(|_| {
            let mut c = UnixStream::connect(&path).unwrap();
            c.write_all(b"{").unwrap();
            c
        })
        .collect();
    assert!(server.pending().is_empty());
    assert_eq!(server.open.len(), MAX_OPEN);
    let mut good = UnixStream::connect(&path).unwrap();
    good.write_all(b"{\"method\":\"status\"}\n").unwrap();
    for c in &mut slow {
        let _ = c.write_all(b"x");
    }
    let pending = server.pending();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].request.is_ok());
    assert_eq!(server.open.len(), MAX_OPEN);
    std::thread::sleep(CLIENT_TIME);
    assert!(server.wait(Duration::from_secs(1)));
    assert!(server.pending().is_empty());
    assert!(server.open.is_empty(), "{}", server.open.len());
}

#[test]
fn a_good_client_among_slow_ones_is_read_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin.sock");
    let mut server = AdminServer::bind(path.to_str().unwrap()).unwrap();
    let _slow: Vec<UnixStream> = (0..32)
        .map(|_| {
            let mut c = UnixStream::connect(&path).unwrap();
            c.write_all(b"{").unwrap();
            c
        })
        .collect();
    let mut good = UnixStream::connect(&path).unwrap();
    good.write_all(b"{\"method\":\"status\"}\n").unwrap();
    let started = Instant::now();
    let pending = server.pending();
    // A pass that waited for even one slow client would last all the time a client has. A shorter
    // limit would fail on a busy computer, with nothing wrong in the server.
    let took = started.elapsed();
    assert!(took < CLIENT_TIME, "{took:?}");
    assert_eq!(pending.len(), 1);
    assert_eq!(server.open.len(), 32);
}

#[test]
fn a_line_may_carry_its_line_ending_past_the_request_limit() {
    assert_eq!(LINE_LIMIT, MAX_REQUEST_BYTES as u64 + 2);
}

#[test]
fn the_socket_takes_a_request_of_the_largest_size_and_refuses_one_byte_more() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin.sock");
    let mut server = AdminServer::bind(path.to_str().unwrap()).unwrap();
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

/// A client that left with an answer it never read makes the read fail: it is dropped at once,
/// not kept until its time is up.
#[test]
fn a_broken_client_is_dropped_at_once() {
    let (mut client, mut server) = client_pair();
    client.write_all(b"{").unwrap();
    server.stream.write_all(b"unread").unwrap();
    drop(client);
    assert_eq!(feed(&mut server, 100, Instant::now()), Progress::Gone);
}

#[test]
fn a_zero_wait_without_clients_is_no_client() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("admin.sock");
    let server = AdminServer::bind(path.to_str().unwrap()).unwrap();
    assert!(!server.wait(Duration::ZERO));
}
