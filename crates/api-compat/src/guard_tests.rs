#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::time::Duration;

use axum::Router;
use axum::routing::post;
use axum::serve::Listener;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::time::{Instant, timeout};

use super::{GuardedListener, LIMITS, Limits, counted, or_a_pause};
use crate::public::Proxies;

const REQUEST: &[u8] = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n{}";

/// A server answering "ok" behind the guard; the test gets its address.
async fn server(limits: Limits) -> String {
    server_behind(limits, Proxies::default()).await
}

async fn server_behind(limits: Limits, proxies: Proxies) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    // Reads the whole body before answering, as the real routes do.
    let app = Router::new().route("/", post(|_body: axum::body::Bytes| async { "ok" }));
    let guarded = GuardedListener::new(listener, limits).behind(proxies);
    tokio::spawn(crate::serve::serve_guarded(
        guarded,
        app,
        std::future::pending(),
    ));
    addr
}

/// What the server sends before closing or within `wait`: `None` when it sent nothing and
/// kept the connection open that long.
async fn read_for(stream: &mut TcpStream, wait: Duration) -> Option<Vec<u8>> {
    let mut got = Vec::new();
    let mut buf = [0u8; 1024];
    let end = Instant::now() + wait;
    loop {
        match timeout(
            end.saturating_duration_since(Instant::now()),
            stream.read(&mut buf),
        )
        .await
        {
            Err(_) => return (!got.is_empty()).then_some(got),
            Ok(Ok(0) | Err(_)) => return Some(got),
            Ok(Ok(n)) => {
                got.extend_from_slice(&buf[..n]);
                if got.windows(2).any(|w| w == b"ok") {
                    return Some(got);
                }
            }
        }
    }
}

fn answered(bytes: &[u8]) -> bool {
    bytes.starts_with(b"HTTP/1.1 200")
}

