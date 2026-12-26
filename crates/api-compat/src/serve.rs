//! Serves the API over a [`GuardedListener`], as `axum::serve` does, plus what it lacks:
//! hyper's limit on the time to send a request head ([`HEAD_TIME`]) needs a timer, which
//! `axum::serve` never sets, so a client sending one byte every few seconds held its connection
//! for ever (the guard's idle limit only sees that bytes keep coming). Every answer also says
//! `X-Content-Type-Options: nosniff`. [`serve_https`] is the same over TLS.

use std::convert::Infallible;
use std::future::Future;
use std::net::IpAddr;
use std::pin::pin;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Request, Response, header};
use axum::serve::Listener as _;
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt as _;

use crate::guard::GuardedListener;

/// The whole time a client has to send a request head, as Kestrel (the Gateway's server) gives.
pub const HEAD_TIME: Duration = Duration::from_secs(30);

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
/// the encryption, and then as long again for its request head.
pub async fn serve_https(
    listener: GuardedListener,
    tls: TlsAcceptor,
    app: Router,
    shutdown: impl Future<Output = ()>,
) {
    serve_for(listener, Some(tls), app, shutdown, HEAD_TIME).await;
}

/// [`serve_guarded`], or [`serve_https`] with `tls`, and `head_time` for a request head.
async fn serve_for(
    mut listener: GuardedListener,
    tls: Option<TlsAcceptor>,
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
                let closed = closed.clone();
                match tls.clone() {
                    None => connections.spawn(connection(io, app, closed, head_time)),
                    Some(tls) => connections.spawn(encrypted(tls, io, app, closed, head_time)),
                };
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    let _ = closing.send(true);
    while connections.join_next().await.is_some() {}
}

/// [`connection`] once `io` is encrypted; closed if that is not done in `head_time`.
async fn encrypted(
    tls: TlsAcceptor,
    io: crate::guard::GuardedIo,
    app: Router,
    mut closing: watch::Receiver<bool>,
    head_time: Duration,
) {
    let agreed = tokio::select! {
        agreed = tokio::time::timeout(head_time, tls.accept(io)) => agreed,
        _ = closing.wait_for(|closing| *closing) => return,
    };
    if let Ok(Ok(io)) = agreed {
        connection(io, app, closing, head_time).await;
    }
}

async fn connection(
    io: impl AsyncRead + AsyncWrite + Unpin,
    app: Router,
    mut closing: watch::Receiver<bool>,
    head_time: Duration,
) {
    let service = hyper::service::service_fn(move |request: Request<Incoming>| {
        let app = app.clone();
        async move {
            let mut answer: Response<Body> = app.oneshot(request.map(Body::new)).await?;
            let nosniff = HeaderValue::from_static("nosniff");
            answer
                .headers_mut()
                .insert(header::X_CONTENT_TYPE_OPTIONS, nosniff);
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
        _ = closing.wait_for(|closing| *closing) => conn.as_mut().graceful_shutdown(),
    }
    let _ = conn.await;
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;
