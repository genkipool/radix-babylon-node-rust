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
use radixd_api_compat::serve::{Peer, serve_guarded, serve_https};
use radixd_api_compat::tls::Certificate;

use super::*;

/// How often the certificate's files are looked at again: a renewed one, or one put right, is
/// used without a restart.
const CERTIFICATE_LOOK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 60_000 });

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
    /// The PEM files of the certificate and of its key: HTTPS. Without them, HTTP in clear.
    pub(crate) certificate: Option<(String, String)>,
}

/// The public address, taken, and what it needs to answer.
pub(super) struct PublicListener {
    listener: TcpListener,
    settings: PublicSettings,
    events: Arc<Mutex<Vec<Event>>>,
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
    events: &Arc<Mutex<Vec<Event>>>,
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
            let public = PublicListener {
                listener,
                settings: settings.clone(),
                events: Arc::clone(events),
            };
            (Some(public), Some(Ok(address)))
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
    events: &Mutex<Vec<Event>>,
) {
    let runtime = match api_runtime(read_threads) {
        Ok(runtime) => runtime,
        Err(e) => return say(events, Event::ApiStopped(e.to_string())),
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
        let listener = match tokio::net::TcpListener::from_std(listeners.own) {
            Ok(listener) => listener,
            Err(e) => return say(events, Event::ApiStopped(e.to_string())),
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

/// The public listener's limits: without a budget, no address has a limit of its own.
fn public_limits(budget: Option<Budget>) -> Limits {
    let per_ip = budget.map_or(usize::MAX, |_| LIMITS.per_ip);
    Limits { per_ip, ..LIMITS }
}

/// Serves the API to other machines until `stopped`.
async fn serve_public(public: PublicListener, ready: &Ready, stopped: impl Future<Output = ()>) {
    let PublicListener {
        listener,
        settings,
        events,
    } = public;
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(e) => return say(&events, Event::ApiStopped(e.to_string())),
    };
    let guarded = GuardedListener::new(listener, public_limits(settings.budget))
        .behind(settings.proxies.clone());
    let public = Arc::new(Public::new(settings.budget, settings.proxies));
    let ready = Arc::clone(ready);
    let door = Arc::clone(&public);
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
    let Some((chain, key)) = settings.certificate else {
        return serve_guarded(guarded, app, stopped).await;
    };
    let certificate = Certificate::new(chain.into(), key.into());
    match certificate.acceptor() {
        Ok(tls) => tokio::select! {
            () = serve_https(guarded, (tls, door), app, stopped) => {}
            () = keep_certificate(&certificate, &events) => {}
        },
        Err(error) => say(&events, Event::CertificateError { error, kept: false }),
    }
}

/// This machine's clock, in Unix seconds.
fn unix_now() -> i64 {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

/// Reads the certificate now and every [`CERTIFICATE_LOOK`], for ever; says when a new one takes
/// over and, once for each reason, why one cannot be used or that its dates are against it.
async fn keep_certificate(certificate: &Certificate, events: &Mutex<Vec<Event>>) {
    let mut told = None;
    let mut told_dates = None;
    let mut first = true;
    loop {
        match certificate.reload() {
            Ok(new) => {
                if new && !first {
                    say(events, Event::NewCertificate);
                }
                if new {
                    told_dates = None;
                }
                told = None;
            }
            Err(error) if told.as_ref() != Some(&error) => {
                told = Some(error.clone());
                let kept = certificate.is_ready();
                say(events, Event::CertificateError { error, kept });
            }
            Err(_) => {}
        }
        if let Some(standing) = certificate.validity().map(|dates| dates.at(unix_now())) {
            let kind = std::mem::discriminant(&standing);
            let changed = told_dates.replace(kind) != Some(kind);
            if changed && !matches!(standing, Standing::Good(_)) {
                say(events, Event::CertificateDates(standing));
            }
        }
        first = false;
        tokio::time::sleep(CERTIFICATE_LOOK).await;
    }
}

#[cfg(test)]
#[path = "index_serve_tests.rs"]
mod tests;
