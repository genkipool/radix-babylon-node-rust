//! The command line of `radixd` and `radix-cli` (one binary, two names).
//!
//! Decisions only: the caller hands in the raw arguments, the raw environment and a way to read a
//! file, and prints what comes back. Every command is therefore testable without a machine, and
//! every word printed comes from the catalogs.
#![warn(missing_docs)]
#![deny(clippy::pedantic)]

use std::ffi::OsString;

use radixd_config::ENV_PREFIX;
use radixd_i18n::{Arg, Catalog};

pub mod admin_actions;
mod api_cmd;
mod api_listen;
mod args;
pub mod class_data;
mod config_cmd;
mod doctor_cmd;
mod doctor_env;
mod doctor_index;
#[cfg(feature = "index")]
mod doctor_public;
mod doctor_system;
pub mod export_args;
mod host;
mod import_cmd;
mod init_cmd;
mod init_cred;
mod init_dist;
mod init_files;
mod init_shared;
mod install;
mod key_cmd;
mod launch;
mod mcp_cmd;
mod mcp_reads;
mod metrics_http;
mod node_cmd;
mod node_config;
mod node_user;
mod old_unit;
mod outcome;
mod redact;
mod reload;
mod report_cmd;
mod safe_folder;
mod service_cmd;
pub mod service_log;
pub mod service_rules;
mod snapshot_cmd;
mod snapshot_fetch;
mod snapshot_manifest;
mod snapshot_shell;
mod status_cmd;
mod steps;
mod storage_cmd;
mod system_url;
mod systemd_cmd;
mod units;
mod update_check;
mod update_cmd;
mod update_files;
pub mod wal_layout;
mod whole_file;

pub use config_cmd::load_config;
use config_cmd::{config_check, config_get, config_set};
#[cfg(feature = "index")]
pub use doctor_public::{describe_dates, describe_tls};
pub use host::{AskError, CreateError, Host, ReadError, WriteError, list_dir};
pub use install::DEFAULT_CONFIG;
pub use launch::{
    KEYSTORE_PASSWORD_FILE_VAR, KEYSTORE_PASSWORD_VAR, Launch, LaunchError, PasswordSource,
    hand_over_password, launch_refusal, plan_launch, prompted_password_file,
};
pub use mcp_cmd::{HostTools, next_line};
pub use metrics_http::{
    MAX_REQUEST_HEAD, MetricsRoute, host_allowed, http_response, metrics_body, metrics_route,
};
pub use node_cmd::refusal_text;
pub use node_config::{NodeConfig, read_properties};
pub use outcome::Outcome;
pub use reload::{Reload, plan_reload};
pub use safe_folder::first_open_folder;
pub use whole_file::{replace_atomically, write_whole};

/// Exit statuses fixed for scripts.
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

