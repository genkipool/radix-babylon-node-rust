#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, HttpBody};
use axum::routing::{get, post};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::Instant;

use super::{HEAD_TIME, serve_for};
use crate::guard::{GuardedListener, LIMITS, Limits};

fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

/// What a route is told of its request's body before reading it, and then the body.
async fn about(body: Body) -> String {
    let (ended, length) = (body.is_end_stream(), body.size_hint().exact());
    let read = axum::body::to_bytes(body, 100).await.unwrap();
    format!("{ended} {length:?} {}", String::from_utf8_lossy(&read))
}

/// A server answering `GET /` with "ok" and `POST /about` with [`about`] until `stop` resolves; the test gets its address.
async fn server(head_time: Duration, stop: impl Future<Output = ()> + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = Router::new()
        .route("/", get(|| async { "ok" }))
        .route("/about", post(about));
    // An idle limit far above the head time, so only the head time can close a slow client.
    let limits = Limits {
        idle: Duration::from_secs(30),
        ..LIMITS
    };
    let guarded = GuardedListener::new(listener, limits);
    tokio::spawn(serve_for(guarded, None, app, stop, head_time));
    addr
}

async fn get_root(addr: &str) -> String {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

#[test]
fn the_head_has_kestrel_s_time() {
    assert_eq!(HEAD_TIME, Duration::from_secs(30));
}

#[test]
fn a_head_trickled_in_byte_by_byte_is_closed_when_its_time_is_up() {
    run(async {
        let addr = server(Duration::from_secs(1), std::future::pending()).await;
        let mut slow = TcpStream::connect(&addr).await.unwrap();
        let began = Instant::now();
        let (mut reader, mut writer) = slow.split();
        let trickle = async {
            for b in b"GET / HTTP/1.1\r\nX: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" {
                if writer.write_all(&[*b]).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let mut sink = Vec::new();
        let closed = async { reader.read_to_end(&mut sink).await };
        tokio::select! {
            () = trickle => panic!("the slow head was never cut off"),
            _ = closed => {}
        }
        let took = began.elapsed();
        assert!(took < Duration::from_millis(2500), "{took:?}");
        // Other clients were answered all along.
        assert!(get_root(&addr).await.starts_with("HTTP/1.1 200"));
    });
}

#[test]
fn every_answer_says_nosniff() {
    run(async {
        let addr = server(HEAD_TIME, std::future::pending()).await;
        let answer = get_root(&addr).await.to_ascii_lowercase();
        assert!(
            answer.contains("\r\nx-content-type-options: nosniff\r\n"),
            "{answer}"
        );
        assert!(answer.ends_with("\r\n\r\nok"));
    });
}

#[test]
fn after_shutdown_no_new_client_is_answered_and_serve_returns() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let app = Router::new().route("/", get(|| async { "ok" }));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let guarded = GuardedListener::new(listener, LIMITS);
        let served = tokio::spawn(serve_for(
            guarded,
            None,
            app,
            async {
                let _ = stopped.await;
            },
            HEAD_TIME,
        ));
        // A keep-alive client that has been answered and stays connected.
        let mut kept = TcpStream::connect(&addr).await.unwrap();
        kept.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut buf = [0u8; 512];
        let n = kept.read(&mut buf).await.unwrap();
        assert!(buf[..n].starts_with(b"HTTP/1.1 200"));
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(3), served)
            .await
            .expect("serve returned")
            .unwrap();
        assert_eq!(kept.read(&mut buf).await.unwrap_or(0), 0);
        assert!(TcpStream::connect(&addr).await.is_err());
    });
}

#[test]
fn a_client_that_never_agrees_on_the_encryption_is_closed_when_its_time_is_up() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let certificate = crate::tls::Certificate::new("chain.pem".into(), "key.pem".into());
        let guarded = GuardedListener::new(listener, LIMITS);
        let public = crate::public::Public::new(None, 4, crate::public::Proxies::default());
        let tls = Some((certificate.acceptor().unwrap(), Arc::new(public)));
        let time = Duration::from_millis(500);
        let app = Router::new();
        tokio::spawn(serve_for(guarded, tls, app, std::future::pending(), time));
        // Before connecting: the server may count from before this side knows it is connected.
        let began = Instant::now();
        let mut silent = TcpStream::connect(addr).await.unwrap();
        let mut byte = [0; 1];
        let read = tokio::time::timeout(Duration::from_secs(10), silent.read(&mut byte));
        assert_eq!(read.await.expect("closed").unwrap_or(0), 0);
        assert!(began.elapsed() >= time, "{:?}", began.elapsed());
    });
}

/// Sends `head`, then `body` in a packet of its own a while later, and reads until the answer
/// to it is whole; every answer here has a body of `length` bytes.
async fn exchange(client: &mut TcpStream, head: &str, body: &[u8], length: usize) -> String {
    client.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    client.write_all(body).await.unwrap();
    let mut answer = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&answer).into_owned();
        if let Some(end) = text.find("\r\n\r\n")
            && answer.len() >= end + 4 + length
        {
            return text;
        }
        let read = tokio::time::timeout(Duration::from_secs(10), client.read_buf(&mut answer));
        let read = read
            .await
            .unwrap_or_else(|_| panic!("no more came: {text}"));
        assert_ne!(read.unwrap(), 0, "{text}");
    }
}

