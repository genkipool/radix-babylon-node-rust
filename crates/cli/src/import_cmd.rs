//! `import [--unit=FILE]`: a `radixd.toml` for a node that `babylon-nodecli` (or a hand-written
//! unit) runs under systemd (migration). The unit says how the node is started; the
//! node's `.config` says the network, the node type and the System API.
//!
//! The file is printed, like the systemd unit, so the operator installs it with their own
//! privileges; nothing of the old installation is changed. Its first lines say how to switch
//! services and how to go back, stopping the old service first so that two processes never run
//! the same key.

use std::fmt::Write as _;

use radixd_config::{Network, NodeType};
use radixd_i18n::{Arg, Catalog};

use crate::host::Host;
use crate::install::CLASS_DATA_ARCHIVE;
use crate::node_config::{self, NodeConfig};
use crate::old_unit::{ImportError, OldUnit, node_units, parse_unit};
use crate::outcome::Refusal;
use crate::{DEFAULT_CONFIG, Outcome, exit};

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
    let network = node.network().ok_or(ImportError::UnknownNetwork)?.name();
    let node_type = node.node_type().name();
    let mut java = vec![
        format!("dist_dir = {}", quoted(unit.program_dir())),
        format!("config_file = {}", quoted(node_config_path)),
    ];
    if let Some(env) = &unit.environment_file {
        java.push(format!("environment_file = {}", quoted(env)));
    }
    if let Some(dir) = unit
        .working_dir
        .as_deref()
        .filter(|d| d.trim_end_matches('/') != unit.program_dir())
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

/// Reads a unit and its node's `.config`; the error names the path.
fn read_unit(path: &str, host: &dyn Host) -> Result<Found, Refusal> {
    let text = host
        .read(path)
        .map_err(|e| Refusal::new(e.message_id(), "path", path.to_owned()))?;
    let unit =
        parse_unit(&text).map_err(|e| Refusal::new(e.message_id(), "path", path.to_owned()))?;
    let config_path = unit
        .node_config_path()
        .map_err(|e| Refusal::new(e.message_id(), "path", path.to_owned()))?;
    let node = host
        .read(&config_path)
        .map(|t| node_config::read_properties(&t))
        .map_err(|e| Refusal::new(e.message_id(), "path", config_path.clone()))?;
    Ok(Found {
        path: path.to_owned(),
        unit,
        config_path,
        node,
    })
}

/// The node radixd already runs here (`/etc/radixd/radixd.toml`): its network and whether it is
/// a validator. A second unit of the other type is imported beside it.
fn first_imported(host: &dyn Host) -> Option<(Network, bool)> {
    let text = host.read(DEFAULT_CONFIG).ok()?;
    let config = radixd_config::check(&text, std::iter::empty()).ok()?.config;
    Some((config.network, config.node_type == NodeType::Validator))
}

/// The unit to import: the one named, else the first usual one; with a node already imported,
/// the first usual one of the other type.
fn find(
    unit_path: Option<&str>,
    first: Option<(Network, bool)>,
    host: &dyn Host,
) -> Result<Found, Refusal> {
    if let Some(p) = unit_path {
        return read_unit(p, host);
    }
    let candidates = node_units(host);
    if let Some((_, validator)) = first {
        return candidates
            .iter()
            .filter_map(|p| read_unit(p, host).ok())
            .find(|f| f.node.validator != validator)
            .ok_or(Refusal::new(
                ImportError::AlreadyImported.message_id(),
                "path",
                DEFAULT_CONFIG.to_owned(),
            ));
    }
    // Without a first node, one unit or a name is needed: with two, which goes first is the
    // operator's choice.
    match candidates.as_slice() {
        [] => Err(Refusal::new(
            ImportError::NoUnit.message_id(),
            "path",
            String::new(),
        )),
        [path] => read_unit(path, host),
        several => Err(Refusal::new(
            ImportError::SeveralUnits.message_id(),
            "path",
            several.join(", "),
        )),
    }
}

/// The command: finds and reads the unit and the node's `.config`, prints the file.
pub(crate) fn import(unit_path: Option<&str>, catalog: &Catalog, host: &dyn Host) -> Outcome {
    let refuse = |refusal: Refusal| refusal.outcome(exit::CRITICAL, catalog);
    let first = first_imported(host);
    let found = match find(unit_path, first, host) {
        Ok(f) => f,
        Err(e) => return refuse(e),
    };
    let second = match first {
        None => false,
        Some((network, _)) if found.node.network() != Some(network) => {
            return refuse(Refusal::new(
                ImportError::OtherNetwork.message_id(),
                "path",
                DEFAULT_CONFIG.to_owned(),
            ));
        }
        Some((_, validator)) if validator == found.node.validator => {
            return refuse(Refusal::new(
                ImportError::AlreadyImported.message_id(),
                "path",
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
        Err(e) => refuse(Refusal::new(e.message_id(), "path", found.config_path)),
    }
}

#[cfg(test)]
#[path = "import_cmd_tests.rs"]
mod tests;
