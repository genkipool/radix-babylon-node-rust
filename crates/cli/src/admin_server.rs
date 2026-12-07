//! The service end of the administration socket, polled from the supervisor's loop.
//!
//! The socket is created 0600 (only the node's user, and root, may talk to it), a stale socket
//! left by a crash is replaced, and each client gets one bounded line and a short time, so a slow
//! or hostile local client cannot stall supervision.

use std::io::{BufRead as _, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

use radixd_admin_core::{MAX_REQUEST_BYTES, Request, Status, encode, parse_request};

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

    /// Answers the clients waiting now, up to a few per tick.
    pub(crate) fn serve(&self, status: &dyn Fn() -> Status) {
        for _ in 0..CLIENTS_PER_TICK {
            let Ok((stream, _)) = self.listener.accept() else {
                return;
            };
            let _ = answer(stream, status);
        }
    }
}

impl Drop for AdminServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn answer(mut stream: UnixStream, status: &dyn Fn() -> Status) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(CLIENT_TIME))?;
    stream.set_write_timeout(Some(CLIENT_TIME))?;
    let mut line = String::new();
    let limit = u64::try_from(MAX_REQUEST_BYTES + 2).unwrap_or(u64::MAX);
    std::io::BufReader::new((&stream).take(limit)).read_line(&mut line)?;
    let reply = match parse_request(&line) {
        Ok(Request::Status) => encode(&status()),
        Err(refusal) => encode(&refusal),
    };
    stream.write_all(format!("{reply}\n").as_bytes())
}
