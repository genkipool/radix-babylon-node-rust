//! `radixd.toml`: the node's single source of truth (plan §3.1).
//!
//! Pure: no file system, environment or clock. The caller reads the file and the environment and
//! hands both in, so every rule here is testable byte for byte.
//!
//! Two node types only, `validator` and `full`; everything else is an option of the full node.
//! The operator may change every default. Combinations that work against the node's purpose are
//! reported as [`Warning`]s, never refused (operator freedom rule, §3.1 and §3.8).

mod model;
mod overrides;
mod warnings;

pub use model::{
    ArchiveSection, Config, Destination, HttpSection, IndexSection, IrohSection, Network, NodeType,
    RelaySection, ServeMode, SnapshotsSection,
};
pub use overrides::{ENV_PREFIX, Origin, Origins};
pub use warnings::Warning;

use std::collections::BTreeMap;

/// The schema version this build reads and writes.
pub const SCHEMA_VERSION: u32 = 1;

/// Why a configuration was refused. Each variant names what to fix.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    /// The text is not valid TOML, or a key or value is not one this schema knows.
    #[error("invalid configuration: {0}")]
    Invalid(String),
    /// An environment override names a key that does not exist or holds a bad value.
    #[error("invalid environment override {name}: {reason}")]
    BadOverride {
        /// The variable's name (never its value: it may hold a secret by mistake).
        name: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The file was written by a newer (or unknown) schema.
    #[error("unsupported schema version {found} (this build reads {SCHEMA_VERSION})")]
    UnsupportedSchema {
        /// The version found in the file.
        found: u32,
    },
}

/// A configuration that parsed, with where each overridden value came from and what deserves a
/// warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The effective configuration.
    pub config: Config,
    /// The origin of every key set by the file or the environment; the rest are defaults.
    pub origins: Origins,
    /// Combinations the operator chose that work against the node's purpose.
    pub warnings: Vec<Warning>,
}

/// Parses `text` (the file's contents), applies `RADIXD_<SECTION>__<KEY>` overrides from `env`,
/// and checks the result.
///
/// # Errors
/// [`ConfigError`] when the text, an override or the schema version is not acceptable. A warning
/// is never an error.
pub fn check<'a, I>(text: &str, env: I) -> Result<Checked, ConfigError>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    // Collected once so the checks below are compiled once, not once per caller's iterator type.
    let env: Vec<(&str, &str)> = env.into_iter().collect();
    check_with(text, &env)
}

fn check_with(text: &str, env: &[(&str, &str)]) -> Result<Checked, ConfigError> {
    let mut table: toml::Table =
        toml::from_str(text).map_err(|e| ConfigError::Invalid(e.message().to_owned()))?;
    let mut origins = Origins::default();
    overrides::mark_file_keys(&table, &mut origins);
    overrides::apply_env(&mut table, env, &mut origins)?;
    let config: Config = toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| ConfigError::Invalid(e.message().to_owned()))?;
    if config.schema_version != SCHEMA_VERSION {
        return Err(ConfigError::UnsupportedSchema {
            found: config.schema_version,
        });
    }
    let warnings = warnings::collect(&config);
    Ok(Checked {
        config,
        origins,
        warnings,
    })
}

/// The effective value of every option, after defaults, as `section.key → value` text: what
/// `status` and `config get` show.
#[must_use]
pub fn effective(config: &Config) -> BTreeMap<&'static str, String> {
    let mut out = BTreeMap::new();
    out.insert("network", config.network.as_str().to_owned());
    out.insert("node_type", config.node_type.as_str().to_owned());
    out.insert("index.enabled", config.index_enabled().to_string());
    out.insert("iroh.serve", config.serve_mode().as_str().to_owned());
    out.insert("iroh.relay.enabled", config.iroh.relay.enabled.to_string());
    out.insert("http.public", config.http.public.to_string());
    out.insert("archive.enabled", config.archive.enabled.to_string());
    out.insert("snapshots.enabled", config.snapshots_enabled().to_string());
    out
}

#[cfg(test)]
mod tests;
