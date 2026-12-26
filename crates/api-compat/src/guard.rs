//! A listener that keeps abusive clients from holding the server: a connection with no bytes
//! in or out for `idle` is closed (half-sent headers or bodies, and idle keep-alive
//! connections alike); at most `max_connections` are served at once (more wait in the
//! backlog); and one address gets at most `per_ip` of them (more are closed at once), so a
//! single client cannot take every slot, except this machine's own clients, which all share a
//! loopback address, and the reverse proxies the operator names, which bring everyone's. axum's own server sets no timeout: 2000 half-sent requests stayed open
//! indefinitely. A head sent too slowly to trip `idle` is [`crate::serve`]'s to close.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::serve::Listener;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, Sleep};

use crate::public::{Proxies, subscriber};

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

type PerIp = Arc<Mutex<HashMap<IpAddr, usize>>>;

/// A TCP listener with [`Limits`].
#[derive(Debug)]
pub struct GuardedListener {
    inner: TcpListener,
    permits: Arc<Semaphore>,
    per_ip: PerIp,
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
            per_ip: Arc::default(),
            limits,
            proxies: Proxies::default(),
        }
    }

    /// The same, with `proxies` left out of `per_ip`.
    #[must_use]
    pub fn behind(self, proxies: Proxies) -> Self {
        Self { proxies, ..self }
    }
}

/// The client that a connection from `address` counts for in `per_ip`; `None` for one that may
/// have any number.
fn counted(address: IpAddr, limits: &Limits, proxies: &Proxies) -> Option<IpAddr> {
    let own = limits.loopback_unlimited && address.to_canonical().is_loopback();
    (!own && !proxies.names(address)).then(|| subscriber(address))
}

/// One address's place in the per-address count, given back when the connection ends.
#[derive(Debug)]
struct IpSlot {
    per_ip: PerIp,
    ip: IpAddr,
}

impl IpSlot {
    fn take(per_ip: &PerIp, ip: IpAddr, max: usize) -> Option<Self> {
        let mut counts = per_ip.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(ip).or_insert(0);
        if *count >= max {
            return None;
        }
        *count += 1;
        Some(Self {
            per_ip: Arc::clone(per_ip),
            ip,
        })
    }
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut counts = self.per_ip.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                counts.remove(&self.ip);
            }
        }
    }
}

impl Listener for GuardedListener {
    type Io = GuardedIo;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            // The semaphore is never closed; were it, waiting again is all there is to do.
            let Ok(permit) = Arc::clone(&self.permits).acquire_owned().await else {
                continue;
            };
            let (stream, addr) = match self.inner.accept().await {
                Ok(accepted) => accepted,
                // Out of descriptors and the like: wait a little rather than spin.
                Err(error) => {
                    crate::faults::record_connection(&error);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            let slot = match counted(addr.ip(), &self.limits, &self.proxies) {
                None => None,
                Some(client) => match IpSlot::take(&self.per_ip, client, self.limits.per_ip) {
                    Some(slot) => Some(slot),
                    None => continue,
                },
            };
            let io = GuardedIo {
                stream,
                idle: self.limits.idle,
                deadline: Box::pin(tokio::time::sleep(self.limits.idle)),
                _permit: permit,
                _slot: slot,
            };
            return (io, addr);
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
    _slot: Option<IpSlot>,
}

impl GuardedIo {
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
