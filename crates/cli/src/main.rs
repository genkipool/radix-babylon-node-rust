//! The process shell: reads the outside world, hands it to the library, prints the outcome.

mod admin_server;
mod class_data_fs;
mod export_shell;
mod shell;

use std::ffi::OsString;
use std::io::{ErrorKind, Write as _};
use std::process::ExitCode;

use radix_babylon_node_rust::{
    AskError, CreateError, DEFAULT_CONFIG, Host, KEYSTORE_PASSWORD_CREDENTIAL,
    KEYSTORE_PASSWORD_VAR, Outcome, ReadError, WriteError, add_keystore_password, exit,
    launch_refusal, load_config, plan_launch, run,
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
            .map_err(|e| match e.kind() {
                ErrorKind::AlreadyExists => CreateError::Exists,
                ErrorKind::PermissionDenied => CreateError::Write(WriteError::PermissionDenied),
                _ => CreateError::Write(WriteError::Other),
            })?;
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
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut buf))
            .ok()?;
        Some(buf.iter().map(|b| format!("{b:02x}")).collect())
    }

    fn pause(&self, seconds: u64) {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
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
            } else if argv.get(1).is_some_and(|a| a == "export")
                && argv.get(2).is_some_and(|a| a == "run")
            {
                export(&argv[3..], &catalog)
            } else if argv.get(1).is_some_and(|a| a == "export")
                && argv.get(2).is_some_and(|a| a == "verify")
            {
                export_verify(&argv[3..], &catalog)
            } else if argv.get(1).is_some_and(|a| a == "mcp") && argv.len() <= 3 {
                mcp(argv.get(2), &catalog)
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
        Ok(mut launch) => {
            if checked
                .config
                .java
                .keystore_password_credential
                .as_deref()
                .is_some_and(|c| !c.is_empty())
            {
                // systemd puts the unit's credentials in a private, memory-only directory.
                let Some(dir) = std::env::var_os("CREDENTIALS_DIRECTORY") else {
                    return refuse(
                        catalog.text("run-no-credentials", &[("path", Arg::Text(&path))]),
                    );
                };
                let file = std::path::Path::new(&dir).join(KEYSTORE_PASSWORD_CREDENTIAL);
                let file = file.to_string_lossy();
                let credential = match read_file(&file) {
                    Ok(text) => text,
                    Err(e) => {
                        return refuse(catalog.text(e.message_id(), &[("path", Arg::Text(&file))]));
                    }
                };
                let inherited = std::env::var_os(KEYSTORE_PASSWORD_VAR).is_some();
                if let Err(e) = add_keystore_password(&mut launch, &credential, inherited) {
                    return refuse(launch_refusal(&path, &e, catalog));
                }
            }
            if let Some(archive) = checked.config.java.class_data_archive.as_deref() {
                class_data_fs::prepare(archive, &mut launch, catalog);
            }
            shell::run(&launch, checked.config.admin_socket(), catalog)
        }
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

/// `babylon-nodecli-rust mcp [config]`: the MCP server on stdin/stdout, one JSON line each way.
fn mcp(path: Option<&OsString>, catalog: &Catalog) -> Outcome {
    use std::io::{BufRead as _, Read as _, Write as _};
    let tools = radix_babylon_node_rust::HostTools {
        host: &RealHost,
        path: path.map_or_else(
            || DEFAULT_CONFIG.to_owned(),
            |p| p.to_string_lossy().into_owned(),
        ),
        vars: std::env::vars_os().collect(),
        catalog,
    };
    let limit = u64::try_from(radixd_mcp::MAX_LINE_BYTES + 2).unwrap_or(u64::MAX);
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    loop {
        let mut line = String::new();
        // A line longer than the limit arrives cut and is answered as an invalid request.
        match (&mut input).take(limit).read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if let Some(answer) = radixd_mcp::handle(line.trim_end(), &tools)
            && writeln!(out, "{answer}")
                .and_then(|()| out.flush())
                .is_err()
        {
            break;
        }
    }
    Outcome {
        code: exit::OK,
        stdout: String::new(),
        stderr: String::new(),
    }
}

/// `export run --core-api URL --network NAME --out DIR [--max-segments N]`.
fn export(words: &[OsString], catalog: &Catalog) -> Outcome {
    let words: Vec<String> = words
        .iter()
        .map(|w| w.to_string_lossy().into_owned())
        .collect();
    let get = |flag: &str| {
        words
            .iter()
            .find_map(|w| w.strip_prefix(&format!("--{flag}=")).map(str::to_owned))
    };
    let (Some(core_api), Some(network), Some(out)) = (get("core-api"), get("network"), get("out"))
    else {
        return refuse(catalog.text("export-usage", &[]));
    };
    let max_segments = get("max-segments")
        .and_then(|m| m.parse().ok())
        .unwrap_or(u64::MAX);
    let retries = get("retries").and_then(|r| r.parse().ok()).unwrap_or(5);
    export_shell::run(
        &export_shell::ExportArgs {
            core_api: &core_api,
            network: &network,
            out: &out,
            max_segments,
            retries,
        },
        catalog,
    )
}

/// `export verify --out=DIR [--core-api=URL --network=NAME [--allow-pruning=FILE]] [--sample=N]`.
fn export_verify(words: &[OsString], catalog: &Catalog) -> Outcome {
    let words: Vec<String> = words
        .iter()
        .map(|w| w.to_string_lossy().into_owned())
        .collect();
    let get = |flag: &str| {
        words
            .iter()
            .find_map(|w| w.strip_prefix(&format!("--{flag}=")).map(str::to_owned))
    };
    let Some(out) = get("out") else {
        return refuse(catalog.text("export-usage", &[]));
    };
    let sample = get("sample").and_then(|s| s.parse().ok()).unwrap_or(1000);
    let network = get("network");
    let node = match (get("core-api"), &network) {
        (Some(api), Some(net)) => Some(export_shell::http_pages(&api, net, 3)),
        _ => None,
    };
    let allow_file = get("allow-pruning");
    // Permission to prune needs the copy checked against the node's own rows.
    let allow = match (&allow_file, &node, &network) {
        (None, ..) => None,
        (Some(file), Some(_), Some(net)) => Some(export_shell::Allow { file, network: net }),
        (Some(_), ..) => return refuse(catalog.text("export-allow-needs-node", &[])),
    };
    export_shell::verify_export(
        &out,
        node.as_ref()
            .map(|n| n as &dyn radixd_history_export::LedgerPages),
        sample,
        allow.as_ref(),
        catalog,
    )
}
