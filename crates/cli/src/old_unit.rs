//! The systemd unit that runs the Java node today, as `import` finds and reads it: where units
//! live, which of them run the node's `bin/core`, and how each one starts it.

use crate::host::Host;

/// Where systemd looks for units an administrator or a package installed. `import` reads every
/// `.service` there and takes those that run the node's `bin/core`, whatever their name: a machine
/// may have a full node and a validator unit, run one at a time, named as each operator chose.
pub(crate) const UNIT_DIRS: [&str; 4] = [
    "/etc/systemd/system",
    "/usr/local/lib/systemd/system",
    "/usr/lib/systemd/system",
    "/lib/systemd/system",
];

/// The node units on this machine, by path, in the order of [`UNIT_DIRS`] and then by name.
pub(crate) fn node_units(host: &dyn Host) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for dir in UNIT_DIRS {
        for name in host.list(dir) {
            let path = format!("{dir}/{name}");
            let is_node = name.ends_with(".service")
                && host.read(&path).is_ok_and(|t| parse_unit(&t).is_ok());
            // A unit in /etc overrides one of the same name in the package directories.
            if is_node && !found.iter().any(|f| f.ends_with(&format!("/{name}"))) {
                found.push(path);
            }
        }
    }
    found
}

/// How the old unit starts the node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OldUnit {
    /// `User=`.
    pub(crate) user: Option<String>,
    /// `EnvironmentFile=`.
    pub(crate) environment_file: Option<String>,
    /// `WorkingDirectory=`.
    pub(crate) working_dir: Option<String>,
    /// The program of `ExecStart=`.
    pub(crate) program: String,
    /// The value of a `-config=` argument.
    pub(crate) config_arg: Option<String>,
}

/// Why a unit cannot be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImportError {
    /// No unit runs the node's `bin/core`.
    NoUnit,
    /// Several units do, and no node is imported yet: which goes first is the operator's choice.
    SeveralUnits,
    /// The unit has no `ExecStart=` in `[Service]`.
    NoExecStart,
    /// `ExecStart=` does not run the node's `bin/core`.
    NotTheJavaNode,
    /// No `-config=` and no `WorkingDirectory=`: the node's `.config` cannot be found.
    NoNodeConfig,
    /// `Environment=` lines: radixd takes the node's variables from one file only.
    InlineEnvironment,
    /// More than one `EnvironmentFile=`.
    SeveralEnvironmentFiles,
    /// `network.id` is missing or not a network radixd knows.
    UnknownNetwork,
    /// radixd already runs a node of this type here (`/etc/radixd/radixd.toml`).
    AlreadyImported,
    /// radixd already runs a node of another network here.
    OtherNetwork,
}

impl ImportError {
    /// The catalog id of its sentence (it takes a `path` argument).
    #[must_use]
    pub(crate) const fn message_id(&self) -> &'static str {
        match self {
            Self::NoUnit => "import-no-unit",
            Self::SeveralUnits => "import-several-units",
            Self::NoExecStart => "import-no-exec-start",
            Self::NotTheJavaNode => "import-not-the-node",
            Self::NoNodeConfig => "import-no-node-config",
            Self::InlineEnvironment => "import-inline-environment",
            Self::SeveralEnvironmentFiles => "import-several-environment-files",
            Self::UnknownNetwork => "import-unknown-network",
            Self::AlreadyImported => "import-already",
            Self::OtherNetwork => "import-other-network",
        }
    }
}

/// systemd's prefixes on a command or file (`-` ignore failure, `@`, `+`, `!`, `:`).
fn strip_prefixes(s: &str) -> &str {
    s.trim_start_matches(['-', '@', '+', '!', ':'])
}

/// Reads the `[Service]` section of a unit.
///
/// # Errors
/// [`ImportError`] when the unit does not start the Java node in a way radixd can take over.
pub(crate) fn parse_unit(text: &str) -> Result<OldUnit, ImportError> {
    let mut out = OldUnit::default();
    let mut in_service = false;
    let mut exec = None;
    for raw in text.lines() {
        let l = raw.trim();
        if l.starts_with('[') {
            in_service = l == "[Service]";
            continue;
        }
        if !in_service || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        let Some((key, value)) = l.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "User" => out.user = Some(value.to_owned()),
            "WorkingDirectory" => out.working_dir = Some(strip_prefixes(value).to_owned()),
            "EnvironmentFile" if out.environment_file.is_some() => {
                return Err(ImportError::SeveralEnvironmentFiles);
            }
            "EnvironmentFile" => out.environment_file = Some(strip_prefixes(value).to_owned()),
            "Environment" => return Err(ImportError::InlineEnvironment),
            "ExecStart" => exec = Some(value.to_owned()),
            _ => {}
        }
    }
    let exec = exec.ok_or(ImportError::NoExecStart)?;
    let mut words = exec.split_whitespace().map(|w| w.trim_matches('"'));
    strip_prefixes(words.next().unwrap_or_default()).clone_into(&mut out.program);
    if !out.program.ends_with("/bin/core") {
        return Err(ImportError::NotTheJavaNode);
    }
    out.config_arg = words
        .find_map(|w| w.strip_prefix("-config="))
        .map(str::to_owned);
    Ok(out)
}

impl OldUnit {
    /// The node's `.config`: the `-config=` argument, else `default.config` in the working
    /// directory, as the node itself resolves it.
    ///
    /// # Errors
    /// [`ImportError::NoNodeConfig`] when neither is known.
    pub(crate) fn node_config_path(&self) -> Result<String, ImportError> {
        let in_dir = |dir: &str, file: &str| format!("{}/{file}", dir.trim_end_matches('/'));
        match (&self.config_arg, &self.working_dir) {
            (Some(c), _) if c.starts_with('/') => Ok(c.clone()),
            (Some(c), Some(dir)) => Ok(in_dir(dir, c)),
            (None, Some(dir)) => Ok(in_dir(dir, "default.config")),
            _ => Err(ImportError::NoNodeConfig),
        }
    }

    /// The distribution directory: `ExecStart`'s program without `/bin/core`.
    #[must_use]
    pub(crate) fn program_dir(&self) -> &str {
        self.program.trim_end_matches("/bin/core")
    }
}

#[cfg(test)]
#[path = "old_unit_tests.rs"]
mod tests;
