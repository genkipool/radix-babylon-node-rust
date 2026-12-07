//! The process shell: reads the outside world, hands it to the library, prints the outcome.

use std::io::Write as _;
use std::process::ExitCode;

use radix_babylon_node_rust::{Host, Outcome, program_name, run};
use radixd_i18n::{Catalog, Lang};

struct System;

impl Host for System {
    fn read_file(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| e.kind().to_string())
    }

    fn env(&self) -> Vec<(String, String)> {
        std::env::vars().collect()
    }
}

fn locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();
    let name = program_name(argv.first().map(String::as_str)).to_owned();
    let args: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
    let outcome = match Catalog::new(Lang::from_locale(locale().as_deref())) {
        Ok(catalog) => run(&name, &args, &catalog, &System),
        Err(err) => Outcome {
            code: 1,
            stdout: String::new(),
            stderr: format!("{err}\n"),
        },
    };
    // A closed pipe is not worth a panic; the exit status still says what happened.
    let _ = std::io::stdout().write_all(outcome.stdout.as_bytes());
    let _ = std::io::stderr().write_all(outcome.stderr.as_bytes());
    ExitCode::from(outcome.code)
}
