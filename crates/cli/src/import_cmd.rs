//! `import [--unit=FILE]`: a `radixd.toml` for a node that `babylon-nodecli` (or a hand-written
//! unit) runs under systemd (plan §3.1, migration). The unit says how the node is started; the
//! node's `.config` says the network, the node type and the System API.
//!
//! The file is printed, like the systemd unit, so the operator installs it with their own
//! privileges; nothing of the old installation is changed. Its first lines say how to switch
//! services and how to go back, stopping the old service first so that two processes never run
//! the same key.

use std::fmt::Write as _;

use radixd_i18n::{Arg, Catalog};

use crate::files::Host;
use crate::node_config::{self, NodeConfig};
use crate::{DEFAULT_CONFIG, Outcome, exit, line};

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
pub(crate) fn node_units(files: &dyn Host) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for dir in UNIT_DIRS {
        for name in files.list(dir) {
            let path = format!("{dir}/{name}");
            let is_node = name.ends_with(".service")
                && files.read(&path).is_ok_and(|t| parse_unit(&t).is_ok());
            // A unit in /etc overrides one of the same name in the package directories.
            if is_node && !found.iter().any(|f| f.ends_with(&format!("/{name}"))) {
                found.push(path);
            }
        }
    }
    found
}

/// The directory systemd makes for the service with `StateDirectory=radixd`.
pub(crate) const STATE_DIRECTORY: &str = "/var/lib/radixd/";
/// Where an imported node keeps its class data archive.
pub(crate) const CLASS_DATA_ARCHIVE: &str = "/var/lib/radixd/classes.jsa";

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
    pub(crate) fn dist_dir(&self) -> &str {
        self.program.trim_end_matches("/bin/core")
    }
}

