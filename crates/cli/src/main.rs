//! The process shell: reads the outside world, hands it to the library, prints the outcome.

use std::io::{ErrorKind, Write as _};
use std::process::ExitCode;

use radix_babylon_node_rust::{Outcome, ReadError, exit, run};
use radixd_i18n::{Catalog, Lang};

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
        Ok(catalog) => run(
            std::env::args_os().collect(),
            std::env::vars_os().collect(),
            &catalog,
            &read_file,
        ),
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
