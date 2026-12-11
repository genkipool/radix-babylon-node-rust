//! The schema of `radixd.toml` and the defaults that depend on the node type.

use serde::{Deserialize, Serialize};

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
}

/// Default metrics address: this machine only, next to the node's own ports (3333 to 3336).
pub const DEFAULT_METRICS_BIND: &str = "127.0.0.1:3338";

/// Where the indices live by default.
pub const DEFAULT_INDEX_DIR: &str = "/var/lib/radixd/index";

/// Where the Gateway-compatible API listens by default: the Gateway API's own HTTP port in its
/// development settings (`apps/GatewayApi/Properties/launchSettings.json`), on this machine only.
pub const DEFAULT_INDEX_API_BIND: &str = "127.0.0.1:5208";

/// Default administration socket.
pub const DEFAULT_ADMIN_SOCKET: &str = "/run/radixd/admin.sock";

/// Default audit record: in the unit's `StateDirectory`, which survives reboots.
pub const DEFAULT_AUDIT_LOG: &str = "/var/lib/radixd/admin-audit.jsonl";

/// Default System API health URL of a node on this machine: the node's own default System API
/// address and port (`RadixNodeModule.java:119,125` at v1.4.0.0; 3336 is the Engine State API).
pub const DEFAULT_HEALTH_URL: &str = "http://127.0.0.1:3334/system/health";
/// Default stop grace.
pub const DEFAULT_STOP_GRACE_SECONDS: u32 = 60;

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

impl Config {
    /// Whether the node keeps its own indices, after the node type's default.
    #[must_use]
    pub fn index_enabled(&self) -> bool {
        self.index
            .enabled
            .unwrap_or(matches!(self.node_type, NodeType::Full))
    }

    /// Where the indices live, after the default.
    #[must_use]
    pub fn index_dir(&self) -> &str {
        self.index.dir.as_deref().unwrap_or(DEFAULT_INDEX_DIR)
    }

    /// Where the Gateway-compatible API listens, after the default.
    #[must_use]
    pub fn index_api_bind(&self) -> &str {
        self.index
            .api_bind
            .as_deref()
            .unwrap_or(DEFAULT_INDEX_API_BIND)
    }

    /// How an empty index is filled, after the default.
    #[must_use]
    pub fn index_start(&self) -> IndexStart {
        self.index.start.unwrap_or(IndexStart::Seed)
    }

    /// Who the iroh endpoint answers, after the default.
    #[must_use]
    pub fn serve_mode(&self) -> ServeMode {
        self.iroh.serve.unwrap_or(ServeMode::Private)
    }

    /// Whether automatic snapshots are taken, after the default.
    #[must_use]
    pub fn snapshots_enabled(&self) -> bool {
        self.snapshots.enabled.unwrap_or(self.archive.enabled)
    }

    /// The Java node's health URL, after the default.
    #[must_use]
    pub fn health_url(&self) -> &str {
        self.java
            .health_url
            .as_deref()
            .unwrap_or(DEFAULT_HEALTH_URL)
    }

    /// The administration socket, after the default.
    #[must_use]
    pub fn admin_socket(&self) -> &str {
        self.admin.socket.as_deref().unwrap_or(DEFAULT_ADMIN_SOCKET)
    }

    /// The audit record of administration actions, after the default.
    #[must_use]
    pub fn audit_log(&self) -> &str {
        self.admin.audit_log.as_deref().unwrap_or(DEFAULT_AUDIT_LOG)
    }

    /// Whether the metrics endpoint is served, after the default.
    #[must_use]
    pub fn metrics_enabled(&self) -> bool {
        self.metrics.enabled.unwrap_or(true)
    }

    /// The metrics endpoint's address, after the default.
    #[must_use]
    pub fn metrics_bind(&self) -> &str {
        self.metrics.bind.as_deref().unwrap_or(DEFAULT_METRICS_BIND)
    }

    /// The Java node's stop grace, after the default.
    #[must_use]
    pub fn stop_grace_seconds(&self) -> u32 {
        self.java
            .stop_grace_seconds
            .unwrap_or(DEFAULT_STOP_GRACE_SECONDS)
    }

    /// The same configuration with every default written out, so every key has a value.
    #[must_use]
    pub fn resolved(&self) -> Self {
        let mut out = self.clone();
        out.index.enabled = Some(self.index_enabled());
        out.index.dir = Some(self.index_dir().to_owned());
        out.index.api_bind = Some(self.index_api_bind().to_owned());
        out.index.start = Some(self.index_start());
        out.iroh.serve = Some(self.serve_mode());
        out.snapshots.enabled = Some(self.snapshots_enabled());
        out.java.health_url = Some(self.health_url().to_owned());
        out.java.stop_grace_seconds = Some(self.stop_grace_seconds());
        out.admin.socket = Some(self.admin_socket().to_owned());
        out.admin.audit_log = Some(self.audit_log().to_owned());
        out.metrics.enabled = Some(self.metrics_enabled());
        out.metrics.bind = Some(self.metrics_bind().to_owned());
        out
    }

    /// A configuration with every key present. Written as a struct literal without `..`, so a new
    /// field does not compile until it is given a value here; a test refuses an `Option` left at
    /// `None`, which would drop its key.
    pub(crate) fn every_key() -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            network: Network::Localnet,
            node_type: NodeType::Full,
            public_http: false,
            index: IndexSection {
                enabled: Some(true),
                dir: Some(String::new()),
                api_bind: Some(String::new()),
                start: Some(IndexStart::Genesis),
            },
            iroh: IrohSection {
                serve: Some(ServeMode::Off),
                relay: RelaySection { enabled: false },
            },
            archive: ArchiveSection {
                enabled: false,
                destinations: vec![Destination::Local],
            },
            snapshots: SnapshotsSection {
                enabled: Some(false),
            },
            java: JavaSection {
                dist_dir: Some(String::new()),
                config_file: Some(String::new()),
                environment_file: Some(String::new()),
                health_url: Some(String::new()),
                stop_grace_seconds: Some(0),
                class_data_archive: Some(String::new()),
                working_dir: Some(String::new()),
                keystore_password_credential: Some(String::new()),
                keystore_password_file: Some(false),
                keystore_password_prompt: Some(false),
            },
            admin: AdminSection {
                socket: Some(String::new()),
                audit_log: Some(String::new()),
            },
            metrics: MetricsSection {
                enabled: Some(true),
                bind: Some(String::new()),
            },
        }
    }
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
