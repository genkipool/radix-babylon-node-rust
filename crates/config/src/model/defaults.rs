//! The defaults of `radixd.toml`, some of which depend on the node type.

use super::{
    AdminSection, ArchiveSection, Config, Destination, IndexSection, IndexStart, IrohSection,
    JavaSection, MetricsSection, Network, NodeType, RelaySection, ServeMode, SnapshotsSection,
};

/// Default metrics address: this machine only, next to the node's own ports (3333 to 3336).
pub const DEFAULT_METRICS_BIND: &str = "127.0.0.1:3338";

/// Where the indices live by default.
pub const DEFAULT_INDEX_DIR: &str = "/var/lib/radixd/index";

/// Where the Gateway-compatible API listens by default: the Gateway API's own HTTP port in its
/// development settings (`apps/GatewayApi/Properties/launchSettings.json`), on this machine only.
pub const DEFAULT_INDEX_API_BIND: &str = "127.0.0.1:5208";

/// Threads the API reads the index on by default: half of this machine's cores (at least 1), so
/// the API leaves the other half to the node. Measured on 8 cores shared with a mainnet node:
/// with no cap 16 clients took 7.7 cores; with 4 threads 4.1 cores and two thirds of the
/// requests per second of the heaviest route; with 2 threads 2.0 cores and a third.
#[must_use]
pub fn default_index_api_read_threads() -> u16 {
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    u16::try_from(cores / 2)
        .unwrap_or(MAX_INDEX_API_READ_THREADS)
        .clamp(1, MAX_INDEX_API_READ_THREADS)
}

/// Most API read threads an operator can set (tokio's own default cap).
pub const MAX_INDEX_API_READ_THREADS: u16 = 512;

/// Default administration socket.
pub const DEFAULT_ADMIN_SOCKET: &str = "/run/radixd/admin.sock";

/// Default audit record: in the unit's `StateDirectory`, which survives reboots.
pub const DEFAULT_AUDIT_LOG: &str = "/var/lib/radixd/admin-audit.jsonl";

/// Default System API health URL of a node on this machine: the node's own default System API
/// address and port (`RadixNodeModule.java:119,125` at v1.4.0.0; 3336 is the Engine State API).
pub const DEFAULT_HEALTH_URL: &str = "http://127.0.0.1:3334/system/health";
/// Default stop grace.
pub const DEFAULT_STOP_GRACE_SECONDS: u32 = 60;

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

    /// The `Host` names the API answers besides this machine's own.
    #[must_use]
    pub fn index_api_hosts(&self) -> &[String] {
        self.index.api_hosts.as_deref().unwrap_or_default()
    }

    /// Where the Gateway-compatible API listens, after the default.
    #[must_use]
    pub fn index_api_bind(&self) -> &str {
        self.index
            .api_bind
            .as_deref()
            .unwrap_or(DEFAULT_INDEX_API_BIND)
    }

    /// Threads the API reads the index on at most, after the default.
    #[must_use]
    pub fn index_api_read_threads(&self) -> u16 {
        self.index
            .api_read_threads
            .unwrap_or_else(default_index_api_read_threads)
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

    /// The `Host` names the metrics endpoint answers besides this machine's own.
    #[must_use]
    pub fn metrics_hosts(&self) -> &[String] {
        self.metrics.hosts.as_deref().unwrap_or_default()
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
        out.index.api_read_threads = Some(self.index_api_read_threads());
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
                api_hosts: Some(Vec::new()),
                api_read_threads: Some(1),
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
                hosts: Some(Vec::new()),
            },
        }
    }
}
