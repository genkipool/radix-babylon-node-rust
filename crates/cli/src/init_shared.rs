//! A validator and a full node on one server, one running at a time: an operator may keep both
//! and start one or the other. When `/etc/radixd/radixd.toml` holds the other node type, `init`
//! adds the new one beside it: its own key and files, `/etc/radixd/<type>.toml` and
//! `radixd-<type>.service`, the same ledger with the same index flags, and a unit that conflicts
//! with `radixd.service`.

use radixd_config::{Network, NodeType};

use crate::DEFAULT_CONFIG;
use crate::files::Host;
use crate::init_cmd::Stop;
use crate::init_files::{InitNetwork, InitType, SharedLedger, WORK_DIR};

/// The unit of the node already installed.
pub(crate) const FIRST_UNIT: &str = "radixd.service";
const FIRST_UNIT_PATH: &str = "/etc/systemd/system/radixd.service";

/// Whether `path` is a second node's configuration (`/etc/radixd/full.toml` or `validator.toml`),
/// whose unit must conflict with the first node's.
pub(crate) fn is_second_node_config(path: &str) -> bool {
    matches!(path, "/etc/radixd/full.toml" | "/etc/radixd/validator.toml")
}

/// What the second node takes from the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FirstNode {
    pub(crate) ledger: SharedLedger,
    /// The user the first node runs as, who owns the ledger.
    pub(crate) user: String,
    /// The first node's folder: the second node's files go beside its own.
    pub(crate) dir: String,
}

/// The node of the other type installed on this machine, if there is one. A node of the same
/// type, of another network, or one whose files cannot be read is refused: init never guesses.
pub(crate) fn first_node(
    network: InitNetwork,
    node_type: InitType,
    host: &dyn Host,
) -> Result<Option<FirstNode>, Stop> {
    let taken = || ("init-exists", "path", DEFAULT_CONFIG.to_owned());
    let Ok(text) = host.read(DEFAULT_CONFIG) else {
        return match host.mode(DEFAULT_CONFIG) {
            None => Ok(None),
            Some(_) => Err(taken()),
        };
    };
    let config = radixd_config::check(&text, std::iter::empty())
        .map_err(|_| taken())?
        .config;
    let same_network = matches!(
        (config.network, network),
        (Network::Mainnet, InitNetwork::Mainnet) | (Network::Stokenet, InitNetwork::Stokenet)
    );
    if !same_network {
        return Err(("init-other-network", "path", DEFAULT_CONFIG.to_owned()));
    }
    let first_type = match config.node_type {
        NodeType::Full => InitType::Full,
        NodeType::Validator => InitType::Validator,
    };
    if first_type == node_type {
        return Err(taken());
    }
    let node_file = config
        .java
        .config_file()
        .map(str::to_owned)
        .ok_or_else(taken)?;
    let dir = config
        .java
        .working_dir()
        .map(|d| folder(d, &node_file).to_owned())
        .ok_or_else(taken)?;
    let node_text = host
        .read(&node_file)
        .map_err(|e| (e.message_id(), "path", node_file.clone()))?;
    let ledger = shared_ledger(&node_text).ok_or(("init-no-ledger", "path", node_file))?;
    let user = host
        .read(FIRST_UNIT_PATH)
        .ok()
        .and_then(|unit| setting(&unit, "User").map(str::to_owned))
        .ok_or(("init-no-unit-user", "path", FIRST_UNIT_PATH.to_owned()))?;
    Ok(Some(FirstNode { ledger, user, dir }))
}

/// The folder of a node that works in `working_dir`: the one above it when `init` made it
/// ([`WORK_DIR`] beside the node's `.config`), and itself in any other installation.
fn folder<'a>(working_dir: &'a str, node_file: &str) -> &'a str {
    let working_dir = working_dir.trim_end_matches('/');
    working_dir
        .strip_suffix(WORK_DIR)
        .and_then(|d| d.strip_suffix('/'))
        .filter(|d| node_file.rsplit_once('/').is_some_and(|(of, _)| of == *d))
        .unwrap_or(working_dir)
}

/// `key=value` in a `.config` or unit file.
fn setting<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The first node's ledger and index flags; an index it does not set is on, as in the node.
fn shared_ledger(node_config: &str) -> Option<SharedLedger> {
    let flag = |key| setting(node_config, key).is_none_or(|v| v == "true");
    Some(SharedLedger {
        location: setting(node_config, "db.location")?.to_owned(),
        execution_index: flag("db.local_transaction_execution_index.enable"),
        account_index: flag("db.account_change_index.enable"),
    })
}

#[cfg(test)]
#[path = "init_shared_tests.rs"]
mod tests;
