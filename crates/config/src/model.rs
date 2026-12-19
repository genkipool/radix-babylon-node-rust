//! The schema of `radixd.toml` and the defaults that depend on the node type.

use serde::{Deserialize, Serialize};

mod defaults;

pub use defaults::{
    DEFAULT_ADMIN_SOCKET, DEFAULT_AUDIT_LOG, DEFAULT_HEALTH_URL, DEFAULT_INDEX_API_BIND,
    DEFAULT_INDEX_DIR, DEFAULT_METRICS_BIND, DEFAULT_STOP_GRACE_SECONDS,
    MAX_INDEX_API_READ_THREADS, default_index_api_read_threads,
};

/// Which Radix network the node joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    /// The production network.
    Mainnet,
    /// The public test network.
    Stokenet,
    /// A private single-machine development network (network id 240, prefix `loc`).
    Localnet,
}

impl Network {
    /// Its name, as the configuration file writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mainnet => "mainnet",
            Self::Stokenet => "stokenet",
            Self::Localnet => "localnet",
        }
    }
}

/// The two node types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeType {
    /// Consensus only: no indices, serves nobody.
    Validator,
    /// Everything that is not validating; the rest are options.
    Full,
}

/// Who the node's iroh endpoint answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServeMode {
    /// No iroh endpoint.
    Off,
    /// Only the operator's own apps and nodes (`[iroh] allow` and tunnel peers).
    Private,
    /// Anyone, with the public per-client limits ("Servir a otros").
    Public,
}

/// How `radixd run` fills an empty index before following the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IndexStart {
    /// From the node's own database at its current version, then the tip (measured on mainnet:
    /// 1 h 41 min, 2.2 GiB peak).
    Seed,
    /// Every transaction from genesis through the Core API (measured: about 2000 versions/s,
    /// days on mainnet); needs a node that kept its whole history.
    Genesis,
}

/// Where the Archive option uploads history and snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Destination {
    /// Kept on this machine only.
    Local,
    /// The Internet Archive.
    #[serde(rename = "archive.org")]
    ArchiveOrg,
    /// A Hugging Face dataset.
    Huggingface,
    /// An S3-compatible bucket.
    S3,
}

/// `[index]`: the node's own indices and API.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexSection {
    /// Unset means the node type's default (on for `full`, off for `validator`).
    pub enabled: Option<bool>,
    /// Where the indices live. Unset means [`DEFAULT_INDEX_DIR`].
    pub dir: Option<String>,
    /// Where the Gateway-compatible API listens, `IP:port` on this machine only (`public_http`
    /// is what opens it to others). Unset means [`DEFAULT_INDEX_API_BIND`].
    pub api_bind: Option<String>,
    /// `Host` names the API answers besides this machine's own (against DNS rebinding);
    /// `"*"` answers any. Unset means none.
    pub api_hosts: Option<Vec<String>>,
    /// Threads the API reads the index on at most (1 to [`MAX_INDEX_API_READ_THREADS`]); more
    /// requests wait their turn, so the API cannot take the node's CPU. Unset means
    /// [`default_index_api_read_threads`], half of this machine's cores.
    pub api_read_threads: Option<u16>,
    /// How an empty index is filled. Unset means [`IndexStart::Seed`].
    pub start: Option<IndexStart>,
}

/// `[iroh.relay]`: the operator's own iroh relay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelaySection {
    /// Off unless chosen.
    #[serde(default)]
    pub enabled: bool,
}

/// `[iroh]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IrohSection {
    /// Unset means `private` for both node types.
    pub serve: Option<ServeMode>,
    /// The relay option.
    #[serde(default)]
    pub relay: RelaySection,
}

/// `[archive]`: the master switch for keeping, exporting and serving full history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveSection {
    /// Off unless chosen.
    #[serde(default)]
    pub enabled: bool,
    /// Where history and snapshots go; ignored while the option is off.
    #[serde(default)]
    pub destinations: Vec<Destination>,
}

/// `[snapshots]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotsSection {
    /// Unset means: on exactly when the Archive option is on.
    pub enabled: Option<bool>,
}