/// The name the binary was invoked as, without its directory: decides service or CLI wording.
#[must_use]
pub(crate) fn program_name(argv0: Option<&OsString>) -> String {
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
    host: &dyn Host,
) -> Outcome {
    let name = program_name(argv.first());
    let Some(words) = argv
        .into_iter()
        .skip(1)
        .map(OsString::into_string)
        .collect::<Result<Vec<String>, _>>()
        .ok()
    else {
        return Outcome::refused(exit::USAGE, catalog, "arg-not-text", &[]);
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    command(&name, &words, vars, catalog, host)
}

/// The `RADIXD_…` variables as text. Others are dropped unread, whatever their encoding; one of
/// ours that is not UTF-8 is an error naming it.
///
/// # Errors
/// The name of a `RADIXD_…` variable whose name or value is not UTF-8.
pub fn prefixed_env(vars: Vec<(OsString, OsString)>) -> Result<Vec<(String, String)>, String> {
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
    host: &dyn Host,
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
        ["systemd", "unit", rest @ ..] => {
            systemd_cmd::systemd_unit_args(name, rest, vars, catalog, host)
        }
        ["init", rest @ ..] => init_cmd::init(name, rest, catalog, host),
        ["node", rest @ ..] => node_cmd::node_command(name, rest, vars, catalog, host),
        ["systemd", action @ ("start" | "stop" | "restart")] => {
            service_cmd::systemd_action(name, action, None, vars, catalog, host)
        }
        ["systemd", action @ ("start" | "stop" | "restart"), kind] => {
            match kind.strip_prefix("--type=") {
                Some(kind) => {
                    service_cmd::systemd_action(name, action, Some(kind), vars, catalog, host)
                }
                None => Outcome::err(
                    exit::USAGE,
                    line(catalog.text("usage", &[("name", Arg::Text(name))])),
                ),
            }
        }
        ["doctor", "--report", out] => report_cmd::report(out, None, &vars, catalog, host),
        ["doctor", "--report", out, path] => {
            report_cmd::report(out, Some(path), &vars, catalog, host)
        }
        ["doctor", rest @ ..] if let Some((json, path)) = json_and_path(rest) => {
            doctor_cmd::doctor(json, path, vars, catalog, host)
        }
        ["storage", "status", rest @ ..] if let Some((json, path)) = json_and_path(rest) => {
            storage_cmd::storage_status(json, path, vars, catalog, host)
        }
        ["key", "info"] => key_cmd::key_info(None, vars, catalog, host),
        ["key", "info", path] => key_cmd::key_info(Some(path), vars, catalog, host),
        ["import"] => import_cmd::import(None, catalog, host),
        ["import", unit] if unit.starts_with("--unit=") => {
            import_cmd::import(Some(&unit["--unit=".len()..]), catalog, host)
        }
        ["status", rest @ ..] if let Some((json, path)) = json_and_path(rest) => {
            status_cmd::status(json, path.unwrap_or(DEFAULT_CONFIG), vars, catalog, host)
        }
        ["update", "check"] => update_check::update_check(DEFAULT_CONFIG, vars, catalog, host),
        ["update", "check", path] => update_check::update_check(path, vars, catalog, host),
        ["update", "apply", rest @ ..] => update_cmd::update_apply(name, rest, vars, catalog, host),
        ["ledger", "snapshot", "create", rest @ ..] => {
            snapshot_cmd::snapshot_create(name, rest, vars, catalog, host)
        }
        ["ledger", "snapshot", "verify", manifest] => {
            snapshot_cmd::snapshot_verify(manifest, catalog, host)
        }
        ["ledger", "snapshot", "fetch", rest @ ..] => {
            snapshot_fetch::fetch(name, rest, vars, catalog, host)
        }
        ["api", "set", rest @ ..] => api_cmd::api_set(rest, vars, catalog, host),
        ["api"] => api_cmd::api_list(DEFAULT_CONFIG, vars, catalog, host),
        ["api", path] => api_cmd::api_list(path, vars, catalog, host),
        ["config", "get", key] => config_get(key, DEFAULT_CONFIG, vars, catalog, host),
        ["config", "get", key, path] => config_get(key, path, vars, catalog, host),
        ["config", "set", key, value] => {
            config_set(key, value, DEFAULT_CONFIG, vars, catalog, host)
        }
        ["config", "set", key, value, path] => config_set(key, value, path, vars, catalog, host),
        ["config", "check", path] => config_check(path, vars, catalog, host),
        [other, ..] => Outcome::err(
            exit::USAGE,
            line(catalog.text(
                "unknown-command",
                &[("name", Arg::Text(name)), ("command", Arg::Text(other))],
            )),
        ),
    }
}

/// The arguments of a command that takes an optional `--json` and an optional configuration
/// path, in either order: whether `--json` was given, and the path. `None` when anything else is
/// there (a second path, `--json` twice).
fn json_and_path<'a>(rest: &[&'a str]) -> Option<(bool, Option<&'a str>)> {
    let json = rest.iter().filter(|a| **a == "--json").count();
    let mut paths = rest.iter().copied().filter(|a| *a != "--json");
    let path = paths.next();
    (json <= 1 && paths.next().is_none()).then_some((json == 1, path))
}

pub(crate) fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

pub(crate) fn line(mut text: String) -> String {
    text.push('\n');
    text
}

#[cfg(test)]
mod ask_password_tests;
#[cfg(test)]
mod parser_fuzz_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod two_nodes_tests;
