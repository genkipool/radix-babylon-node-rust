//! The files `init` writes for a new node: the node's `.config`, its
//! environment file with the R2 memory profile and `radixd.toml`. Pure text, so every line is
//! tested; `init_cmd` writes them.

use std::fmt::Write as _;

use crate::import_cmd::CLASS_DATA_ARCHIVE;

/// A network `init` can set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InitNetwork {
    Mainnet,
    Stokenet,
}

impl InitNetwork {
    pub(crate) fn from_arg(name: &str) -> Option<Self> {
        match name {
            "mainnet" => Some(Self::Mainnet),
            "stokenet" => Some(Self::Stokenet),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Mainnet => "mainnet",
            Self::Stokenet => "stokenet",
        }
    }

    const fn id(self) -> u8 {
        match self {
            Self::Mainnet => 1,
            Self::Stokenet => 2,
        }
    }

    /// The seed nodes, one `radix://` address per line of the network's list.
    fn seeds(self) -> Vec<&'static str> {
        let list = match self {
            Self::Mainnet => include_str!("../networks/mainnet.seeds"),
            Self::Stokenet => include_str!("../networks/stokenet.seeds"),
        };
        list.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect()
    }

    /// The genesis the node cannot know by itself: mainnet's is built into the node, Stokenet's
    /// is given as `network.genesis_data` (base64 of the compressed file).
    fn genesis(self) -> Option<&'static str> {
        match self {
            Self::Mainnet => None,
            Self::Stokenet => Some(include_str!("../networks/stokenet.genesis").trim()),
        }
    }
}

/// The node type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InitType {
    Full,
    Validator,
}

impl InitType {
    pub(crate) fn from_arg(name: &str) -> Option<Self> {
        match name {
            "full" => Some(Self::Full),
            "validator" => Some(Self::Validator),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Validator => "validator",
        }
    }
}

/// The node's own folder, inside the one `init` makes.
pub(crate) const WORK_DIR: &str = "work";

/// What `init` was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InitSpec {
    pub(crate) network: InitNetwork,
    pub(crate) node_type: InitType,
    /// Where everything of the node lives: root's folder, with the files root edits, and inside it
    /// the two the node writes in, `ledger` and [`WORK_DIR`].
    pub(crate) dir: String,
    /// The Java node distribution (holds `bin/core`).
    pub(crate) dist: String,
    /// The address other nodes reach this one at; unset, the node finds it out.
    pub(crate) host_ip: Option<String>,
    /// The ledger indexes (`--indexes=on|off`, on by default). A node sharing a ledger takes the
    /// first node's instead: the node refuses to change them on a ledger.
    pub(crate) indexes: bool,
    /// The ledger of the other node type installed on this machine, when this node shares it.
    pub(crate) shared: Option<SharedLedger>,
}

/// The ledger of a node already installed on this machine, which a node of the other type shares:
/// a validator and a full node on one server, one running at a time (owner, 2026-12-08). The node
/// refuses to open a ledger whose index flags changed, so they are copied from the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedLedger {
    pub(crate) location: String,
    pub(crate) execution_index: bool,
    pub(crate) account_index: bool,
}

impl InitSpec {
    pub(crate) fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.dir.trim_end_matches('/'))
    }

    /// A file of this node; a node sharing another's ledger names its own after its type.
    pub(crate) fn file(&self, name: &str) -> String {
        match self.shared {
            None => self.path(name),
            Some(_) => self.path(&format!("{}-{name}", self.node_type.label())),
        }
    }

    /// The folder the node itself writes in: its key, its heap dumps, its Java logs. Everything
    /// else in [`InitSpec::dir`] but the ledger belongs to root, who edits it.
    pub(crate) fn work(&self) -> String {
        self.path(WORK_DIR)
    }

    /// Its key, which the node makes on its first start.
    pub(crate) fn key(&self) -> String {
        match self.shared {
            None => self.path(&format!("{WORK_DIR}/keystore.ks")),
            Some(_) => self.path(&format!(
                "{WORK_DIR}/{}-keystore.ks",
                self.node_type.label()
            )),
        }
    }

    /// Its `radixd.toml`.
    pub(crate) fn toml_path(&self) -> String {
        match self.shared {
            None => crate::DEFAULT_CONFIG.to_owned(),
            Some(_) => format!("/etc/radixd/{}.toml", self.node_type.label()),
        }
    }

    /// Its systemd unit, without `.service`.
    pub(crate) fn unit_name(&self) -> String {
        match self.shared {
            None => "radixd".to_owned(),
            Some(_) => format!("radixd-{}", self.node_type.label()),
        }
    }
}

