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
    /// The name used in the file and on screen.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mainnet => "mainnet",
            Self::Stokenet => "stokenet",
            Self::Localnet => "localnet",
        }
    }
}

/// The two node types (plan §3.1, owner decision 2026-12-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeType {
    /// Consensus only: no indices, serves nobody.
    Validator,
    /// Everything that is not validating; the rest are options.
    Full,
}

impl NodeType {
    /// The name used in the file and on screen.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Validator => "validator",
            Self::Full => "full",
        }
    }
}

/// Who the node's iroh endpoint answers (plan §3.8.6).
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

impl ServeMode {
    /// The name used in the file and on screen.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Private => "private",
            Self::Public => "public",
        }
    }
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexSection {
    /// Unset means the node type's default (on for `full`, off for `validator`).
    pub enabled: Option<bool>,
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

/// `[http]`: the Gateway-compatible HTTPS port, a separate question from serving over iroh.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSection {
    /// Off unless chosen (the one exception to "no API port open by default", O9).
    #[serde(default)]
    pub public: bool,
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
    /// `[index]`.
    #[serde(default)]
    pub index: IndexSection,
    /// `[iroh]`.
    #[serde(default)]
    pub iroh: IrohSection,
    /// `[http]`.
    #[serde(default)]
    pub http: HttpSection,
    /// `[archive]`.
    #[serde(default)]
    pub archive: ArchiveSection,
    /// `[snapshots]`.
    #[serde(default)]
    pub snapshots: SnapshotsSection,
}

impl Config {
    /// Whether the node keeps its own indices, after the node type's default.
    #[must_use]
    pub fn index_enabled(&self) -> bool {
        self.index
            .enabled
            .unwrap_or(matches!(self.node_type, NodeType::Full))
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
}
