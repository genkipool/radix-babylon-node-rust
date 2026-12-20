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
    /// Anything else the system reported (full disk, read-only file system…).
    Other,
}

impl WriteError {
    /// The catalog id of this error's sentence (it takes a `path` argument).
    #[must_use]
    pub const fn message_id(self) -> &'static str {
        match self {
            Self::PermissionDenied => "write-permission-denied",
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
    /// Replaces the whole file atomically, keeping the previous one as `<path>.bak`.
    ///
    /// # Errors
    /// Why it could not be written; the old file is then untouched.
    fn replace(&self, path: &str, text: &str) -> Result<(), WriteError>;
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

/// Where the configuration is when a command is not given a path.
pub const DEFAULT_CONFIG: &str = "/etc/radixd/radixd.toml";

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

/// Replaces `path` with `text`: written beside it, synced, then renamed over it, so a crash leaves
/// the old file or the new one, never half of each. The previous file is kept as `<path>.bak`.
/// Both keep the file's permissions, owner and group, so a file the node's user reads stays
/// readable to it when root edits it.
///
/// # Errors
/// When the file cannot be read, written or renamed; the old file is then untouched.
pub fn replace_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.tmp"));
    let bak = dir.join(format!("{name}.bak"));
    let meta = std::fs::metadata(path)?;
    let mut file = std::fs::File::create(&tmp)?;
    std::fs::set_permissions(&tmp, meta.permissions())?;
    keep_owner(&tmp, &meta)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::copy(path, &bak)?;
    keep_owner(&bak, &meta)?;
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

/// Writes `path` whole or not at all, created with `mode` if it is new: a temporary file beside
/// it, synced, renamed over it, then the folder synced, so after a crash the file is the old one
/// or the new one and the rename itself survives. For files whose loss or half-write matters
/// (the permission to prune history, an export manifest, a stamp).
///
/// # Errors
/// When the temporary file cannot be written or renamed; `path` is then untouched.
pub fn write_whole(path: &std::path::Path, text: &str, mode: u32) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let dir = folder_of(path);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

/// The folder that holds `path`: `.` for a bare file name, whose parent is empty.
fn folder_of(path: &std::path::Path) -> &std::path::Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."))
}

/// Gives `path` the owner and group of `like`, when they differ (only root can, and only root
/// meets a file of another user it may write).
fn keep_owner(path: &std::path::Path, like: &std::fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    let now = std::fs::metadata(path)?;
    if (now.uid(), now.gid()) == (like.uid(), like.gid()) {
        return Ok(());
    }
    std::os::unix::fs::chown(path, Some(like.uid()), Some(like.gid()))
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