/// `[java]`: the Java node `radixd` runs as its child in Block A.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JavaSection {
    /// The node distribution directory (holds `bin/core`).
    pub dist_dir: Option<String>,
    /// The node's own `.config` file, passed as `-config=`.
    pub config_file: Option<String>,
    /// An environment file read like systemd's `EnvironmentFile=` (JVM options, `RocksDB` tuning).
    pub environment_file: Option<String>,
    /// The node's System API health URL.
    pub health_url: Option<String>,
    /// Seconds a stopping node gets before it is killed.
    pub stop_grace_seconds: Option<u32>,
    /// The JVM class data archive (`AppCDS`): made on one run, used on the next ones to start
    /// faster. Unset, no archive is made or used. Its directory must belong to the node's user.
    pub class_data_archive: Option<String>,
    /// The node's working directory, where its relative paths (such as `logs/`) start. Unset,
    /// the distribution directory, as in the node's image; a node installed by `babylonnode`
    /// runs from its configuration directory instead.
    pub working_dir: Option<String>,
    /// The keystore password as a systemd credential: the file the unit loads (`*.cred`,
    /// encrypted by `systemd-creds`, or a root-only plain file). radixd hands it to the node, so
    /// it is no longer in the environment file. Unset, the environment file holds it.
    pub keystore_password_credential: Option<String>,
    /// The node reads the password from the credential file itself (the radixd fork of the node,
    /// `RADIX_NODE_KEYSTORE_PASSWORD_FILE`), so the password never enters its environment. Leave
    /// it unset for the official node, which only reads the variable.
    pub keystore_password_file: Option<bool>,
    /// The password is typed at each start instead of kept (`systemd-ask-password`, run by the
    /// unit as root): radixd reads it from the service's runtime folder and removes the file.
    /// Exclusive with `keystore_password_credential`.
    pub keystore_password_prompt: Option<bool>,
}

/// The `[java]` paths as the code uses them: an empty path means unset, as if the key were left
/// out, so every command reads one answer.
impl JavaSection {
    /// The node's `.config` file.
    #[must_use]
    pub fn config_file(&self) -> Option<&str> {
        chosen(self.config_file.as_ref())
    }

    /// The environment file.
    #[must_use]
    pub fn environment_file(&self) -> Option<&str> {
        chosen(self.environment_file.as_ref())
    }

    /// The node distribution directory.
    #[must_use]
    pub fn dist_dir(&self) -> Option<&str> {
        chosen(self.dist_dir.as_ref())
    }

    /// The node's working directory.
    #[must_use]
    pub fn working_dir(&self) -> Option<&str> {
        chosen(self.working_dir.as_ref())
    }

    /// The JVM class data archive.
    #[must_use]
    pub fn class_data_archive(&self) -> Option<&str> {
        chosen(self.class_data_archive.as_ref())
    }
}

fn chosen(path: Option<&String>) -> Option<&str> {
    path.map(String::as_str).filter(|p| !p.is_empty())
}

/// `[admin]`: the local administration socket.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminSection {
    /// Path of the Unix socket the CLI talks to; it is created 0600.
    pub socket: Option<String>,
    /// The append-only record of every action asked over the socket (who, what, when, outcome).
    /// An action that cannot be recorded is refused.
    pub audit_log: Option<String>,
}

/// `[metrics]`: the Prometheus endpoint radixd serves, its own metrics followed by the Java
/// node's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsSection {
    /// Whether the endpoint is served; on unless turned off.
    pub enabled: Option<bool>,
    /// `IP:port` it listens on. Only a loopback address is accepted until the endpoint can ask
    /// for a token.
    pub bind: Option<String>,
    /// `Host` names the endpoint answers besides this machine's own (against DNS rebinding);
    /// `"*"` answers any. Unset means none.
    pub hosts: Option<Vec<String>>,
}

/// The whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Schema version, for automatic migration on upgrade.
    pub schema_version: u32,
    /// Which network.
    pub network: Network,
    /// Which node type.
    pub node_type: NodeType,
    /// The Gateway-compatible HTTPS port: a separate question from serving over iroh, off unless
    /// chosen (the one exception to "no API port open by default", O9).
    #[serde(default)]
    pub public_http: bool,
    /// `[index]`.
    #[serde(default)]
    pub index: IndexSection,
    /// `[iroh]`.
    #[serde(default)]
    pub iroh: IrohSection,
    /// `[archive]`.
    #[serde(default)]
    pub archive: ArchiveSection,
    /// `[snapshots]`.
    #[serde(default)]
    pub snapshots: SnapshotsSection,
    /// `[java]`.
    #[serde(default)]
    pub java: JavaSection,
    /// `[admin]`.
    #[serde(default)]
    pub admin: AdminSection,
    /// `[metrics]`.
    #[serde(default)]
    pub metrics: MetricsSection,
}

#[cfg(test)]
mod network_name_tests {
    use super::Network;

    #[test]
    fn a_network_s_name_is_how_the_file_writes_it() {
        for (n, name) in [
            (Network::Mainnet, "mainnet"),
            (Network::Stokenet, "stokenet"),
            (Network::Localnet, "localnet"),
        ] {
            assert_eq!(n.name(), name);
            assert_eq!(toml::Value::try_from(n).unwrap().as_str(), Some(name));
        }
    }
}
