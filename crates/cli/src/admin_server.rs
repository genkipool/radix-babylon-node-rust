//! The service end of the administration socket, polled from the supervisor's loop.
//!
//! The socket is created 0600 (only the node's user, and root, may talk to it), a stale socket
//! left by a crash is replaced, and each client gets one bounded line and a short time, so a slow
//! or hostile local client cannot stall supervision.

use std::io::{BufRead as _, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

use radix_babylon_node_rust::admin_actions::Caller;
use radixd_admin_core::{MAX_REQUEST_BYTES, Refusal, Request, parse_request};

const CLIENT_TIME: Duration = Duration::from_millis(200);
const CLIENTS_PER_TICK: usize = 8;

pub(crate) struct AdminServer {
    listener: UnixListener,
    path: std::path::PathBuf,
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
        Ok(Self { listener, path })
    }

    /// Waits up to `timeout` for a client: true when one is waiting. A signal or an error ends
    /// the wait early (false), so the caller looks at its flags at once.
    pub(crate) fn wait(&self, timeout: std::time::Duration) -> bool {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let Ok(timeout) = Timespec::try_from(timeout) else {
            return false;
        };
        let mut fds = [PollFd::new(&self.listener, PollFlags::IN)];
        matches!(poll(&mut fds, Some(&timeout)), Ok(n) if n > 0)
    }

    /// The requests waiting now, up to a few per tick, each with the kernel's word on who sent it.
    /// A client that sends nothing readable in time is dropped.
    pub(crate) fn pending(&self) -> Vec<Pending> {
        let mut out = Vec::new();
        for _ in 0..CLIENTS_PER_TICK {
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            if let Ok(p) = read_request(stream) {
                out.push(p);
            }
        }
        out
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

fn read_request(stream: UnixStream) -> std::io::Result<Pending> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(CLIENT_TIME))?;
    stream.set_write_timeout(Some(CLIENT_TIME))?;
    let caller = rustix::net::sockopt::socket_peercred(&stream)
        .ok()
        .map(|c| Caller {
            uid: c.uid.as_raw(),
            pid: c.pid.as_raw_nonzero().get(),
        });
    let mut line = String::new();
    let limit = u64::try_from(MAX_REQUEST_BYTES + 2).unwrap_or(u64::MAX);
    std::io::BufReader::new((&stream).take(limit)).read_line(&mut line)?;
    Ok(Pending {
        request: parse_request(&line),
        caller,
        stream,
    })
}