/// A TOML basic string.
fn quoted(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `radixd.toml` text for the unit and the node's `.config`, after `header` (comment lines).
///
/// # Errors
/// [`ImportError::UnknownNetwork`] when `network.id` is not one radixd knows.
pub(crate) fn radixd_toml(
    unit: &OldUnit,
    node_config_path: &str,
    node: &NodeConfig,
    header: &str,
) -> Result<String, ImportError> {
    let network = node.network().ok_or(ImportError::UnknownNetwork)?;
    let node_type = if node.validator { "validator" } else { "full" };
    let mut java = vec![
        format!("dist_dir = {}", quoted(unit.dist_dir())),
        format!("config_file = {}", quoted(node_config_path)),
    ];
    if let Some(env) = &unit.environment_file {
        java.push(format!("environment_file = {}", quoted(env)));
    }
    if let Some(dir) = unit
        .working_dir
        .as_deref()
        .filter(|d| d.trim_end_matches('/') != unit.dist_dir())
    {
        java.push(format!("working_dir = {}", quoted(dir)));
    }
    java.push(format!(
        "health_url = {}",
        quoted(&node.system_health_url())
    ));
    java.push(format!(
        "class_data_archive = {}",
        quoted(CLASS_DATA_ARCHIVE)
    ));
    Ok(format!(
        "{header}schema_version = 1\nnetwork = \"{network}\"\nnode_type = \"{node_type}\"\n\n[java]\n{}\n",
        java.join("\n")
    ))
}

/// The unit's name for `systemctl`: its file name without the directory.
fn unit_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn comment(text: &str) -> String {
    let mut out = String::new();
    for l in text.lines() {
        let _ = writeln!(out, "# {l}");
    }
    out
}

/// A unit read with its node's `.config`.
struct Found {
    path: String,
    unit: OldUnit,
    config_path: String,
    node: NodeConfig,
}

/// Reads a unit and its node's `.config`; the error is a message id and the path it names.
fn read_unit(path: &str, files: &dyn Host) -> Result<Found, (&'static str, String)> {
    let text = files
        .read(path)
        .map_err(|e| (e.message_id(), path.to_owned()))?;
    let unit = parse_unit(&text).map_err(|e| (e.message_id(), path.to_owned()))?;
    let config_path = unit
        .node_config_path()
        .map_err(|e| (e.message_id(), path.to_owned()))?;
    let node = files
        .read(&config_path)
        .map(|t| node_config::read_properties(&t))
        .map_err(|e| (e.message_id(), config_path.clone()))?;
    Ok(Found {
        path: path.to_owned(),
        unit,
        config_path,
        node,
    })
}

/// The node radixd already runs here (`/etc/radixd/radixd.toml`): its network and whether it is
/// a validator. A second unit of the other type is imported beside it.
fn first_imported(files: &dyn Host) -> Option<(&'static str, bool)> {
    let text = files.read(DEFAULT_CONFIG).ok()?;
    let config = radixd_config::check(&text, std::iter::empty()).ok()?.config;
    let network = match config.network {
        radixd_config::Network::Mainnet => "mainnet",
        radixd_config::Network::Stokenet => "stokenet",
        radixd_config::Network::Localnet => "localnet",
    };
    Some((
        network,
        config.node_type == radixd_config::NodeType::Validator,
    ))
}

/// The unit to import: the one named, else the first usual one; with a node already imported,
/// the first usual one of the other type.
fn find(
    unit_path: Option<&str>,
    first: Option<(&str, bool)>,
    files: &dyn Host,
) -> Result<Found, (&'static str, String)> {
    if let Some(p) = unit_path {
        return read_unit(p, files);
    }
    let candidates = node_units(files);
    if let Some((_, validator)) = first {
        return candidates
            .iter()
            .filter_map(|p| read_unit(p, files).ok())
            .find(|f| f.node.validator != validator)
            .ok_or((
                ImportError::AlreadyImported.message_id(),
                DEFAULT_CONFIG.to_owned(),
            ));
    }
    // Without a first node, one unit or a name is needed: with two, which goes first is the
    // operator's choice.
    match candidates.as_slice() {
        [] => Err((ImportError::NoUnit.message_id(), String::new())),
        [path] => read_unit(path, files),
        several => Err((ImportError::SeveralUnits.message_id(), several.join(", "))),
    }
}

/// The command: finds and reads the unit and the node's `.config`, prints the file.
pub(crate) fn import(unit_path: Option<&str>, catalog: &Catalog, files: &dyn Host) -> Outcome {
    let refuse = |(id, path): (&str, String)| {
        Outcome::err(
            exit::CRITICAL,
            line(catalog.text(id, &[("path", Arg::Text(&path))])),
        )
    };
    let first = first_imported(files);
    let found = match find(unit_path, first, files) {
        Ok(f) => f,
        Err(e) => return refuse(e),
    };
    let second = match first {
        None => false,
        Some((network, _)) if found.node.network() != Some(network) => {
            return refuse((
                ImportError::OtherNetwork.message_id(),
                DEFAULT_CONFIG.to_owned(),
            ));
        }
        Some((_, validator)) if validator == found.node.validator => {
            return refuse((
                ImportError::AlreadyImported.message_id(),
                DEFAULT_CONFIG.to_owned(),
            ));
        }
        Some(_) => true,
    };
    let user = found.unit.user.as_deref().unwrap_or("root");
    let kind = if found.node.validator {
        "validator"
    } else {
        "full"
    };
    let header = comment(&catalog.text(
        if second {
            "import-header-second"
        } else {
            "import-header"
        },
        &[
            ("unit", Arg::Text(&found.path)),
            ("old", Arg::Text(unit_name(&found.path))),
            ("user", Arg::Text(user)),
            ("type", Arg::Text(kind)),
        ],
    ));
    match radixd_toml(&found.unit, &found.config_path, &found.node, &header) {
        Ok(toml) => Outcome::out(exit::OK, toml),
        Err(e) => refuse((e.message_id(), found.config_path)),
    }
}

#[cfg(test)]
#[path = "import_cmd_tests.rs"]
mod tests;
