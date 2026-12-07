//! The command line of `radixd` and `babylon-nodecli-rust` (one binary, two names; plan §3.1).
//!
//! Decisions only: the caller hands in the raw arguments, the raw environment and a way to read a
//! file, and prints what comes back. Every command is therefore testable without a machine, and
//! every word printed comes from the catalogs.
#![deny(clippy::pedantic)]

use std::ffi::OsString;
use std::fmt::Write as _;

use radixd_config::{ConfigError, ENV_PREFIX, Origin};
use radixd_i18n::{Arg, Catalog};

/// Exit statuses, as plan §3.1 fixes them for scripts.
pub mod exit {
    /// Healthy, or the command did what was asked.
    pub const OK: u8 = 0;
    /// It works, but something deserves a look.
    pub const WARNING: u8 = 1;
    /// Refused or broken.
    pub const CRITICAL: u8 = 2;
    /// The command line itself is wrong (`EX_USAGE`).
    pub const USAGE: u8 = 64;
}

/// What the process should print and exit with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Exit status, one of [`exit`].
    pub code: u8,
    /// For standard output.
    pub stdout: String,
    /// For standard error.
    pub stderr: String,
}

impl Outcome {
    fn out(code: u8, stdout: String) -> Self {
        Self {
            code,
            stdout,
            stderr: String::new(),
        }
    }

    fn err(code: u8, stderr: String) -> Self {
        Self {
            code,
            stdout: String::new(),
            stderr,
        }
    }
}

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

/// The name the binary was invoked as, without its directory: decides service or CLI wording.
#[must_use]
pub fn program_name(argv0: Option<&OsString>) -> String {
    argv0
        .map(|a| a.to_string_lossy().into_owned())
        .and_then(|a| a.rsplit('/').next().map(str::to_owned))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "radixd".to_owned())
}

/// Runs one invocation: `argv` with the program name first, the whole environment, and a file
/// reader. Arguments or `RADIXD_…` variables that are not UTF-8 are refused, never a panic.
#[must_use]
pub fn run(
    argv: Vec<OsString>,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    read_file: &dyn Fn(&str) -> Result<String, ReadError>,
) -> Outcome {
    let name = program_name(argv.first());
    let Some(words) = argv
        .into_iter()
        .skip(1)
        .map(OsString::into_string)
        .collect::<Result<Vec<String>, _>>()
        .ok()
    else {
        return Outcome::err(exit::USAGE, line(catalog.text("arg-not-text", &[])));
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    command(&name, &words, vars, catalog, read_file)
}

/// The `RADIXD_…` variables as text. Others are dropped unread, whatever their encoding; one of
/// ours that is not UTF-8 is an error naming it.
fn prefixed_env(vars: Vec<(OsString, OsString)>) -> Result<Vec<(String, String)>, String> {
    let prefix = ENV_PREFIX.as_bytes();
    let mut out = Vec::new();
    for (key, value) in vars {
        if !key.as_encoded_bytes().starts_with(prefix) {
            continue;
        }
        let lossy = key.to_string_lossy().into_owned();
        match (key.into_string(), value.into_string()) {
            (Ok(k), Ok(v)) => out.push((k, v)),
            _ => return Err(lossy),
        }
    }
    Ok(out)
}

fn command(
    name: &str,
    args: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    read_file: &dyn Fn(&str) -> Result<String, ReadError>,
) -> Outcome {
    match args {
        ["version" | "--version" | "-V"] => Outcome::out(
            exit::OK,
            line(catalog.text(
                "version",
                &[
                    ("name", Arg::Text(name)),
                    ("version", Arg::Text(env!("CARGO_PKG_VERSION"))),
                ],
            )),
        ),
        [] | ["help" | "--help" | "-h"] => Outcome::out(
            exit::OK,
            line(catalog.text("usage", &[("name", Arg::Text(name))])),
        ),
        // Only commands that read the configuration look at the environment, so a bad variable
        // never stops `version` or `help`.
        ["config", "check", path] => match load_config(path, vars, catalog, read_file) {
            Ok(checked) => {
                let code = if checked.warnings.is_empty() {
                    exit::OK
                } else {
                    exit::WARNING
                };
                Outcome::out(code, report(path, &checked, catalog))
            }
            Err(refused) => refused,
        },
        [other, ..] => Outcome::err(
            exit::USAGE,
            line(catalog.text(
                "unknown-command",
                &[("name", Arg::Text(name)), ("command", Arg::Text(other))],
            )),
        ),
    }
}

/// Reads `path` and checks it with the `RADIXD_…` variables of `vars`: what every command that
/// uses the configuration starts with. A refusal comes back as the [`Outcome`] to print.
///
/// # Errors
/// The outcome to print when the file cannot be read, a variable is not text or the
/// configuration is refused.
pub fn load_config(
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    read_file: &dyn Fn(&str) -> Result<String, ReadError>,
) -> Result<radixd_config::Checked, Outcome> {
    let env = prefixed_env(vars).map_err(|bad| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text("env-not-text", &[("name", Arg::Text(&bad))])),
        )
    })?;
    let text = read_file(path).map_err(|e| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text(e.message_id(), &[("path", Arg::Text(path))])),
        )
    })?;
    let pairs = env.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    radixd_config::check(&text, pairs)
        .map_err(|err| Outcome::err(exit::CRITICAL, line(refusal(path, &err, catalog))))
}

