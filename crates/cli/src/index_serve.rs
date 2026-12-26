//! The API's listeners: its own, for this machine, where every request passes the `Host` check
//! (see `radixd_api_compat::host`), and the public one, where every client has its share of the
//! work (see `radixd_api_compat::public`). Both answer from the index once it is open,
//! `NotSyncedUpError` before.

use std::io;
use std::net::{IpAddr, Ipv4Addr, TcpListener};

use axum::extract::Request;
use axum::response::Response;
use radixd_api_compat::guard::{GuardedListener, LIMITS, Limits};
use radixd_api_compat::public::{Budget, Proxies, Public};
use radixd_api_compat::serve::{Peer, serve_guarded};

use super::*;

/// The API's runtime: 2 async threads and at most `read_threads` (at least 1) for index reads.
pub(super) fn api_runtime(read_threads: usize) -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(read_threads.max(1))
        .enable_all()
        .build()
}

/// `[public]`, as the listener takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublicSettings {
    pub(crate) bind: String,
    /// Each client's share of the read threads; without it, no client has any limit.
    pub(crate) budget: Option<Budget>,
    pub(crate) proxies: Proxies,
}

/// The public address, taken, and what it needs to answer.
pub(super) struct PublicListener {
    listener: TcpListener,
    settings: PublicSettings,
}

/// The addresses the API answers at.
pub(super) struct Listeners {
    /// This machine's clients'.
    pub(super) own: TcpListener,
    pub(super) public: Option<PublicListener>,
}

/// Takes `address`, for tokio.
pub(super) fn listen(address: SocketAddr) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Takes `address`; every IPv4 one of a machine without IPv6 when it is every IPv6 one.
fn listen_to_all(address: SocketAddr) -> io::Result<TcpListener> {
    use io::ErrorKind::{AddrInUse, PermissionDenied};
    listen(address).or_else(|e| {
        let taken = matches!(e.kind(), AddrInUse | PermissionDenied);
        if taken || address.ip() != IpAddr::from(std::net::Ipv6Addr::UNSPECIFIED) {
            return Err(e);
        }
        listen((Ipv4Addr::UNSPECIFIED, address.port()).into())
    })
}

/// Takes the public address, if one is asked for, and says which it is or why it could not be
/// taken: this machine's clients are answered either way.
pub(super) fn open_public(
    settings: Option<&PublicSettings>,
) -> (Option<PublicListener>, Option<io::Result<SocketAddr>>) {
    let Some(settings) = settings else {
        return (None, None);
    };
    let bound = (settings.bind.parse())
        .map_err(|_| io::ErrorKind::InvalidInput.into())
        .and_then(listen_to_all)
        .and_then(|listener| Ok((listener.local_addr()?, listener)));
    match bound {
        Ok((address, listener)) => {
            let settings = settings.clone();
            (
                Some(PublicListener { listener, settings }),
                Some(Ok(address)),
            )
        }
        Err(e) => (None, Some(Err(e))),
    }
}

type Ready = Arc<OnceLock<axum::Router>>;

/// The answer to `request`: the index's once it is open.
async fn answer(ready: &Ready, request: Request) -> Response {
    match ready.get() {
        Some(routes) => match routes.clone().oneshot(request).await {
            Ok(answer) => answer,
            Err(never) => match never {},
        },
        None => waiting_for_index(),
    }
}

/// Serves the API until `stop`: from the index once `ready`, `NotSyncedUpError` before.
/// Index reads run on at most `read_threads` threads (`[index] api_read_threads`); more wait
/// their turn, so a busy API cannot take the CPU the node needs.
pub(super) fn serve(
    listeners: Listeners,
    ready: &Ready,
    stop: &Arc<AtomicBool>,
    hosts: HostRule,
    read_threads: usize,
) {
    let Ok(runtime) = api_runtime(read_threads) else {
        return;
    };
    let stopped = || {
        let stop = Arc::clone(stop);
        async move {
            while !stop.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    };
    let own = async {
        let Ok(listener) = tokio::net::TcpListener::from_std(listeners.own) else {
            return;
        };
        let ready = Arc::clone(ready);
        let app = axum::Router::new().fallback(move |request: Request| {
            let ready = Arc::clone(&ready);
            let host = request.headers().get(axum::http::header::HOST);
            let allowed = hosts.allows(host.map(axum::http::HeaderValue::as_bytes));
            async move {
                if !allowed {
                    return radixd_api_compat::host::refused();
                }
                answer(&ready, request).await
            }
        });
        serve_guarded(GuardedListener::new(listener, LIMITS), app, stopped()).await;
    };
    let public = async {
        if let Some(public) = listeners.public {
            serve_public(public, ready, stopped()).await;
        }
    };
    runtime.block_on(async { tokio::join!(own, public) });
}

/// Serves the API to other machines until `stopped`.
async fn serve_public(public: PublicListener, ready: &Ready, stopped: impl Future<Output = ()>) {
    let PublicListener { listener, settings } = public;
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    let limits = match settings.budget {
        Some(_) => LIMITS,
        None => Limits {
            per_ip: usize::MAX,
            ..LIMITS
        },
    };
    let guarded = GuardedListener::new(listener, limits).behind(settings.proxies.clone());
    let public = Arc::new(Public::new(settings.budget, settings.proxies));
    let ready = Arc::clone(ready);
    let app = axum::Router::new().fallback(
        move |axum::Extension(Peer(peer)): axum::Extension<Peer>, request: Request| {
            let (public, ready) = (Arc::clone(&public), Arc::clone(&ready));
            let routes = axum::Router::new().fallback(move |request: Request| {
                let ready = Arc::clone(&ready);
                async move { answer(&ready, request).await }
            });
            async move { public.answer(peer, request, routes).await }
        },
    );
    serve_guarded(guarded, app, stopped).await;
}

#[cfg(test)]
#[path = "index_serve_tests.rs"]
mod tests;