fn run(test: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

const LAX: Limits = Limits {
    max_connections: 100,
    per_ip: 100,
    idle: Duration::from_millis(300),
    loopback_unlimited: false,
};

#[test]
fn a_connection_without_traffic_is_closed_after_the_idle_time() {
    run(async {
        let addr = server(LAX).await;
        // Half a request, then nothing: closed after about 300 ms. axum may still say why
        // (400: the body could not be read) before it closes; never a 200.
        let mut half = TcpStream::connect(&addr).await.unwrap();
        half.write_all(b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\n{")
            .await
            .unwrap();
        let started = Instant::now();
        let got = read_for(&mut half, Duration::from_secs(3)).await.unwrap();
        assert!(
            got.is_empty() || got.starts_with(b"HTTP/1.1 400"),
            "{got:?}"
        );
        assert_eq!(
            read_for(&mut half, Duration::from_secs(3)).await,
            Some(Vec::new())
        );
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(250) && waited < Duration::from_secs(2));
        // Nothing at all: closed too.
        let mut silent = TcpStream::connect(&addr).await.unwrap();
        assert_eq!(
            read_for(&mut silent, Duration::from_secs(3)).await,
            Some(Vec::new())
        );
        // An answered keep-alive connection left idle: closed after its answer.
        let mut kept = TcpStream::connect(&addr).await.unwrap();
        kept.write_all(REQUEST).await.unwrap();
        assert!(answered(
            &read_for(&mut kept, Duration::from_secs(3)).await.unwrap()
        ));
        assert_eq!(
            read_for(&mut kept, Duration::from_secs(3)).await,
            Some(Vec::new())
        );
    });
}

#[test]
fn traffic_keeps_a_connection_open_past_the_idle_time() {
    run(async {
        let addr = server(LAX).await;
        let mut slow = TcpStream::connect(&addr).await.unwrap();
        let (head, body) = REQUEST.split_at(REQUEST.len() - 2);
        // 3 pieces 200 ms apart: 600 ms in all, never 300 ms without a byte.
        slow.write_all(head).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        slow.write_all(&body[..1]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        slow.write_all(&body[1..]).await.unwrap();
        assert!(answered(
            &read_for(&mut slow, Duration::from_secs(3)).await.unwrap()
        ));
    });
}

#[test]
fn one_address_gets_at_most_its_share_of_connections() {
    run(async {
        let addr = server(Limits {
            max_connections: 100,
            per_ip: 2,
            idle: Duration::from_secs(10),
            loopback_unlimited: false,
        })
        .await;
        let first = TcpStream::connect(&addr).await.unwrap();
        let _second = TcpStream::connect(&addr).await.unwrap();
        // The third is closed at once.
        let mut third = TcpStream::connect(&addr).await.unwrap();
        third.write_all(REQUEST).await.ok();
        assert_eq!(
            read_for(&mut third, Duration::from_secs(2)).await,
            Some(Vec::new())
        );
        // One fewer, and a new one is served.
        drop(first);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut fourth = TcpStream::connect(&addr).await.unwrap();
        fourth.write_all(REQUEST).await.unwrap();
        assert!(answered(
            &read_for(&mut fourth, Duration::from_secs(3)).await.unwrap()
        ));
        // The one that ended gave back its own place, not the others'.
        let mut fifth = TcpStream::connect(&addr).await.unwrap();
        fifth.write_all(REQUEST).await.ok();
        assert_eq!(
            read_for(&mut fifth, Duration::from_secs(2)).await,
            Some(Vec::new())
        );
    });
}

#[test]
fn clients_on_this_machine_share_no_per_address_limit() {
    run(async {
        let addr = server(super::LIMITS).await;
        let mut held = Vec::new();
        for _ in 0..=super::LIMITS.per_ip {
            held.push(TcpStream::connect(&addr).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut next = TcpStream::connect(&addr).await.unwrap();
        next.write_all(REQUEST).await.unwrap();
        assert!(answered(
            &read_for(&mut next, Duration::from_secs(3)).await.unwrap()
        ));
        drop(held);
    });
}

#[test]
fn the_operator_s_proxy_has_no_per_address_limit() {
    run(async {
        let limits = Limits { per_ip: 0, ..LAX };
        for (named, served) in [([127, 0, 0, 1], true), ([127, 0, 0, 2], false)] {
            let proxies = Proxies::new(vec![(named.into(), 32)]);
            let addr = server_behind(limits, proxies).await;
            let mut client = TcpStream::connect(&addr).await.unwrap();
            client.write_all(REQUEST).await.ok();
            let got = read_for(&mut client, Duration::from_secs(3)).await;
            assert_eq!(answered(&got.unwrap()), served);
        }
    });
}

/// A connection from `from`, one of this machine's addresses.
async fn connect_from(from: &str, to: &str) -> TcpStream {
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind(format!("{from}:0").parse().unwrap()).unwrap();
    socket.connect(to.parse().unwrap()).await.unwrap()
}

/// What a request on a new connection from `from` gets; and the connection.
async fn ask_from(from: &str, to: &str) -> (Option<Vec<u8>>, TcpStream) {
    let mut client = connect_from(from, to).await;
    client.write_all(REQUEST).await.ok();
    let got = read_for(&mut client, Duration::from_secs(2)).await;
    (got, client)
}

#[test]
fn a_crowd_of_one_network_does_not_keep_others_out() {
    run(async {
        let addr = server(Limits {
            max_connections: 4,
            per_ip: 2,
            idle: Duration::from_secs(10),
            loopback_unlimited: false,
        })
        .await;
        let mut crowd = Vec::new();
        for from in ["127.0.1.1", "127.0.1.1", "127.0.1.2", "127.0.1.2"] {
            let (got, client) = ask_from(from, &addr).await;
            assert!(answered(&got.unwrap()));
            crowd.push(client);
        }
        // Another address of that network takes nobody's place.
        assert_eq!(ask_from("127.0.1.3", &addr).await.0, Some(Vec::new()));
        // Another network does, and keeps its own.
        let (got, mut other) = ask_from("127.0.2.1", &addr).await;
        assert!(answered(&got.unwrap()));
        assert_eq!(ask_from("127.0.1.3", &addr).await.0, Some(Vec::new()));
        other.write_all(REQUEST).await.unwrap();
        let again = read_for(&mut other, Duration::from_secs(2)).await;
        assert!(answered(&again.unwrap()));
        // One of the crowd left, no more.
        let mut closed = 0;
        for mut client in crowd {
            let left = read_for(&mut client, Duration::from_millis(100)).await;
            closed += usize::from(left == Some(Vec::new()));
        }
        assert_eq!(closed, 1);
    });
}

#[test]
fn past_the_connection_limit_this_machine_s_client_waits_for_a_free_slot() {
    run(async {
        let addr = server(Limits {
            max_connections: 1,
            per_ip: 10,
            idle: Duration::from_secs(10),
            loopback_unlimited: true,
        })
        .await;
        let holder = TcpStream::connect(&addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut waiting = TcpStream::connect(&addr).await.unwrap();
        waiting.write_all(REQUEST).await.unwrap();
        // Not served while the slot is taken...
        assert_eq!(
            read_for(&mut waiting, Duration::from_millis(500)).await,
            None
        );
        // ...and served once it is free.
        drop(holder);
        assert!(answered(
            &read_for(&mut waiting, Duration::from_secs(3))
                .await
                .unwrap()
        ));
    });
}

#[test]
fn an_answer_still_being_read_is_not_cut_at_the_idle_time() {
    const PIECE: usize = 1 << 20;
    const PIECES: usize = 24;
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let idle = Duration::from_secs(1);
        let mut guarded = GuardedListener::new(listener, Limits { idle, ..LAX });
        let mut client = TcpStream::connect(addr).await.unwrap();
        let (mut served, _) = guarded.accept().await;
        let sending = tokio::spawn(async move {
            served.write_all(&vec![7; PIECE * PIECES]).await?;
            served.shutdown().await?;
            // Kept, so that what ends the client's reading is the shutdown.
            Ok::<_, std::io::Error>(served)
        });
        let started = Instant::now();
        let mut piece = vec![0; PIECE];
        for _ in 0..PIECES {
            client.read_exact(&mut piece).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(started.elapsed() > idle * 2);
        let served = sending.await.unwrap().unwrap();
        let end = timeout(Duration::from_secs(3), client.read(&mut piece)).await;
        assert_eq!(end.unwrap().unwrap(), 0);
        drop(served);
    });
}

/// Who shares a limit with whom: an IPv6 subscriber's /64 is one client, this machine and the
/// proxies have none, however their address is written.
#[test]
fn connections_count_by_subscriber_and_this_machine_s_and_the_proxies_do_not() {
    let proxies = Proxies::new(vec![("203.0.113.7".parse().unwrap(), 32)]);
    let of = |text: &str| counted(text.parse().unwrap(), &LIMITS, &proxies);
    assert!(of("2001:db8:1:2::1").is_some());
    assert_eq!(of("2001:db8:1:2::1"), of("2001:db8:1:2:ffff::9"));
    assert_ne!(of("2001:db8:1:2::1"), of("2001:db8:1:3::1"));
    assert_eq!(of("198.51.100.4"), Some("198.51.100.4".parse().unwrap()));
    assert_eq!(of("::ffff:198.51.100.4"), of("198.51.100.4"));
    for free in [
        "127.0.0.1",
        "::1",
        "::ffff:127.0.0.1",
        "203.0.113.7",
        "::ffff:203.0.113.7",
    ] {
        assert_eq!(of(free), None, "{free}");
    }
    let everyone = Limits {
        loopback_unlimited: false,
        ..LIMITS
    };
    let own = "127.0.0.1".parse().unwrap();
    assert_eq!(counted(own, &everyone, &proxies), Some(own));
}

/// Whoever waits for `accept` may give up half way: the connection it had taken is the next one's.
#[test]
fn a_connection_taken_by_an_accept_that_was_given_up_is_not_lost() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let limits = Limits {
            max_connections: 1,
            ..LIMITS
        };
        let mut guarded = GuardedListener::new(listener, limits);
        let _first = TcpStream::connect(addr).await.unwrap();
        let (held, _) = guarded.accept().await;
        let second = TcpStream::connect(addr).await.unwrap();
        let a_moment = Duration::from_millis(100);
        assert!(timeout(a_moment, guarded.accept()).await.is_err());
        drop(held);
        let (_, from) = timeout(Duration::from_secs(5), guarded.accept())
            .await
            .unwrap();
        assert_eq!(from, second.local_addr().unwrap());
    });
}

#[test]
fn an_accept_that_fails_waits_a_little_before_the_next() {
    run(async {
        let from = Instant::now();
        assert_eq!(or_a_pause(Ok(7)).await, Some(7));
        let refused = std::io::Error::other("no descriptors left");
        assert_eq!(or_a_pause::<u8>(Err(refused)).await, None);
        assert!(from.elapsed() >= Duration::from_millis(50));
    });
}
