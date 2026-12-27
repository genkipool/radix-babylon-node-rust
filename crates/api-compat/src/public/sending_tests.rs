use std::sync::LazyLock;
use std::time::Duration;

use axum::Router;
use axum::extract::{Extension, Request};
use axum::routing::get;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::*;
use crate::guard::{GuardedListener, LIMITS};
use crate::public::{Budget, Proxies, Public};
use crate::serve::{Peer, serve_guarded};

/// More than the connection and the system keep of what a client does not read.
const LARGE: usize = 24 << 20;
const SOON: Duration = Duration::from_secs(20);

/// Bytes that show it if a piece is lost, moved or told twice.
static LARGE_BODY: LazyLock<Bytes> = LazyLock::new(|| {
    let part: Vec<u8> = (0..=250).collect();
    let mut body = part.repeat(LARGE / part.len() + 1);
    body.truncate(LARGE);
    body.into()
});

/// A connection to `public`, which answers `/large` and `/small`.
async fn server(public: Public) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let routes = Router::new()
        .route("/large", get(|| async { LARGE_BODY.clone() }))
        .route("/small", get(|| async { "small" }));
    let public = Arc::new(public);
    let app = Router::new().fallback(
        move |Extension(Peer(peer)): Extension<Peer>, request: Request| {
            let (public, routes) = (Arc::clone(&public), routes.clone());
            async move { public.answer(peer, request, routes).await }
        },
    );
    let guarded = GuardedListener::new(listener, LIMITS);
    tokio::spawn(serve_guarded(guarded, app, std::future::pending()));
    address
}

async fn ask(address: std::net::SocketAddr, path: &str) -> TcpStream {
    let mut client = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    client.write_all(request.as_bytes()).await.unwrap();
    client
}

/// The rest of the answer: its head and its body.
async fn rest(client: &mut TcpStream) -> (String, Vec<u8>) {
    let mut all = Vec::new();
    let read = client.read_to_end(&mut all);
    timeout(SOON, read).await.unwrap().unwrap();
    let head = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let body = all.split_off(head);
    (String::from_utf8(all).unwrap().to_lowercase(), body)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_nobody_reads_keeps_its_client_s_turn() {
    let hour = Duration::from_secs(3600);
    let budget = Budget {
        per_second: hour,
        saved: hour,
    };
    let address = server(Public::new(Some(budget), 4, Proxies::default())).await;
    let mut unread = Vec::new();
    for _ in 0..3 {
        let mut client = ask(address, "/large").await;
        client.read_exact(&mut [0; 12]).await.unwrap();
        unread.push(client);
    }
    let mut waiting = ask(address, "/small").await;
    let early = timeout(Duration::from_millis(300), waiting.read_u8()).await;
    assert!(early.is_err(), "{early:?}");

    let (head, body) = rest(&mut unread[0]).await;
    assert!(
        head.contains(&format!("content-length: {LARGE}\r\n")),
        "{head}"
    );
    assert!(body == *LARGE_BODY, "{} bytes, or others", body.len());
    let (_, body) = rest(&mut waiting).await;
    assert_eq!(body, b"small");
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_past_the_memory_for_all_are_refused_until_there_is_room() {
    let mut public = Public::new(None, 4, Proxies::default());
    public.sending = Memory::of(LARGE);
    let address = server(public).await;
    let mut unread = ask(address, "/large").await;
    unread.read_exact(&mut [0; 12]).await.unwrap();
    let (head, body) = rest(&mut ask(address, "/large").await).await;
    assert!(head.starts_with("http/1.1 503"), "{head}");
    assert!(head.contains("retry-after: 1\r\n"), "{head}");
    assert!(body.starts_with(b"{"));
    // A small one needs no room.
    assert_eq!(rest(&mut ask(address, "/small").await).await.1, b"small");

    drop(unread);
    let again = async {
        loop {
            let (head, body) = rest(&mut ask(address, "/large").await).await;
            if head.starts_with("http/1.1 200") {
                return body.len();
            }
        }
    };
    assert_eq!(timeout(SOON, again).await.unwrap(), LARGE);
}

#[test]
fn an_answer_of_one_piece_needs_no_room_and_still_says_its_length() {
    let none = Memory::of(0);
    let of = |size: usize| Response::new(Body::from(vec![0; size]));
    let sent = none.send(of(PIECE), None).unwrap();
    assert_eq!(sent.body().size_hint().exact(), Some(PIECE as u64));
    assert!(none.send(of(PIECE + 1), None).is_none());
}

/// What a route gives piece by piece, without saying how long it will be.
struct Pieces(Vec<Frame<Bytes>>);

impl HttpBody for Pieces {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        Poll::Ready((!self.0.is_empty()).then(|| Ok(self.0.remove(0))))
    }
}

#[tokio::test]
async fn an_answer_of_unknown_length_is_sent_whole_with_what_follows_it() {
    let trailers = axum::http::HeaderMap::from_iter([(
        axum::http::header::ETAG,
        axum::http::HeaderValue::from_static("x"),
    )]);
    let pieces = vec![
        Frame::data(Bytes::from_static(b"whole")),
        Frame::trailers(trailers.clone()),
    ];
    let answer = Response::new(Body::new(Pieces(pieces)));
    let mut sent = Memory::of(LARGE).send(answer, None).unwrap().into_body();
    assert_eq!(
        (sent.size_hint().lower(), sent.size_hint().upper()),
        (0, None)
    );
    let mut next = async || std::future::poll_fn(|cx| Pin::new(&mut sent).poll_frame(cx)).await;
    let data = next().await.unwrap().unwrap().into_data();
    assert_eq!(data.unwrap(), Bytes::from_static(b"whole"));
    let after = next().await.unwrap().unwrap().into_trailers();
    assert_eq!(after.unwrap(), trailers);
    assert!(next().await.is_none());
}
