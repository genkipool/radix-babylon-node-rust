//! The command line of `radixd` and `babylon-nodecli-rust` (one binary, two names; plan §3.1).
//!
//! Decisions only: the caller reads files, the environment and the program name, and prints what
//! comes back. Every command is therefore testable without a machine.

use radixd_config::{ConfigError, Origin, Origins};
use radixd_i18n::{Arg, Catalog};

/// What the process should print and exit with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Exit status: 0 ok, 1 refused, 2 bad usage.
    pub code: u8,
    /// For standard output.
    pub stdout: String,
    /// For standard error.
    pub stderr: String,
}

impl Outcome {
    fn ok(stdout: String) -> Self {
        Self {
            code: 0,
            stdout,
            stderr: String::new(),
        }
    }

    fn fail(code: u8, stderr: String) -> Self {
        Self {
            code,
            stdout: String::new(),
            stderr,
        }
    }
}

/// What a command may ask of the outside world.
pub trait Host {
    /// The contents of the file at `path`, or why it could not be read.
    ///
    /// # Errors
    /// The reason, in words the operator can act on.
    fn read_file(&self, path: &str) -> Result<String, String>;
    /// The process environment, for `RADIXD_…` overrides.
    fn env(&self) -> Vec<(String, String)>;
}

/// The name the binary was invoked as, without its directory: decides service or CLI wording.
#[must_use]
pub fn program_name(argv0: Option<&str>) -> &str {
    argv0
        .and_then(|a| a.rsplit('/').next())
        .filter(|n| !n.is_empty())
        .unwrap_or("radixd")
}

/// Runs one command line (without the program name) and says what to print.
#[must_use]
pub fn run(name: &str, args: &[&str], catalog: &Catalog, host: &dyn Host) -> Outcome {
    match args {
        ["version" | "--version" | "-V"] => Outcome::ok(line(catalog.text(
            "version",
            &[
                ("name", Arg::Text(name)),
                ("version", Arg::Text(env!("CARGO_PKG_VERSION"))),
            ],
        ))),
        [] | ["help" | "--help" | "-h"] => {
            Outcome::ok(line(catalog.text("usage", &[("name", Arg::Text(name))])))
        }
        ["config", "check", path] => config_check(path, catalog, host),
        [other, ..] => Outcome::fail(
            2,
            line(catalog.text(
                "unknown-command",
                &[("name", Arg::Text(name)), ("command", Arg::Text(other))],
            )),
        ),
    }
}

fn config_check(path: &str, catalog: &Catalog, host: &dyn Host) -> Outcome {
    let text = match host.read_file(path) {
        Ok(text) => text,
        Err(reason) => {
            return Outcome::fail(
                1,
                line(catalog.text(
                    "config-read-failed",
                    &[("path", Arg::Text(path)), ("reason", Arg::Text(&reason))],
                )),
            );
        }
    };
    let env = host.env();
    let pairs = env.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    match radixd_config::check(&text, pairs) {
        Ok(checked) => Outcome::ok(report(path, &checked, catalog)),
        Err(err) => Outcome::fail(1, line(invalid(path, &err, catalog))),
    }
}

fn invalid(path: &str, err: &ConfigError, catalog: &Catalog) -> String {
    catalog.text(
        "config-invalid",
        &[
            ("path", Arg::Text(path)),
            ("reason", Arg::Text(&err.to_string())),
        ],
    )
}

fn report(path: &str, checked: &radixd_config::Checked, catalog: &Catalog) -> String {
    let mut out = line(catalog.text("config-ok", &[("path", Arg::Text(path))]));
    for (key, value) in radixd_config::effective(&checked.config) {
        let origin = origin_word(&checked.origins, key, catalog);
        out.push_str(&format!("  {key} = {value}  ({origin})\n"));
    }
    if !checked.warnings.is_empty() {
        let count = u64::try_from(checked.warnings.len()).unwrap_or(u64::MAX);
        out.push_str(&line(
            catalog.text("config-warnings", &[("count", Arg::Count(count))]),
        ));
        for w in &checked.warnings {
            let id = format!("warning-{}", w.code());
            out.push_str(&format!("  - {}\n", catalog.text(&id, &[])));
        }
    }
    out
}

fn origin_word(origins: &Origins, key: &str, catalog: &Catalog) -> String {
    let id = match origins.get(key) {
        Some(Origin::File) => "config-origin-file",
        Some(Origin::Env) => "config-origin-env",
        None => "config-origin-default",
    };
    catalog.text(id, &[])
}

fn line(mut text: String) -> String {
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