/// How to start the Java node, worked out from the configuration and its environment file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// `<dist_dir>/bin/core`.
    pub program: String,
    /// `-config=<config_file>`.
    pub args: Vec<String>,
    /// The working directory: the distribution directory, as the stock unit sets it.
    pub cwd: String,
    /// Added to the supervisor's own environment, in order.
    pub env: Vec<(String, String)>,
    /// Where to probe health.
    pub health_url: String,
    /// The stop grace in milliseconds.
    pub stop_grace_ms: u64,
}

/// Why the node cannot be launched from this configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// `[java] dist_dir` is not set.
    NoDistDir,
    /// `[java] config_file` is not set.
    NoConfigFile,
    /// A line of the environment file is not `NAME=value`.
    EnvFile {
        /// 1-based line.
        line: usize,
    },
}

/// Works out the launch. `env_file` is the text of `[java] environment_file` when one is set.
///
/// # Errors
/// [`LaunchError`] when a required path is missing or the environment file has a bad line.
pub fn plan_launch(
    config: &radixd_config::Config,
    env_file: Option<&str>,
) -> Result<Launch, LaunchError> {
    let dist = config
        .java
        .dist_dir
        .as_deref()
        .filter(|d| !d.is_empty())
        .ok_or(LaunchError::NoDistDir)?;
    let node_config = config
        .java
        .config_file
        .as_deref()
        .filter(|c| !c.is_empty())
        .ok_or(LaunchError::NoConfigFile)?;
    let env = match env_file {
        Some(text) => radixd_supervisor::parse_env_file(text)
            .map_err(|e| LaunchError::EnvFile { line: e.line })?,
        None => Vec::new(),
    };
    Ok(Launch {
        program: format!("{}/bin/core", dist.trim_end_matches('/')),
        args: vec![format!("-config={node_config}")],
        cwd: dist.to_owned(),
        env,
        health_url: config.health_url().to_owned(),
        stop_grace_ms: u64::from(config.stop_grace_seconds()) * 1000,
    })
}

/// The catalog's sentence for a launch that cannot be worked out.
#[must_use]
pub fn launch_refusal(path: &str, err: &LaunchError, catalog: &Catalog) -> String {
    let p = ("path", Arg::Text(path));
    match err {
        LaunchError::NoDistDir => catalog.text("run-no-dist-dir", &[p]),
        LaunchError::NoConfigFile => catalog.text("run-no-config-file", &[p]),
        LaunchError::EnvFile { line } => catalog.text(
            "run-env-file-line",
            &[p, ("line", Arg::Count(count(*line)))],
        ),
    }
}

/// The catalog's sentence for a refused configuration, with its data filled in.
fn refusal(path: &str, err: &ConfigError, catalog: &Catalog) -> String {
    let p = ("path", Arg::Text(path));
    match err {
        ConfigError::Syntax { line, column } => catalog.text(
            "config-error-syntax",
            &[
                p,
                ("line", Arg::Count(count(*line))),
                ("column", Arg::Count(count(*column))),
            ],
        ),
        ConfigError::UnknownKey { key } => {
            catalog.text("config-error-unknown-key", &[p, ("key", Arg::Text(key))])
        }
        ConfigError::MissingKey { key } => {
            catalog.text("config-error-missing-key", &[p, ("key", Arg::Text(key))])
        }
        ConfigError::BadValue {
            key: Some(key),
            origin,
        } => {
            let origin = origin_word(origin.as_ref(), catalog);
            catalog.text(
                "config-error-bad-value",
                &[p, ("key", Arg::Text(key)), ("origin", Arg::Text(&origin))],
            )
        }
        ConfigError::BadValue { key: None, .. } => {
            catalog.text("config-error-bad-value-unlocated", &[p])
        }
        ConfigError::UnknownOverride { name } => catalog.text(
            "config-error-unknown-override",
            &[("name", Arg::Text(name))],
        ),
        ConfigError::OverrideHitsValue { name } => catalog.text(
            "config-error-override-hits-value",
            &[("name", Arg::Text(name))],
        ),
        ConfigError::UnsupportedSchema { found } => catalog.text(
            "config-error-schema",
            &[
                p,
                ("found", Arg::Count(u64::from(*found))),
                (
                    "supported",
                    Arg::Count(u64::from(radixd_config::SCHEMA_VERSION)),
                ),
            ],
        ),
    }
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn report(path: &str, checked: &radixd_config::Checked, catalog: &Catalog) -> String {
    let mut out = line(catalog.text("config-ok", &[("path", Arg::Text(path))]));
    for (key, value) in radixd_config::effective(&checked.config) {
        let origin = origin_word(checked.origins.get(&key), catalog);
        let _ = writeln!(out, "  {key} = {value}  ({origin})");
    }
    if !checked.warnings.is_empty() {
        let n = count(checked.warnings.len());
        out.push_str(&line(
            catalog.text("config-warnings", &[("count", Arg::Count(n))]),
        ));
        for w in &checked.warnings {
            let id = format!("warning-{}", w.code());
            let _ = writeln!(out, "  - {}", catalog.text(&id, &[]));
        }
    }
    out
}

fn origin_word(origin: Option<&Origin>, catalog: &Catalog) -> String {
    let id = match origin {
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
