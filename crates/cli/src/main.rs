//! The process shell: reads the outside world, hands it to the library, prints the outcome.

mod shell;

use std::ffi::OsString;
use std::io::{ErrorKind, Write as _};
use std::process::ExitCode;

use radix_babylon_node_rust::{
    Outcome, ReadError, exit, launch_refusal, load_config, plan_launch, run,
};
use radixd_i18n::{Arg, Catalog, Lang};

/// Where `radixd run` reads its configuration when no path is given.
const DEFAULT_CONFIG: &str = "/etc/radixd/radixd.toml";

fn read_file(path: &str) -> Result<String, ReadError> {
    std::fs::read_to_string(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => ReadError::NotFound,
        ErrorKind::PermissionDenied => ReadError::PermissionDenied,
        ErrorKind::InvalidData => ReadError::NotText,
        _ => ReadError::Other,
    })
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
                run(argv, std::env::vars_os().collect(), &catalog, &read_file)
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
        Ok(launch) => shell::run(&launch, catalog),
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
