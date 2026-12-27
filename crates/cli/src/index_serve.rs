//! The API's listeners: its own, for this machine, where every request passes the `Host` check
//! (see `radixd_api_compat::host`), and the public one, where every client has its share of the
//! work (see `radixd_api_compat::public`). Both answer from the index while it is open,
//! `NotSyncedUpError` meanwhile.

use std::io;
use std::net::{IpAddr, Ipv4Addr, TcpListener};

use axum::extract::Request;
use axum::response::Response;
use radixd_api_compat::guard::{GuardedListener, LIMITS, Limits};
use radixd_api_compat::public::{Budget, Proxies, Public};
use radixd_api_compat::serve::{Peer, serve_guarded, serve_https};
use radixd_api_compat::tls::Certificate;

use super::*;
use crate::index_keep::PAUSES;
use crate::pauses::Pauses;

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

/// The public address, taken or not, and what it needs to answer.
pub(super) struct PublicListener {
    listener: io::Result<TcpListener>,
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

/// Takes the public address `bind`.
fn take_public(bind: &str) -> io::Result<TcpListener> {
    let address = (bind.parse()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    listen_to_all(address)
}

impl PublicListener {
    /// Takes the public address now, before others can.
    pub(super) fn new(settings: PublicSettings) -> Self {
        let listener = take_public(&settings.bind);
        Self { listener, settings }
    }
}

/// The public address, for tokio: `first` or, while it cannot be had, another try after a
/// pause, each told. This machine's clients are answered meanwhile.
async fn taken(
    first: io::Result<TcpListener>,
    bind: &str,
    events: &Mutex<Vec<Event>>,
) -> (SocketAddr, tokio::net::TcpListener) {
    let mut pauses = Pauses::new(PAUSES);
    let mut listener = first;
    loop {
        let ready =
            listener.and_then(|l| Ok((l.local_addr()?, tokio::net::TcpListener::from_std(l)?)));
        let reason = match ready {
            Ok(ready) => return ready,
            Err(e) => e.to_string(),
        };
        let again = pauses.take();
        let bind_text = bind.to_owned();
        say(
            events,
            Event::NoPublic {
                bind: bind_text,
                reason,
                again,
            },
        );
        tokio::time::sleep(again).await;
        listener = take_public(bind);
    }
}

/// The answer to `request`: the index's while it is open.
async fn answer(ready: &Door, request: Request) -> Response {
    match ready.routes() {
        Some(routes) => match routes.oneshot(request).await {
            Ok(answer) => answer,
            Err(never) => match never {},
        },
        None => waiting_for_index(),
    }
}

/// Serves the API until `stop`: from the index while `ready` has it, `NotSyncedUpError` meanwhile.
/// Index reads run on at most `read_threads` threads (`[index] api_read_threads`); more wait
/// their turn, so a busy API cannot take the CPU the node needs.
pub(super) fn serve(
    listeners: Listeners,
    ready: &Arc<Door>,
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
            serve_public((public, read_threads), ready, events, stopped).await;
        }
    };
    runtime.block_on(async { tokio::join!(own, public) });
}

/// The public listener's limits: without a budget, no address has a limit of its own.
fn public_limits(budget: Option<Budget>) -> Limits {
    let per_ip = budget.map_or(usize::MAX, |_| LIMITS.per_ip);
    Limits { per_ip, ..LIMITS }
}

/// Serves the API to other machines, with `read_threads` between them all, until `stopped`.
async fn serve_public<F: Future<Output = ()>>(
    (public, read_threads): (PublicListener, usize),
    ready: &Arc<Door>,
    events: &Mutex<Vec<Event>>,
    stopped: impl Fn() -> F,
) {
    let PublicListener { listener, settings } = public;
    let (address, listener) = tokio::select! {
        taken = taken(listener, &settings.bind, events) => taken,
        () = stopped() => return,
    };
    let open = Event::PublicOpen {
        address,
        https: settings.certificate.is_some(),
        work: settings.budget.map(|b| b.per_second),
    };
    let guarded = GuardedListener::new(listener, public_limits(settings.budget))
        .behind(settings.proxies.clone());
    let public = Arc::new(Public::new(settings.budget, read_threads, settings.proxies));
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
        say(events, open);
        return serve_guarded(guarded, app, stopped()).await;
    };
    let certificate = Certificate::new(chain.into(), key.into());
    match certificate.acceptor() {
        Ok(tls) => tokio::select! {
            () = serve_https(guarded, (tls, door), app, stopped()) => {}
            () = keep_certificate(&certificate, open, events) => {}
        },
        Err(error) => say(events, Event::CertificateError { error, kept: false }),
    }
}

/// This machine's clock, in Unix seconds.
fn unix_now() -> i64 {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

/// Reads the certificate now and every [`CERTIFICATE_LOOK`], for ever, and tells what it finds.
async fn keep_certificate(certificate: &Certificate, open: Event, events: &Mutex<Vec<Event>>) {
    let mut looks = Looks::new(open);
    loop {
        looks.look(certificate, events);
        tokio::time::sleep(CERTIFICATE_LOOK).await;
    }
}

/// What the looks at the certificate have told so far.
struct Looks {
    /// To be said with the first certificate that can be used.
    open: Option<Event>,
    /// Why the last one could not be used, if it could not.
    told: Option<TlsError>,
    /// The kind of standing last seen in the dates of the one in use.
    dates: Option<std::mem::Discriminant<Standing>>,
}

impl Looks {
    const fn new(open: Event) -> Self {
        Self {
            open: Some(open),
            told: None,
            dates: None,
        }
    }

    /// Reads the certificate again; says that the address is open with the first that can be
    /// used, when a new one takes over and, once for each reason, why one cannot be used or that
    /// its dates are against it.
    fn look(&mut self, certificate: &Certificate, events: &Mutex<Vec<Event>>) {
        match certificate.reload() {
            Ok(new) => {
                if new {
                    say(events, self.open.take().unwrap_or(Event::NewCertificate));
                    self.dates = None;
                } else if self.told.is_some() {
                    say(events, Event::CertificateRestored);
                }
                self.told = None;
            }
            Err(error) if self.told.as_ref() != Some(&error) => {
                self.told = Some(error.clone());
                let kept = certificate.is_ready();
                say(events, Event::CertificateError { error, kept });
            }
            Err(_) => {}
        }
        if let Some(standing) = certificate.validity().map(|dates| dates.at(unix_now())) {
            let kind = std::mem::discriminant(&standing);
            let changed = self.dates.replace(kind) != Some(kind);
            if changed && !matches!(standing, Standing::Good(_)) {
                say(events, Event::CertificateDates(standing));
            }
        }
    }
}

#[cfg(test)]
#[path = "index_serve_tests.rs"]
mod tests;
