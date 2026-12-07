//! How to start the Java node from the configuration (plan §3.2).

use radixd_i18n::{Arg, Catalog};

use crate::count;

/// How to start the Java node, worked out from the configuration and its environment file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// `<dist_dir>/bin/core`.
    pub program: String,
    /// `-config=<config_file>`.
    pub args: Vec<String>,
    /// The working directory: `[java] working_dir`, else the distribution directory.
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
    /// The keystore password comes from a credential, but the environment also sets it.
    PasswordTwice,
}

/// The systemd credential that holds the keystore password.
pub const KEYSTORE_PASSWORD_CREDENTIAL: &str = "keystore-password";
/// The variable the node reads its keystore password from (`Keys.java`).
pub const KEYSTORE_PASSWORD_VAR: &str = "RADIX_NODE_KEYSTORE_PASSWORD";

/// Gives the node the keystore password read from the credential. A single trailing newline, as
/// an editor or `echo` leaves it, is not part of the password.
///
/// # Errors
/// [`LaunchError::PasswordTwice`] when the environment file or radixd's own environment
/// (`inherited`) already sets it: one source only, so the plain copy cannot linger unnoticed.
pub fn add_keystore_password(
    launch: &mut Launch,
    credential: &str,
    inherited: bool,
) -> Result<(), LaunchError> {
    if inherited || launch.env.iter().any(|(k, _)| k == KEYSTORE_PASSWORD_VAR) {
        return Err(LaunchError::PasswordTwice);
    }
    let password = credential
        .strip_suffix("\r\n")
        .or_else(|| credential.strip_suffix('\n'))
        .unwrap_or(credential);
    launch
        .env
        .push((KEYSTORE_PASSWORD_VAR.to_owned(), password.to_owned()));
    Ok(())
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
        cwd: config
            .java
            .working_dir
            .as_deref()
            .filter(|w| !w.is_empty())
            .unwrap_or(dist)
            .to_owned(),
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
        LaunchError::PasswordTwice => catalog.text("run-password-twice", &[p]),
    }
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
