//! The real machine behind [`Host`]: files, HTTP, the administration socket, programs, time.

use radix_babylon_node_rust::{AskError, CreateError, Host, ReadError, WriteError};

pub(crate) fn read_file(path: &str) -> Result<String, ReadError> {
    std::fs::read_to_string(path).map_err(|e| ReadError::from(e.kind()))
}

/// The real machine. A file replacement is atomic: the new text goes to a temporary file in the
/// same directory with the old file's permissions, is synced, the old file is kept as `.bak`, and
/// the temporary file is renamed over it; a crash leaves either the old or the new file.
pub(crate) struct RealHost;

impl Host for RealHost {
    fn read(&self, path: &str) -> Result<String, ReadError> {
        read_file(path)
    }

    fn ask(&self, socket: &str, request: &str) -> Result<String, AskError> {
        ask_socket(socket, request)
    }

    fn get(&self, url: &str) -> Option<String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(5)))
            .build()
            .into();
        agent
            .get(url)
            .call()
            .ok()?
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_string()
            .ok()
    }

    fn own_program(&self) -> Option<String> {
        std::env::current_exe()
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    }

    fn mode(&self, path: &str) -> Option<u32> {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
    }

    fn free_bytes(&self, path: &str) -> Option<u64> {
        let s = rustix::fs::statvfs(path).ok()?;
        Some(s.f_bavail.saturating_mul(s.f_frsize))
    }

    fn create_new(&self, path: &str, text: &str) -> Result<(), CreateError> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| CreateError::from(e.kind()))?;
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|_| CreateError::Write(WriteError::Other))
    }

    fn now_unix(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn command_input(&self, program: &str, args: &[&str], input: &str) -> Option<String> {
        use std::io::Write as _;
        let mut child = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        // Dropping the pipe after writing closes it, so the program sees the end of its input.
        let written = child
            .stdin
            .take()
            .is_some_and(|mut pipe| pipe.write_all(input.as_bytes()).is_ok());
        let out = child.wait_with_output().ok()?;
        (written && out.status.success()).then(|| String::from_utf8(out.stdout).ok())?
    }

    fn random_hex(&self, bytes: usize) -> Option<String> {
        use std::io::Read as _;
        let mut buf = vec![0_u8; bytes];
        let mut urandom = std::fs::File::open("/dev/urandom").ok()?;
        urandom.read_exact(&mut buf).ok()?;
        Some(buf.iter().map(|b| format!("{b:02x}")).collect())
    }

    fn pause(&self, seconds: u64) {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
    }

    fn list(&self, dir: &str) -> Vec<String> {
        radix_babylon_node_rust::list_dir(dir)
    }

    fn interactive(&self, program: &str, args: &[&str]) -> bool {
        std::process::Command::new(program)
            .args(args)
            .status()
            .is_ok_and(|s| s.success())
    }

    fn command(&self, program: &str, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())?
    }

    fn open_folder(&self, user: &str, path: &str) -> Option<String> {
        let uid = self
            .command("id", &["-u", user])
            .and_then(|said| said.trim().parse().ok());
        let Some(uid) = uid else {
            return Some(path.to_owned());
        };
        radix_babylon_node_rust::first_open_folder(uid, std::path::Path::new(path))
            .map(|open| open.to_string_lossy().into_owned())
    }

    fn replace(&self, path: &str, was: &str, text: &str) -> Result<(), WriteError> {
        radix_babylon_node_rust::replace_atomically(std::path::Path::new(path), was, text)
            .map_err(|e| WriteError::from(e.kind()))
    }
}

/// One request line out, one answer line back, five seconds at most, 64 KiB at most.
fn ask_socket(socket: &str, request: &str) -> Result<String, AskError> {
    use std::io::{BufRead as _, Read as _, Write as _};
    let mut stream =
        std::os::unix::net::UnixStream::connect(socket).map_err(|e| AskError::from(e.kind()))?;
    let limit = Some(std::time::Duration::from_secs(5));
    // Any failure once connected (a timeout, a closed connection, an answer that is not UTF-8)
    // is the same to the operator: the service did not answer.
    let exchange = || -> std::io::Result<String> {
        stream.set_read_timeout(limit)?;
        stream.set_write_timeout(limit)?;
        stream.write_all(format!("{request}\n").as_bytes())?;
        let mut answer = String::new();
        std::io::BufReader::new(stream.take(64 * 1024)).read_line(&mut answer)?;
        Ok(answer)
    };
    let answer = exchange().map_err(|_| AskError::NoAnswer)?;
    if answer.is_empty() {
        return Err(AskError::NoAnswer);
    }
    Ok(answer.trim_end().to_owned())
}

#[cfg(test)]
#[path = "real_host_tests.rs"]
mod tests;
