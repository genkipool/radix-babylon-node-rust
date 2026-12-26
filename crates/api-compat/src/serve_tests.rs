#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::routing::get;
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

/// A server answering `GET /` with "ok" until `stop` resolves; the test gets its address.
async fn server(head_time: Duration, stop: impl Future<Output = ()> + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let app = Router::new().route("/", get(|| async { "ok" }));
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
        let public = crate::public::Public::new(None, crate::public::Proxies::default());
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
