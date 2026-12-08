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

/// The variable the radixd fork of the node reads a password file's path from.
pub const KEYSTORE_PASSWORD_FILE_VAR: &str = "RADIX_NODE_KEYSTORE_PASSWORD_FILE";

/// Gives the node the credential's path instead of the password, for a node that reads the file
/// itself: the password then never enters its environment.
///
/// # Errors
/// [`LaunchError::PasswordTwice`] when the environment file or radixd's own environment
/// (`inherited`) already sets the password or a file for it.
pub fn add_keystore_password_file(
    launch: &mut Launch,
    file: &str,
    inherited: bool,
) -> Result<(), LaunchError> {
    let taken = [KEYSTORE_PASSWORD_VAR, KEYSTORE_PASSWORD_FILE_VAR];
    if inherited || launch.env.iter().any(|(k, _)| taken.contains(&k.as_str())) {
        return Err(LaunchError::PasswordTwice);
    }
    launch
        .env
        .push((KEYSTORE_PASSWORD_FILE_VAR.to_owned(), file.to_owned()));
    Ok(())
}

/// Where `radixd run` finds the keystore password.
#[derive(Debug, Clone, Copy)]
pub struct PasswordSource<'a> {
    /// systemd's `$CREDENTIALS_DIRECTORY`: the unit's private, memory-only credentials.
    pub credentials: Option<&'a std::path::Path>,
    /// radixd's own environment already sets the password or a file for it.
    pub inherited: bool,
    /// systemd's `$RUNTIME_DIRECTORY`, where the unit leaves a password typed at the start.
    pub runtime: Option<&'a std::path::Path>,
}

/// The file a typed password waits in, when `[java] keystore_password_prompt` is on: radixd
/// removes it once read.
#[must_use]
pub fn prompted_password_file(
    java: &radixd_config::JavaSection,
    source: &PasswordSource<'_>,
) -> Option<std::path::PathBuf> {
    let dir = source
        .runtime
        .filter(|_| java.keystore_password_prompt == Some(true))?;
    Some(dir.join(KEYSTORE_PASSWORD_CREDENTIAL))
}

/// Hands the keystore password to the node when `[java] keystore_password_credential` is set:
/// the password itself, or only the credential's path for a node that reads the file
/// (`keystore_password_file`). The credential is read either way, so a missing one stops the
/// start here with a clear sentence rather than in the node.
///
/// # Errors
/// The sentence that refuses the start, naming `path` (the configuration) or the credential.
pub fn hand_over_password(
    launch: &mut Launch,
    java: &radixd_config::JavaSection,
    source: &PasswordSource<'_>,
    path: &str,
    catalog: &Catalog,
    read: &dyn Fn(&str) -> Result<String, crate::ReadError>,
) -> Result<(), String> {
    let credential_set = java
        .keystore_password_credential
        .as_deref()
        .is_some_and(|c| !c.is_empty());
    if java.keystore_password_prompt == Some(true) {
        if credential_set {
            return Err(catalog.text("run-password-two-sources", &[("path", Arg::Text(path))]));
        }
        let Some(file) = prompted_password_file(java, source) else {
            return Err(catalog.text("run-no-prompt", &[("path", Arg::Text(path))]));
        };
        let file = file.to_string_lossy();
        let typed =
            read(&file).map_err(|e| catalog.text(e.message_id(), &[("path", Arg::Text(&file))]))?;
        return add_keystore_password(launch, &typed, source.inherited)
            .map_err(|e| launch_refusal(path, &e, catalog));
    }
    if java
        .keystore_password_credential
        .as_deref()
        .is_none_or(str::is_empty)
    {
        return Ok(());
    }
    let Some(dir) = source.credentials else {
        return Err(catalog.text("run-no-credentials", &[("path", Arg::Text(path))]));
    };
    let file = dir.join(KEYSTORE_PASSWORD_CREDENTIAL);
    let file = file.to_string_lossy();
    let credential =
        read(&file).map_err(|e| catalog.text(e.message_id(), &[("path", Arg::Text(&file))]))?;
    let added = if java.keystore_password_file == Some(true) {
        add_keystore_password_file(launch, &file, source.inherited)
    } else {
        add_keystore_password(launch, &credential, source.inherited)
    };
    added.map_err(|e| launch_refusal(path, &e, catalog))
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
