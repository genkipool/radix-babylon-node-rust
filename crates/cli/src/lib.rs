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
pub mod class_data;
mod config_cmd;
mod doctor_cmd;
mod doctor_index;
mod doctor_system;
mod files;
mod import_cmd;
mod init_cmd;
mod init_cred;
mod init_dist;
mod init_files;
mod init_shared;
mod key_cmd;
mod launch;
mod mcp_cmd;
pub mod mcp_reads;
mod metrics_http;
mod node_cmd;
mod node_config;
mod redact;
mod reload;
mod report_cmd;
mod service_cmd;
pub mod service_rules;
mod snapshot_cmd;
mod snapshot_fetch;
mod snapshot_manifest;
mod snapshot_shell;
mod status_cmd;
mod storage_cmd;
mod system_url;
mod systemd_cmd;
mod update_check;
mod update_cmd;
pub mod wal_layout;

pub use config_cmd::load_config;
use config_cmd::{config_get, config_set, report};
pub use files::{
    AskError, CreateError, DEFAULT_CONFIG, Host, ReadError, WriteError, list_dir,
    replace_atomically, write_whole,
};
pub use launch::{
    KEYSTORE_PASSWORD_CREDENTIAL, KEYSTORE_PASSWORD_FILE_VAR, KEYSTORE_PASSWORD_VAR, Launch,
    LaunchError, PasswordSource, add_keystore_password, add_keystore_password_file,
    hand_over_password, launch_refusal, plan_launch, prompted_password_file,
};
pub use mcp_cmd::HostTools;
pub use metrics_http::{
    MAX_REQUEST_HEAD, MetricsRoute, host_allowed, http_response, metrics_body, metrics_route,
    node_api_urls, node_db_dir, node_metrics_url,
};
pub use reload::{HOT_KEYS, Reload, plan_reload};
pub use systemd_cmd::{UnitSpec, unit};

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
    pub(crate) fn out(code: u8, stdout: String) -> Self {
        Self {
            code,
            stdout,
            stderr: String::new(),
        }
    }

    pub(crate) fn err(code: u8, stderr: String) -> Self {
        Self {
            code,
            stdout: String::new(),
            stderr,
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
    files: &dyn Host,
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
    command(&name, &words, vars, catalog, files)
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
    files: &dyn Host,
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
        ["systemd", "unit", rest @ ..] => systemd_unit_args(name, rest, vars, catalog, files),
        ["init", rest @ ..] => init_cmd::init(name, rest, catalog, files),
        ["node", rest @ ..] => node_cmd::node_command(name, rest, vars, catalog, files),
        ["systemd", action @ ("start" | "stop" | "restart")] => {
            service_cmd::systemd_action(name, action, None, vars, catalog, files)
        }
        ["systemd", action @ ("start" | "stop" | "restart"), kind] => {
            match kind.strip_prefix("--type=") {
                Some(kind) => {
                    service_cmd::systemd_action(name, action, Some(kind), vars, catalog, files)
                }
                None => Outcome::err(
                    exit::USAGE,
                    line(catalog.text("usage", &[("name", Arg::Text(name))])),
                ),
            }
        }
        ["doctor"] => doctor_cmd::doctor(false, None, vars, catalog, files),
        ["doctor", "--report", out] => report_cmd::report(out, None, &vars, catalog, files),
        ["doctor", "--report", out, path] => {
            report_cmd::report(out, Some(path), &vars, catalog, files)
        }
        ["doctor", "--json"] => doctor_cmd::doctor(true, None, vars, catalog, files),
        ["doctor", "--json", path] => doctor_cmd::doctor(true, Some(path), vars, catalog, files),
        ["doctor", path] => doctor_cmd::doctor(false, Some(path), vars, catalog, files),
        ["storage", "status"] => storage_cmd::storage_status(false, None, vars, catalog, files),
        ["storage", "status", "--json"] => {
            storage_cmd::storage_status(true, None, vars, catalog, files)
        }
        ["storage", "status", "--json", path] => {
            storage_cmd::storage_status(true, Some(path), vars, catalog, files)
        }
        ["storage", "status", path] => {
            storage_cmd::storage_status(false, Some(path), vars, catalog, files)
        }
        ["key", "info"] => key_cmd::key_info(None, vars, catalog, files),
        ["key", "info", path] => key_cmd::key_info(Some(path), vars, catalog, files),
        ["import"] => import_cmd::import(None, catalog, files),
        ["import", unit] if unit.starts_with("--unit=") => {
            import_cmd::import(Some(&unit["--unit=".len()..]), catalog, files)
        }
        ["status"] => status_cmd::status(false, DEFAULT_CONFIG, vars, catalog, files),
        ["status", "--json"] => status_cmd::status(true, DEFAULT_CONFIG, vars, catalog, files),
        ["status", path] => status_cmd::status(false, path, vars, catalog, files),
        ["status", "--json", path] => status_cmd::status(true, path, vars, catalog, files),
        ["update", "check"] => update_check::update_check(DEFAULT_CONFIG, vars, catalog, files),
        ["update", "check", path] => update_check::update_check(path, vars, catalog, files),
        ["update", "apply", rest @ ..] => {
            update_cmd::update_apply(name, rest, vars, catalog, files)
        }
        ["ledger", "snapshot", "create", rest @ ..] => {
            snapshot_cmd::snapshot_create(name, rest, vars, catalog, files)
        }
        ["ledger", "snapshot", "verify", manifest] => {
            snapshot_cmd::snapshot_verify(manifest, catalog, files)
        }
        ["ledger", "snapshot", "fetch", rest @ ..] => {
            snapshot_fetch::fetch(name, rest, vars, catalog, files)
        }
        ["api", "set", rest @ ..] => api_cmd::api_set(rest, vars, catalog, files),
        ["api"] => api_cmd::api_list(DEFAULT_CONFIG, vars, catalog, files),
        ["api", path] => api_cmd::api_list(path, vars, catalog, files),
        ["config", "get", key] => config_get(key, DEFAULT_CONFIG, vars, catalog, files),
        ["config", "get", key, path] => config_get(key, path, vars, catalog, files),
        ["config", "set", key, value] => {
            config_set(key, value, DEFAULT_CONFIG, vars, catalog, files)
        }
        ["config", "set", key, value, path] => config_set(key, value, path, vars, catalog, files),
        ["config", "check", path] => match load_config(path, vars, catalog, &|p| files.read(p)) {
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

/// `systemd unit [--user=NAME] [--exclusive-user] [file]`.
fn systemd_unit_args(
    name: &str,
    rest: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    files: &dyn Host,
) -> Outcome {
    let exclusive = rest.contains(&"--exclusive-user");
    let (users, paths): (Vec<&str>, Vec<&str>) = rest
        .iter()
        .filter(|w| **w != "--exclusive-user")
        .partition(|w| w.starts_with("--user="));
    let user = users.first().map_or("radixd", |u| &u["--user=".len()..]);
    let path = paths.first().copied().unwrap_or(DEFAULT_CONFIG);
    if users.len() > 1 || paths.len() > 1 || user.is_empty() {
        return Outcome::err(
            exit::USAGE,
            line(catalog.text("usage", &[("name", Arg::Text(name))])),
        );
    }
    if !path.starts_with('/') {
        // systemd runs the unit from `/`: a relative path would name another file.
        return Outcome::err(
            exit::USAGE,
            line(catalog.text("systemd-absolute-path", &[("path", Arg::Text(path))])),
        );
    }
    systemd_unit(path, user, exclusive, vars, catalog, files)
}

fn systemd_unit(
    path: &str,
    user: &str,
    exclusive_user: bool,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    files: &dyn Host,
) -> Outcome {
    let checked = match load_config(path, vars, catalog, &|p| files.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let java = &checked.config.java;
    let mut writable = Vec::new();
    if let Some(node_config) = java.config_file() {
        match files.read(node_config) {
            Ok(text) => writable.extend(node_config::read_properties(&text).db_location),
            Err(e) => {
                return Outcome::err(
                    exit::CRITICAL,
                    line(catalog.text(e.message_id(), &[("path", Arg::Text(node_config))])),
                );
            }
        }
    }
    writable.extend(
        java.working_dir()
            .or_else(|| java.dist_dir())
            .map(str::to_owned),
    );
    let archive = java.class_data_archive().map(str::to_owned);
    let state_directory = archive
        .as_deref()
        .is_some_and(|a| a.starts_with(import_cmd::STATE_DIRECTORY));
    if let Some(dir) = archive
        .as_deref()
        .filter(|_| !state_directory)
        .and_then(|a| a.rsplit_once('/'))
        .map(|(d, _)| d.to_owned())
        .filter(|d| !d.is_empty())
    {
        writable.push(dir);
    }
    writable.extend(data_folder(checked.config.audit_log()));
    // The service may change its own settings where the file's owner lets it (see `config_set`).
    writable.extend(data_folder(path));
    writable.dedup();
    let prompt = catalog.text("keystore-prompt", &[]);
    systemd_cmd::print_unit(&UnitSpec {
        binary: init_cmd::RADIXD_BINARY,
        config: path,
        user,
        stop_grace_seconds: checked.config.stop_grace_seconds(),
        writable: &writable,
        state_directory,
        keystore_password_credential: java
            .keystore_password_credential
            .as_deref()
            .filter(|c| !c.is_empty()),
        conflicts: init_shared::is_second_node_config(path).then_some(init_shared::FIRST_UNIT),
        ask_password: (java.keystore_password_prompt == Some(true)).then_some(prompt.as_str()),
        exclusive_user,
    })
}

pub(crate) fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

pub(crate) fn line(mut text: String) -> String {
    text.push('\n');
    text
}

/// The folder of `file`, when it is one a unit may open for writing: absolute and at least two
/// levels deep, so `/etc` or `/var` themselves are never reopened, only a folder of their own.
fn data_folder(file: &str) -> Option<String> {
    let (dir, _) = file.rsplit_once('/')?;
    (dir.starts_with('/') && dir.matches('/').count() >= 2 && !dir.contains("/../"))
        .then(|| dir.to_owned())
}

#[cfg(test)]
mod ask_password_tests;
#[cfg(test)]
mod parser_fuzz_tests;
#[cfg(test)]
mod tests;
