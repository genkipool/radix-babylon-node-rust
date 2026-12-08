//! The service end of the administration socket, polled from the supervisor's loop.
//!
//! The socket is created 0600 (only the node's user, and root, may talk to it), a stale socket
//! left by a crash is replaced, and each client gets one bounded line and a short time. Nothing
//! here ever waits on a client: connections are non-blocking, each pass reads only what has
//! already arrived, and at most `MAX_OPEN` are kept, so slow or hostile local clients, however
//! many, cannot stall supervision.

use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

use radix_babylon_node_rust::admin_actions::Caller;
use radixd_admin_core::{MAX_REQUEST_BYTES, Refusal, Request, parse_request};

/// The whole time a client has to send its line, however it trickles the bytes.
const CLIENT_TIME: Duration = Duration::from_millis(200);
/// Connections still sending their line after a pass; beyond this the oldest are closed. A
/// client whose line is already whole is always answered.
const MAX_OPEN: usize = 64;
/// New connections taken in one pass; the rest wait in the kernel's queue for the next.
const ACCEPT_PER_PASS: usize = 256;
/// A request line may end with `\r\n`; more than this is too long whatever it holds.
const LINE_LIMIT: u64 = MAX_REQUEST_BYTES as u64 + 2;

pub(crate) struct AdminServer {
    listener: UnixListener,
    path: std::path::PathBuf,
    open: Vec<Incoming>,
}

/// A client whose line has not arrived whole yet.
struct Incoming {
    stream: UnixStream,
    caller: Option<Caller>,
    bytes: Vec<u8>,
    until: Instant,
}

/// What one look at a client found.
#[derive(Debug, PartialEq, Eq)]
enum Progress {
    /// The line is whole (or the client closed, or the limit was reached): answer it.
    Line(String),
    /// Nothing more yet; look again on the next pass.
    Waiting,
    /// Out of time or broken: drop it without an answer.
    Gone,
}

impl AdminServer {
    /// Binds the socket, replacing a stale one. A live one (another `radixd`) is an error.
    pub(crate) fn bind(path: &str) -> std::io::Result<Self> {
        let path = std::path::PathBuf::from(path);
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return Err(std::io::Error::from(std::io::ErrorKind::AddrInUse));
            }
            std::fs::remove_file(&path)?;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            path,
            open: Vec::new(),
        })
    }

    /// Waits up to `timeout` for a new client or for bytes from one already open: true when
    /// there is something to read. A signal or an error ends the wait early (false), so the
    /// caller looks at its flags at once. The wait never outlasts the nearest client deadline,
    /// so a silent client is dropped on time.
    pub(crate) fn wait(&self, timeout: Duration) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let now = Instant::now();
        let timeout = self
            .open
            .iter()
            .map(|c| c.until.saturating_duration_since(now))
            .fold(timeout, Duration::min);
        if timeout.is_zero() && !self.open.is_empty() {
            // A client's time is up: the caller's next pass drops it.
            return true;
        }
        let Ok(timeout) = Timespec::try_from(timeout) else {
            return false;
        };
        let mut fds = Vec::with_capacity(self.open.len() + 1);
        fds.push(PollFd::new(&self.listener, PollFlags::IN));
        fds.extend(
            self.open
                .iter()
                .map(|c| PollFd::new(&c.stream, PollFlags::IN)),
        );
        matches!(poll(&mut fds, Some(&timeout)), Ok(n) if n > 0)
    }

    /// The requests whose line has arrived whole, each with the kernel's word on who sent it.
    /// Never blocks: new clients are taken in, and each open one gives what it has sent so far.
    /// A client past its time, or broken, is dropped without an answer.
    pub(crate) fn pending(&mut self) -> Vec<Pending> {
        let now = Instant::now();
        for _ in 0..ACCEPT_PER_PASS {
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            if let Some(client) = incoming(stream, now) {
                self.open.push(client);
            }
        }
        let mut out = Vec::new();
        let mut still = Vec::with_capacity(self.open.len());
        for mut client in self.open.drain(..) {
            match feed(&mut client, LINE_LIMIT, now) {
                Progress::Line(line) => {
                    // The answer is written blocking, within the client's time; a socket that
                    // refuses these settings is broken and its write just fails.
                    let _ = client.stream.set_nonblocking(false);
                    let _ = client.stream.set_write_timeout(Some(CLIENT_TIME));
                    out.push(Pending {
                        // The newline ends the line; it is not part of the request's size.
                        request: parse_request(line.trim_end_matches(['\n', '\r'])),
                        caller: client.caller,
                        stream: client.stream,
                    });
                }
                Progress::Waiting => still.push(client),
                Progress::Gone => {}
            }
        }
        // Only clients still sending count against the cap; the oldest go first.
        let over = still.len().saturating_sub(MAX_OPEN);
        self.open = still.split_off(over);
        out
    }
}

fn incoming(stream: UnixStream, now: Instant) -> Option<Incoming> {
    stream.set_nonblocking(true).ok()?;
    let caller = rustix::net::sockopt::socket_peercred(&stream)
        .ok()
        .map(|c| Caller {
            uid: c.uid.as_raw(),
            pid: c.pid.as_raw_nonzero().get(),
        });
    Some(Incoming {
        stream,
        caller,
        bytes: Vec::new(),
        until: now + CLIENT_TIME,
    })
}

/// Reads what the client has sent without waiting: up to the first newline, at most `limit`
/// bytes in all. Bytes past the limit are not read; the request is then too long anyway.
fn feed(client: &mut Incoming, limit: u64, now: Instant) -> Progress {
    let mut chunk = [0_u8; 512];
    loop {
        let room = usize::try_from(limit)
            .unwrap_or(usize::MAX)
            .saturating_sub(client.bytes.len());
        if room == 0 {
            return Progress::Line(String::from_utf8_lossy(&client.bytes).into_owned());
        }
        let want = room.min(chunk.len());
        match client.stream.read(&mut chunk[..want]) {
            Ok(0) => return Progress::Line(String::from_utf8_lossy(&client.bytes).into_owned()),
            Ok(n) => {
                let got = &chunk[..n];
                if let Some(end) = got.iter().position(|&b| b == b'\n') {
                    client.bytes.extend_from_slice(&got[..=end]);
                    return Progress::Line(String::from_utf8_lossy(&client.bytes).into_owned());
                }
                client.bytes.extend_from_slice(got);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                return if now >= client.until {
                    Progress::Gone
                } else {
                    Progress::Waiting
                };
            }
            Err(_) => return Progress::Gone,
        }
    }
}

/// One request read from a client, still waiting for its answer.
pub(crate) struct Pending {
    stream: UnixStream,
    /// The request, or the refusal to send back.
    pub(crate) request: Result<Request, Refusal>,
    /// Who sent it, when the kernel says.
    pub(crate) caller: Option<Caller>,
}

impl Pending {
    /// Sends the answer line; a client that left is not an error.
    pub(crate) fn answer(mut self, reply: &str) {
        let _ = self.stream.write_all(format!("{reply}\n").as_bytes());
    }
}

impl Drop for AdminServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
#[path = "admin_server_tests.rs"]
mod tests;
