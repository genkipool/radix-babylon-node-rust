//! The process shell: reads the outside world, hands it to the library, prints the outcome.

mod admin_server;
mod shell;

use std::ffi::OsString;
use std::io::{ErrorKind, Write as _};
use std::process::ExitCode;

use radix_babylon_node_rust::{
    AskError, DEFAULT_CONFIG, Host, Outcome, ReadError, WriteError, exit, launch_refusal,
    load_config, plan_launch, run,
};
use radixd_i18n::{Arg, Catalog, Lang};

fn read_file(path: &str) -> Result<String, ReadError> {
    std::fs::read_to_string(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => ReadError::NotFound,
        ErrorKind::PermissionDenied => ReadError::PermissionDenied,
        ErrorKind::InvalidData => ReadError::NotText,
        _ => ReadError::Other,
    })
}

/// The real file system. A replacement is atomic: the new text goes to a temporary file in the
/// same directory with the old file's permissions, is synced, the old file is kept as `.bak`, and
/// the temporary file is renamed over it; a crash leaves either the old or the new file.
struct RealHost;

impl Host for RealHost {
    fn read(&self, path: &str) -> Result<String, ReadError> {
        read_file(path)
    }

    fn ask(&self, socket: &str, request: &str) -> Result<String, AskError> {
        ask_socket(socket, request)
    }

    fn replace(&self, path: &str, text: &str) -> Result<(), WriteError> {
        replace_atomically(std::path::Path::new(path), text).map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => WriteError::PermissionDenied,
            _ => WriteError::Other,
        })
    }
}

/// One request line out, one answer line back, five seconds at most, 64 KiB at most.
fn ask_socket(socket: &str, request: &str) -> Result<String, AskError> {
    use std::io::{BufRead as _, Read as _, Write as _};
    let mut stream =
        std::os::unix::net::UnixStream::connect(socket).map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => AskError::PermissionDenied,
            _ => AskError::NotRunning,
        })?;
    let limit = Some(std::time::Duration::from_secs(5));
    stream
        .set_read_timeout(limit)
        .map_err(|_| AskError::NoAnswer)?;
    stream
        .set_write_timeout(limit)
        .map_err(|_| AskError::NoAnswer)?;
    stream
        .write_all(format!("{request}\n").as_bytes())
        .map_err(|_| AskError::NoAnswer)?;
    let mut answer = String::new();
    std::io::BufReader::new(stream.take(64 * 1024))
        .read_line(&mut answer)
        .map_err(|_| AskError::NoAnswer)?;
    if answer.is_empty() {
        return Err(AskError::NoAnswer);
    }
    Ok(answer.trim_end().to_owned())
}

fn replace_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.tmp"));
    let mode = std::fs::metadata(path)?.permissions();
    let mut file = std::fs::File::create(&tmp)?;
    std::fs::set_permissions(&tmp, mode)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::copy(path, dir.join(format!("{name}.bak")))?;
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

fn locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn main() -> ExitCode {
    let outcome = match Catalog::new(Lang::from_locale(locale().as_deref())) {
        Ok(catalog) => {
            let argv: Vec<OsString> = std::env::args_os().collect();
            if argv.get(1).is_some_and(|a| a == "run") && argv.len() <= 3 {
                serve(argv.get(2), &catalog)
            } else {
                run(argv, std::env::vars_os().collect(), &catalog, &RealHost)
            }
        }
        // Only reachable if a catalog compiled into the binary is broken; the tests load each.
        Err(err) => Outcome {
            code: exit::CRITICAL,
            stdout: String::new(),
            stderr: format!("{err}\n"),
        },
    };
    // A closed pipe is not worth a panic; the exit status still says what happened.
    let _ = std::io::stdout().write_all(outcome.stdout.as_bytes());
    let _ = std::io::stderr().write_all(outcome.stderr.as_bytes());
    ExitCode::from(outcome.code)
}

/// `radixd run [config]`: check the configuration, work out the launch, supervise the node.
fn serve(path: Option<&OsString>, catalog: &Catalog) -> Outcome {
    let path = path.map_or_else(
        || DEFAULT_CONFIG.to_owned(),
        |p| p.to_string_lossy().into_owned(),
    );
    let checked = match load_config(&path, std::env::vars_os().collect(), catalog, &read_file) {
        Ok(checked) => checked,
        Err(refused) => return refused,
    };
    let env_text = match checked.config.java.environment_file.as_deref() {
        Some(file) if !file.is_empty() => match read_file(file) {
            Ok(text) => Some(text),
            Err(e) => {
                return refuse(catalog.text(e.message_id(), &[("path", Arg::Text(file))]));
            }
        },
        _ => None,
    };
    match plan_launch(&checked.config, env_text.as_deref()) {
        Ok(launch) => shell::run(&launch, checked.config.admin_socket(), catalog),
        Err(e) => refuse(launch_refusal(&path, &e, catalog)),
    }
}

fn refuse(text: String) -> Outcome {
    Outcome {
        code: exit::CRITICAL,
        stdout: String::new(),
        stderr: format!("{text}\n"),
    }
}