/// The node's own `.config`: every API on loopback (O9), the R2 limits and a key the node makes
/// on its first start. Both types keep the indexes unless `--indexes=off`, so a validator and a
/// full node can share one ledger (the node never lets them change on a ledger); with pruning
/// they cost little.
pub(crate) fn node_config(spec: &InitSpec) -> String {
    let (execution_index, account_index) = spec
        .shared
        .as_ref()
        .map_or((spec.indexes, spec.indexes), |s| {
            (s.execution_index, s.account_index)
        });
    let mut out = format!(
        "# Written by `radix-cli init` for a {kind} node on {net}.\n\
         network.id={id}\n\
         network.p2p.seed_nodes={seeds}\n",
        kind = spec.node_type.label(),
        net = spec.network.label(),
        id = spec.network.id(),
        seeds = spec.network.seeds().join(","),
    );
    if let Some(genesis) = spec.network.genesis() {
        let _ = writeln!(out, "network.genesis_data={genesis}");
    }
    if let Some(ip) = &spec.host_ip {
        let _ = writeln!(out, "network.host_ip={ip}");
    }
    let _ = write!(
        out,
        "network.p2p.listen_port=30000\n\
         network.p2p.broadcast_port=30000\n\
         network.p2p.max_inbound_channels=64\n\
         network.p2p.max_outbound_channels=32\n\
         node.key.path={key}\n\
         node.key.create_if_missing=true\n\
         db.location={ledger}\n\
         db.local_transaction_execution_index.enable={execution_index}\n\
         db.account_change_index.enable={account_index}\n\
         mempool.max_memory=268435456\n\
         api.core.bind_address=127.0.0.1\n\
         api.core.port=3333\n\
         api.core.flags.enable_unbounded_endpoints=false\n\
         api.system.bind_address=127.0.0.1\n\
         api.system.port=3334\n\
         api.prometheus.bind_address=127.0.0.1\n\
         api.prometheus.port=3335\n",
        key = spec.key(),
        ledger = spec
            .shared
            .as_ref()
            .map_or_else(|| spec.path("ledger"), |s| s.location.clone()),
    );
    out
}

/// The environment file: the R2 memory profile (plan F1-2), the R1 storage settings (plan F1-1,
/// the values measured in the A/B: WAL 7.7 times smaller while syncing) and the node's native
/// library, which `init` expects beside `bin/` in the distribution. The R1 variables are read by
/// the radixd fork of the node and ignored by the official one, so they are always written. The
/// keystore password is not here: it is a systemd credential.
pub(crate) fn environment(spec: &InitSpec) -> String {
    format!(
        "MALLOC_ARENA_MAX=2\n\
     # R1 (RocksDB): read by the radixd fork of the node, ignored by the official one.\n\
     RADIXDLT_ROCKSDB_MAX_TOTAL_WAL_SIZE_MB=1024\n\
     RADIXDLT_ROCKSDB_BLOCK_CACHE_SIZE_MB=512\n\
     RADIXDLT_ROCKSDB_MAX_OPEN_FILES=20000\n\
     JAVA_OPTS=\"-Djava.library.path={dist} --enable-preview -server -Xms2g -Xmx2g \
     -XX:MaxDirectMemorySize=512m \
     -XX:+HeapDumpOnOutOfMemoryError -XX:+UseCompressedOops \
     -Djava.security.egd=file:/dev/urandom \
     -DLog4jContextSelector=org.apache.logging.log4j.core.async.AsyncLoggerContextSelector\"\n",
        dist = spec.dist.trim_end_matches('/'),
    )
}

/// `radixd.toml` pointing at the other files and at the keystore password credential, or saying
/// the password is typed at each start when there is none.
pub(crate) fn radixd_toml(spec: &InitSpec, credential: Option<&str>) -> String {
    let password = credential.map_or_else(
        || "keystore_password_prompt = true\n".to_owned(),
        |c| format!("keystore_password_credential = \"{c}\"\n"),
    );
    format!(
        "# Written by `radix-cli init`.\n\
         schema_version = 1\n\
         network = \"{net}\"\n\
         node_type = \"{kind}\"\n\
         \n\
         [java]\n\
         dist_dir = \"{dist}\"\n\
         config_file = \"{config}\"\n\
         environment_file = \"{env}\"\n\
         working_dir = \"{dir}\"\n\
         class_data_archive = \"{CLASS_DATA_ARCHIVE}\"\n\
         {password}",
        net = spec.network.label(),
        kind = spec.node_type.label(),
        dist = spec.dist,
        config = spec.file("node.config"),
        env = spec.file("environment"),
        dir = spec.work(),
    )
}

#[cfg(test)]
#[path = "init_files_tests.rs"]
mod tests;
