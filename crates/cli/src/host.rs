//! The machine the commands act on (files, HTTP, the administration socket, programs, time,
//! randomness), behind one trait so commands are testable without a machine.

/// Why a file could not be read, as the operator can act on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// No such file.
    NotFound,
    /// The process may not read it.
    PermissionDenied,
    /// It is not UTF-8 text.
    NotText,
    /// Anything else the system reported.
    Other,
}

impl ReadError {
    /// The catalog id of this error's sentence (it takes a `path` argument).
    #[must_use]
    pub const fn message_id(self) -> &'static str {
        match self {
            Self::NotFound => "read-not-found",
            Self::PermissionDenied => "read-permission-denied",
            Self::NotText => "read-not-text",
            Self::Other => "read-other",
        }
    }
}

/// Why a file could not be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteError {
    /// The process may not write there.
    PermissionDenied,
    /// It is not a file, or a link another user made is on the way to it.
    Redirected,
    /// It is no longer the file that was read.
    Changed,
    /// Anything else the system reported (full disk, read-only file system…).
    Other,
}

impl WriteError {
    /// The catalog id of this error's sentence (it takes a `path` argument).
    #[must_use]
    pub const fn message_id(self) -> &'static str {
        match self {
            Self::PermissionDenied => "write-permission-denied",
            Self::Redirected => "write-redirected",
            Self::Changed => "write-changed",
            Self::Other => "write-other",
        }
    }
}

/// The machine the commands act on: the real one in the binary, a fake in the tests.
pub trait Host {
    /// The whole file.
    ///
    /// # Errors
    /// Why it could not be read.
    fn read(&self, path: &str) -> Result<String, ReadError>;
    /// Replaces the whole file, which held `was` when it was read, atomically, keeping the
    /// previous one as `<path>.bak`.
    ///
    /// # Errors
    /// Why it could not be written; the old file is then untouched.
    fn replace(&self, path: &str, was: &str, text: &str) -> Result<(), WriteError>;
    /// Sends one request line to the service's administration socket and returns its answer line.
    ///
    /// # Errors
    /// Why the service could not be asked.
    fn ask(&self, socket: &str, request: &str) -> Result<String, AskError>;
    /// The body of an HTTP GET to one of the node's own APIs (a few seconds at most, 4 MiB at
    /// most: the metrics page is the largest). `None` when it does not answer with a success.
    fn get(&self, url: &str) -> Option<String>;
    /// A file's permission bits (`0o777` part of its mode), if it can be looked at.
    fn mode(&self, path: &str) -> Option<u32>;
    /// Bytes an unprivileged user can still write on the file system holding `path`.
    fn free_bytes(&self, path: &str) -> Option<u64>;
    /// The standard output of a short command, when it ran and succeeded.
    fn command(&self, program: &str, args: &[&str]) -> Option<String>;
    /// The first folder on the way to `path`, or `path` itself, that `user` could change
    /// ([`crate::first_open_folder`]); `path` when the user is not known.
    fn open_folder(&self, user: &str, path: &str) -> Option<String>;
    /// Writes a new file only its owner may read (mode 0600); never replaces one.
    ///
    /// # Errors
    /// Why it could not be written, `Exists` when the path is taken.
    fn create_new(&self, path: &str, text: &str) -> Result<(), CreateError>;
    /// Seconds since the Unix epoch.
    fn now_unix(&self) -> u64;
    /// Like [`Host::command`], with `input` on its standard input: how a secret reaches a
    /// program without showing in the process list.
    fn command_input(&self, program: &str, args: &[&str], input: &str) -> Option<String>;
    /// `bytes` random bytes from the kernel, in lowercase hex.
    fn random_hex(&self, bytes: usize) -> Option<String>;
    /// Waits `seconds`.
    fn pause(&self, seconds: u64);
    /// Where this very program is on disk; `None` when the system does not say.
    fn own_program(&self) -> Option<String>;
    /// The names of the entries of a directory, sorted; none when it cannot be read.
    fn list(&self, dir: &str) -> Vec<String>;
    /// Runs a command on this terminal (it may ask the person something); whether it succeeded.
    fn interactive(&self, program: &str, args: &[&str]) -> bool;
}

/// Why a new file could not be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateError {
    /// Something is already there.
    Exists,
    /// It could not be written, as [`WriteError`] says.
    Write(WriteError),
}

impl CreateError {
    /// The catalog id of this error's sentence (it takes a `path` argument).
    #[must_use]
    pub const fn message_id(self) -> &'static str {
        match self {
            Self::Exists => "create-exists",
            Self::Write(e) => e.message_id(),
        }
    }
}

/// Why the service could not be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskError {
    /// Nothing listens on the socket: the service is not running.
    NotRunning,
    /// The socket is there but this user may not use it.
    PermissionDenied,
    /// It connected but did not answer properly in time.
    NoAnswer,
}

impl AskError {
    /// The catalog id of this error's sentence (it takes a `socket` argument).
    #[must_use]
    pub const fn message_id(self) -> &'static str {
        match self {
            Self::NotRunning => "ask-not-running",
            Self::PermissionDenied => "ask-permission-denied",
            Self::NoAnswer => "ask-no-answer",
        }
    }
}

/// The names of a directory's entries, sorted; none when it cannot be read.
#[must_use]
pub fn list_dir(dir: &str) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Why connecting to the socket failed.
impl From<std::io::ErrorKind> for AskError {
    fn from(kind: std::io::ErrorKind) -> Self {
        match kind {
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            _ => Self::NotRunning,
        }
    }
}

impl From<std::io::ErrorKind> for ReadError {
    fn from(kind: std::io::ErrorKind) -> Self {
        match kind {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            std::io::ErrorKind::InvalidData => Self::NotText,
            _ => Self::Other,
        }
    }
}

impl From<std::io::ErrorKind> for WriteError {
    fn from(kind: std::io::ErrorKind) -> Self {
        match kind {
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            std::io::ErrorKind::InvalidInput => Self::Redirected,
            std::io::ErrorKind::InvalidData => Self::Changed,
            _ => Self::Other,
        }
    }
}

impl From<std::io::ErrorKind> for CreateError {
    fn from(kind: std::io::ErrorKind) -> Self {
        match kind {
            std::io::ErrorKind::AlreadyExists => Self::Exists,
            other => Self::Write(other.into()),
        }
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
