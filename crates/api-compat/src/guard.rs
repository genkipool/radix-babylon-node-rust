//! A listener that keeps abusive clients from holding the server: a connection with no bytes
//! in or out for `idle` is closed (half-sent headers or bodies, and idle keep-alive
//! connections alike); at most `max_connections` are served at once; and one address gets at most
//! `per_ip` of them (more are closed at once), except this machine's own clients, which all share
//! a loopback address, and the reverse proxies the operator names, which bring everyone's.
//!
//! With every connection taken, a new one gets the place of one of the network with most (see
//! `places`), so that no crowd of addresses keeps out whoever has few; it is closed itself if
//! no network has more than its own.
//!
//! axum's own server sets no timeout: 2000 half-sent requests stayed open indefinitely. A head
//! sent too slowly to trip `idle` is [`crate::serve`]'s to close.

mod places;

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::serve::Listener;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, Sleep};

use crate::public::{Proxies, subscriber};
use places::{Place, Places};

/// The guard's limits.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Connections open at once, whoever they are from.
    pub max_connections: usize,
    /// Connections open at once from one client.
    pub per_ip: usize,
    /// How long a connection may go with nothing moving through it before it is closed.
    pub idle: Duration,
    /// Whether clients on this machine (a loopback address) are left out of `per_ip`: they all
    /// share one address, so the limit would be one for every local client together.
    pub loopback_unlimited: bool,
}

/// 1024 connections, 64 per address other than this machine's, closed after 30 s without
/// traffic (Kestrel, the Gateway's server, waits 30 s for request headers).
pub const LIMITS: Limits = Limits {
    max_connections: 1024,
    per_ip: 64,
    idle: Duration::from_secs(30),
    loopback_unlimited: true,
};

/// A connection let in that waits for the one that leaves to end.
#[derive(Debug)]
struct Entering {
    stream: TcpStream,
    from: SocketAddr,
    place: Option<Place>,
}

/// A TCP listener with [`Limits`].
#[derive(Debug)]
pub struct GuardedListener {
    inner: TcpListener,
    permits: Arc<Semaphore>,
    places: Places,
    /// Kept here because `accept` may be dropped half way.
    entering: Option<Entering>,
    limits: Limits,
    proxies: Proxies,
}

impl GuardedListener {
    /// Guards `inner` with `limits`, believing no proxy about who the client is.
    #[must_use]
    pub fn new(inner: TcpListener, limits: Limits) -> Self {
        Self {
            inner,
            permits: Arc::new(Semaphore::new(limits.max_connections)),
            places: Places::default(),
            entering: None,
            limits,
            proxies: Proxies::default(),
        }
    }

    /// The same, with `proxies` left out of `per_ip`.
    #[must_use]
    pub fn behind(self, proxies: Proxies) -> Self {
        Self { proxies, ..self }
    }

    /// The next connection there is a place for, or will be once another ends.
    async fn next(&self) -> Entering {
        loop {
            let accepted = self.inner.accept().await;
            let Some((stream, from)) = or_a_pause(accepted).await else {
                continue;
            };
            let client = counted(from.ip(), &self.limits, &self.proxies);
            let place = client.map(|client| self.places.take(client, self.limits.per_ip));
            // `Some(None)`: a client that has all it may.
            let place = match place {
                None => None,
                Some(Some(place)) => Some(place),
                Some(None) => continue,
            };
            if self.permits.available_permits() == 0 {
                crate::faults::record_full();
                // This machine's own and the proxies wait for whoever ends first.
                if !self.places.make_room(place.as_ref()) && place.is_some() {
                    continue;
                }
            }
            return Entering {
                stream,
                from,
                place,
            };
        }
    }
}

/// What was accepted; `None` when it failed, out of descriptors and the like: the operator is told
/// and there is a little wait, not to spin.
async fn or_a_pause<T>(accepted: io::Result<T>) -> Option<T> {
    if let Err(error) = &accepted {
        crate::faults::record_connection(error);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    accepted.ok()
}

/// The client that a connection from `address` counts for in `per_ip`; `None` for one that may
/// have any number.
fn counted(address: IpAddr, limits: &Limits, proxies: &Proxies) -> Option<IpAddr> {
    let own = limits.loopback_unlimited && address.to_canonical().is_loopback();
    (!own && !proxies.names(address)).then(|| subscriber(address))
}

impl Listener for GuardedListener {
    type Io = GuardedIo;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            if self.entering.is_none() {
                self.entering = Some(self.next().await);
            }
            // The semaphore is never closed; were it, waiting again is all there is to do.
            let Ok(permit) = Arc::clone(&self.permits).acquire_owned().await else {
                continue;
            };
            let Some(entering) = self.entering.take() else {
                continue;
            };
            let io = GuardedIo {
                stream: entering.stream,
                idle: self.limits.idle,
                deadline: Box::pin(tokio::time::sleep(self.limits.idle)),
                _permit: permit,
                place: entering.place,
            };
            return (io, entering.from);
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}

/// A connection that fails once nothing has moved through it for `idle`.
#[derive(Debug)]
pub struct GuardedIo {
    stream: TcpStream,
    idle: Duration,
    deadline: Pin<Box<Sleep>>,
    _permit: OwnedSemaphorePermit,
    place: Option<Place>,
}

impl GuardedIo {
    /// Notified when the connection has to end to make room; `None` for one that never has to.
    pub(crate) fn leave(&self) -> Option<Arc<Notify>> {
        self.place.as_ref().map(Place::leave)
    }

    fn moved(&mut self) {
        let next = Instant::now() + self.idle;
        self.deadline.as_mut().reset(next);
    }

    /// When the stream has nothing for now: the timeout if it has passed.
    fn expired<T>(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<T>> {
        match self.deadline.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "no traffic on the connection",
            ))),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncRead for GuardedIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        match Pin::new(&mut this.stream).poll_read(cx, buf) {
            Poll::Ready(result) => {
                if buf.filled().len() > before {
                    this.moved();
                }
                Poll::Ready(result)
            }
            Poll::Pending => this.expired(cx),
        }
    }
}

impl AsyncWrite for GuardedIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.stream).poll_write(cx, buf) {
            Poll::Ready(Ok(n)) => {
                if n > 0 {
                    this.moved();
                }
                Poll::Ready(Ok(n))
            }
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => this.expired(cx),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
