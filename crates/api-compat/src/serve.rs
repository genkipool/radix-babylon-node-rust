//! Serves the API over a [`GuardedListener`], as `axum::serve` does, plus what it lacks:
//! hyper's limit on the time to send a request head ([`HEAD_TIME`]) needs a timer, which
//! `axum::serve` never sets, so a client sending one byte every few seconds held its connection
//! for ever (the guard's idle limit only sees that bytes keep coming). Every answer also says
//! `X-Content-Type-Options: nosniff`. [`serve_https`] is the same over TLS.

mod unread;

use std::convert::Infallible;
use std::future::Future;
use std::net::IpAddr;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Request, Response, header};
use axum::serve::Listener as _;
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, watch};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt as _;

use crate::guard::GuardedListener;
use crate::public::Public;

/// What an encrypted connection needs: the certificate's side of it, and who may open one.
type Door = (TlsAcceptor, Arc<Public>);

/// The whole time a client has to send a request head, as Kestrel (the Gateway's server) gives.
pub const HEAD_TIME: Duration = Duration::from_secs(30);

/// How long an open connection may still bring a request once the server closes. The client that
/// sent one does not know yet: cut at once, it would get no answer. The answer tells it that the
/// connection ends there.
const LAST_REQUEST: Duration = Duration::from_millis(250);

/// The address a request's connection came from, among the request's extensions.
#[derive(Debug, Clone, Copy)]
pub struct Peer(pub IpAddr);

/// Answers `app` on `listener` until `shutdown` ends, then lets open requests finish.
pub async fn serve_guarded(
    listener: GuardedListener,
    app: Router,
    shutdown: impl Future<Output = ()>,
) {
    serve_for(listener, None, app, shutdown, HEAD_TIME).await;
}

/// [`serve_guarded`] with every connection inside `tls`. A client has [`HEAD_TIME`] to agree on
/// the encryption, which `public` charges it for, and then as long again for its request head.
pub async fn serve_https(
    listener: GuardedListener,
    (tls, public): (TlsAcceptor, Arc<Public>),
    app: Router,
    shutdown: impl Future<Output = ()>,
) {
    serve_for(listener, Some((tls, public)), app, shutdown, HEAD_TIME).await;
}

/// [`serve_guarded`], or [`serve_https`] with a `door`, and `head_time` for a request head.
async fn serve_for(
    mut listener: GuardedListener,
    door: Option<Door>,
    app: Router,
    shutdown: impl Future<Output = ()>,
    head_time: Duration,
) {
    let (closing, closed) = watch::channel(false);
    let mut connections = tokio::task::JoinSet::new();
    let mut shutdown = pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            (io, from) = listener.accept() => {
                let app = app.clone().layer(axum::Extension(Peer(from.ip())));
                let (closed, door, from) = (closed.clone(), door.clone(), from.ip());
                let leave = io.leave();
                let served = async move {
                    match door {
                        None => connection(io, app, closed, head_time).await,
                        Some(door) => encrypted(door, (io, from), app, closed, head_time).await,
                    }
                };
                connections.spawn(until_left(served, leave));
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    let _ = closing.send(true);
    while connections.join_next().await.is_some() {}
}

/// `served`, cut short if its connection is asked to leave.
async fn until_left(served: impl Future<Output = ()>, leave: Option<Arc<Notify>>) {
    let Some(leave) = leave else {
        return served.await;
    };
    tokio::select! {
        () = served => {}
        () = leave.notified() => {}
    }
}

/// [`connection`] once `io` is encrypted; closed if that is not done in `head_time`, or if its
/// client has opened too many.
async fn encrypted(
    (tls, public): Door,
    (io, from): (crate::guard::GuardedIo, IpAddr),
    app: Router,
    mut closing: watch::Receiver<bool>,
    head_time: Duration,
) {
    let agreed = tokio::select! {
        agreed = tokio::time::timeout(head_time, public.opened(from, tls.accept(io))) => agreed,
        _ = closing.wait_for(|closing| *closing) => return,
    };
    if let Ok(Some(Ok(io))) = agreed {
        connection(io, app, closing, head_time).await;
    }
}

async fn connection(
    io: impl AsyncRead + AsyncWrite + Unpin,
    app: Router,
    mut closing: watch::Receiver<bool>,
    head_time: Duration,
) {
    let ending = closing.clone();
    let service = hyper::service::service_fn(move |request: Request<Incoming>| {
        let (app, ending) = (app.clone(), ending.clone());
        async move {
            let (request, unread) = unread::watched(request);
            let mut answer: Response<Body> = app.oneshot(request).await?;
            unread.settle(&mut answer).await;
            let nosniff = HeaderValue::from_static("nosniff");
            answer
                .headers_mut()
                .insert(header::X_CONTENT_TYPE_OPTIONS, nosniff);
            if *ending.borrow() {
                let close = HeaderValue::from_static("close");
                answer.headers_mut().insert(header::CONNECTION, close);
            }
            Ok::<_, Infallible>(answer)
        }
    });
    let mut http1 = hyper::server::conn::http1::Builder::new();
    http1
        .timer(TokioTimer::new())
        .header_read_timeout(head_time);
    let mut conn = pin!(http1.serve_connection(TokioIo::new(io), service));
    tokio::select! {
        _ = conn.as_mut() => return,
        _ = closing.wait_for(|closing| *closing) => {}
    }
    if tokio::time::timeout(LAST_REQUEST, conn.as_mut())
        .await
        .is_err()
    {
        conn.as_mut().graceful_shutdown();
        let _ = conn.await;
    }
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;