#[test]
fn a_body_nobody_read_does_not_cost_the_client_its_connection() {
    run(async {
        let addr = server(HEAD_TIME, std::future::pending()).await;
        let mut client = TcpStream::connect(&addr).await.unwrap();
        for head in [
            "POST /none HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\n",
            "POST /none HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n",
        ] {
            let body: &[u8] = if head.contains("chunked") {
                b"5\r\nhello\r\n0\r\n\r\n"
            } else {
                b"hello"
            };
            let answer = exchange(&mut client, head, body, 0).await;
            assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
            assert!(!answer.contains("connection: close"), "{answer}");
        }
        let again = exchange(&mut client, "GET / HTTP/1.1\r\nHost: x\r\n\r\n", b"", 2).await;
        assert!(again.ends_with("ok"), "{again}");
    });
}

/// The whole of what the server says to `sent` until it closes, and how long it took.
async fn until_closed(sent: &str) -> (String, Duration) {
    let addr = server(HEAD_TIME, std::future::pending()).await;
    let mut client = TcpStream::connect(&addr).await.unwrap();
    let began = Instant::now();
    client.write_all(sent.as_bytes()).await.unwrap();
    let mut answer = String::new();
    client.read_to_string(&mut answer).await.unwrap();
    (answer, began.elapsed())
}

#[test]
fn a_body_not_worth_reading_ends_the_connection_and_the_answer_says_so() {
    run(async {
        let long = "POST /none HTTP/1.1\r\nHost: x\r\nContent-Length: 4194305\r\n\r\n";
        // Asked to go on, the client would send what nobody wants.
        let asks = "POST /none HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\n\
                    Content-Length: 5\r\n\r\n";
        let slow = "POST /none HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhel";
        let broken = "POST /none HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n";
        let (long, asks, slow, broken) = tokio::join!(
            until_closed(long),
            until_closed(asks),
            until_closed(slow),
            until_closed(broken)
        );
        for (answer, _) in [&long, &asks, &slow, &broken] {
            assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
            assert!(answer.contains("connection: close"), "{answer}");
        }
        assert!(long.1 < Duration::from_secs(2), "{:?}", long.1);
        assert!(asks.1 < Duration::from_secs(2), "{:?}", asks.1);
        let given_up = Duration::from_millis(4900)..Duration::from_secs(9);
        assert!(given_up.contains(&slow.1), "{:?}", slow.1);
    });
}

#[test]
fn a_route_reads_its_body_as_it_was_sent() {
    run(async {
        let addr = server(HEAD_TIME, std::future::pending()).await;
        let mut client = TcpStream::connect(&addr).await.unwrap();
        for (body, about) in [("hello", "false Some(5) hello"), ("", "true Some(0) ")] {
            let length = body.len();
            let head =
                format!("POST /about HTTP/1.1\r\nHost: x\r\nContent-Length: {length}\r\n\r\n");
            let answer = exchange(&mut client, &head, body.as_bytes(), about.len()).await;
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
            assert!(answer.ends_with(&format!("\r\n\r\n{about}")), "{answer}");
        }
    });
}

/// A body that does not say its length, of 4 MiB in pieces: read whole. One byte more and it is
/// given up at once, though the client has not ended it.
#[test]
fn a_body_of_unknown_length_is_read_as_far_as_the_longest_one_a_route_takes() {
    run(async {
        let head = "POST /none HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
        let piece = format!("10000\r\n{}\r\n", "a".repeat(0x1_0000));
        let whole = piece.repeat(64);
        let addr = server(HEAD_TIME, std::future::pending()).await;
        let mut client = TcpStream::connect(&addr).await.unwrap();
        let ended = format!("{whole}0\r\n\r\n");
        let answer = exchange(&mut client, head, ended.as_bytes(), 0).await;
        assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
        assert!(!answer.contains("connection: close"), "{answer}");

        let (answer, took) = until_closed(&format!("{head}{whole}1\r\na\r\n")).await;
        assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
        assert!(answer.contains("connection: close"), "{answer}");
        assert!(took < Duration::from_secs(4), "{took:?}");
    });
}

/// A client that keeps its connection does not know that the server is closing: what it asks
/// then is answered, and told that the connection ends. One that asks nothing is just closed.
#[test]
fn a_request_sent_as_the_server_closes_is_answered() {
    const ASK: &str = "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n";
    run(async {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let addr = server(HEAD_TIME, async move { drop(stopped.await) }).await;
        let mut asks = TcpStream::connect(&addr).await.unwrap();
        let mut idle = TcpStream::connect(&addr).await.unwrap();
        for client in [&mut asks, &mut idle] {
            let first = exchange(client, ASK, b"", 2).await;
            assert!(!first.contains("connection: close"), "{first}");
        }
        stop.send(()).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut last = String::new();
        asks.write_all(ASK.as_bytes()).await.unwrap();
        asks.read_to_string(&mut last).await.unwrap();
        assert!(last.starts_with("HTTP/1.1 200"), "{last}");
        assert!(last.contains("connection: close\r\n"), "{last}");
        let mut nothing = [0; 1];
        let closed = idle.read(&mut nothing);
        let closed = tokio::time::timeout(Duration::from_secs(5), closed).await;
        assert_eq!(closed.unwrap().unwrap(), 0);
    });
}
