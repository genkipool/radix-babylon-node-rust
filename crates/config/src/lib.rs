//! `radixd.toml`: the node's single source of truth.
//!
//! Pure: no file system, environment or clock. The caller reads the file and the environment and
//! hands both in, so every rule here is testable byte for byte.
//!
//! Two node types only, `validator` and `full`; everything else is an option of the full node.
//! The operator may change every default. Combinations that work against the node's purpose are
//! reported as [`Warning`]s, never refused (operator freedom rule, §3.1 and §3.8).
//!
//! Errors and warnings are codes with their data; the words a person reads come from the
//! catalogs (`radixd-i18n`). `Display` exists for logs only, which are English.
// Its numbers come from outside: every sum says what it does when it does not fit.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![warn(missing_docs)]
#![deny(clippy::pedantic)]

mod edit;
mod java_paths;
mod model;
mod overrides;
mod tiers;
mod warnings;

pub use edit::{Edited, set_key};
pub use model::{
    AdminSection, ArchiveSection, Config, DEFAULT_ADMIN_SOCKET, DEFAULT_AUDIT_LOG,
    DEFAULT_HEALTH_URL, DEFAULT_INDEX_API_BIND, DEFAULT_INDEX_DIR, DEFAULT_METRICS_BIND,
    DEFAULT_PUBLIC_BIND, DEFAULT_STOP_GRACE_SECONDS, Destination, IndexSection, IndexStart,
    IrohSection, JavaSection, MAX_INDEX_API_READ_THREADS, MetricsSection, Network, NodeType,
    PublicSection, RelaySection, ServeMode, SnapshotsSection, UnknownName,
    default_index_api_read_threads,
};
pub use overrides::{ENV_PREFIX, Origin, Origins};
pub use tiers::{OPERATION_KEYS, Tier, key_tier};
pub use warnings::Warning;

use std::collections::BTreeMap;

/// The schema version this build reads and writes.
pub const SCHEMA_VERSION: u32 = 1;

/// Keys without a default: the file (or the environment) must set them.
const REQUIRED: [&str; 3] = ["schema_version", "network", "node_type"];

/// Why a configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// The file is not valid TOML.
    #[error("not valid TOML at line {line}, column {column}")]
    Syntax {
        /// 1-based line in the file.
        line: usize,
        /// 1-based column in that line.
        column: usize,
    },
    /// The file has a key this schema does not know.
    #[error("unknown key {key}")]
    UnknownKey {
        /// Dotted path, e.g. `iroh.serv`.
        key: String,
    },
    /// A key without a default is set nowhere.
    #[error("missing key {key}")]
    MissingKey {
        /// Dotted path.
        key: String,
    },
    /// A key holds a value of the wrong kind or not one of its choices.
    #[error("bad value for {key:?}")]
    BadValue {
        /// Dotted path, when it could be located.
        key: Option<String>,
        /// Whether the file or the environment set it, when known.
        origin: Option<Origin>,
    },
    /// An environment variable with the prefix names no key.
    #[error("unknown environment override {name}")]
    UnknownOverride {
        /// The variable's name (never its value: it may hold a secret by mistake).
        name: String,
    },
    /// An environment variable reaches into a key the file holds as a plain value.
    #[error("environment override {name} names a key under a value")]
    OverrideHitsValue {
        /// The variable's name.
        name: String,
    },
    /// The file was written by a newer (or unknown) schema.
    #[error("unsupported schema version {found}")]
    UnsupportedSchema {
        /// The version found in the file.
        found: u32,
    },
}

/// A configuration that parsed, with where each value came from and what deserves a warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The effective configuration.
    pub config: Config,
    /// The origin of every key set by the file or the environment; the rest are defaults.
    pub origins: Origins,
    /// Combinations the operator chose that work against the node's purpose.
    pub warnings: Vec<Warning>,
}

/// Every key the schema has, as dotted paths, taken from the schema itself.
#[must_use]
pub fn known_keys() -> Vec<String> {
    toml::Table::try_from(Config::every_key())
        .map_or_default(|t| overrides::leaves(&t).into_iter().map(|(k, _)| k).collect())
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
    let known = known_keys();
    let mut table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| syntax_error(text, e.span()))?;
    if let Some((key, _)) = overrides::leaves(&table)
        .into_iter()
        .find(|(k, _)| !known.contains(k))
    {
        return Err(ConfigError::UnknownKey { key });
    }
    let mut origins = Origins::default();
    overrides::mark_file_keys(&table, &mut origins);
    overrides::apply_env(&mut table, env, &known, &mut origins)?;
    if let Some(key) = REQUIRED.iter().find(|k| !table.contains_key(**k)) {
        return Err(ConfigError::MissingKey {
            key: (*key).to_owned(),
        });
    }
    // Rendered and read back as text, so a bad value comes with the line it sits on.
    let merged = table.to_string();
    let config: Config = toml::from_str(&merged)
        .map_err(|e| bad_value(&merged, e.span().map(|s| s.start), &origins))?;
    if config.schema_version != SCHEMA_VERSION {
        return Err(ConfigError::UnsupportedSchema {
            found: config.schema_version,
        });
    }
    let refuse = |key: &str| ConfigError::BadValue {
        key: Some(key.to_owned()),
        origin: origins.get(key).copied(),
    };
    for (key, bind) in [
        ("metrics.bind", config.metrics_bind()),
        ("index.api_bind", config.index_api_bind()),
    ] {
        if !is_loopback_bind(bind) {
            return Err(refuse(key));
        }
    }
    if !(1..=MAX_INDEX_API_READ_THREADS).contains(&config.index_api_read_threads()) {
        return Err(refuse("index.api_read_threads"));
    }
    check_public(&config).map_err(refuse)?;
    for (key, hosts) in [
        ("index.api_hosts", config.index_api_hosts()),
        ("metrics.hosts", config.metrics_hosts()),
    ] {
        if !hosts.iter().all(|h| is_host_name(h)) {
            return Err(refuse(key));
        }
    }
    // A password kept as a credential and one typed at each start would both reach the unit.
    let java = &config.java;
    if java.keystore_password_prompt == Some(true)
        && java
            .keystore_password_credential
            .as_deref()
            .is_some_and(|c| !c.is_empty())
    {
        return Err(refuse("java.keystore_password_prompt"));
    }
    let warnings = warnings::collect(&config);
    Ok(Checked {
        config,
        origins,
        warnings,
    })
}

/// The key of `[public]` whose value cannot be used, if any.
fn check_public(config: &Config) -> Result<(), &'static str> {
    if config
        .public_bind()
        .parse::<std::net::SocketAddr>()
        .is_err()
    {
        return Err("public.bind");
    }
    if config.public_client_work_ms() == 0 {
        return Err("public.client_work_ms");
    }
    if config.public_client_saved_ms() == 0 {
        return Err("public.client_saved_ms");
    }
    let mut proxies = config.public.trusted_proxies.iter().flatten();
    if proxies.any(|p| parse_network(p).is_none()) {
        return Err("public.trusted_proxies");
    }
    let (certificate, key) = (&config.public.certificate, &config.public.private_key);
    let missing = |file: &Option<String>, other: &Option<String>| match file {
        Some(path) => !std::path::Path::new(path).is_absolute(),
        None => other.is_some(),
    };
    if missing(certificate, key) {
        return Err("public.certificate");
    }
    if missing(key, certificate) {
        return Err("public.private_key");
    }
    Ok(())
}

/// The network `text` names (`192.0.2.0/24`, or a lone address): its address and how many of its
/// first bits count.
pub(crate) fn parse_network(text: &str) -> Option<(std::net::IpAddr, u8)> {
    let (address, bits) = match text.split_once('/') {
        Some((address, bits)) => (address, Some(bits)),
        None => (text, None),
    };
    let address: std::net::IpAddr = address.parse().ok()?;
    let most = if address.is_ipv4() { 32 } else { 128 };
    let bits = bits.map_or(Some(most), |b| b.parse().ok())?;
    (bits <= most).then_some((address, bits))
}

/// Whether `name` is `"*"`, or a host name or IP address as a `Host` header carries it (no
/// port, no scheme, no path).
fn is_host_name(name: &str) -> bool {
    name == "*"
        || name.parse::<std::net::IpAddr>().is_ok()
        || (!name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'))
}

/// Whether `bind` is an `IP:port` on this machine only.
fn is_loopback_bind(bind: &str) -> bool {
    bind.parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback())
}

pub(crate) fn syntax_error(text: &str, span: Option<std::ops::Range<usize>>) -> ConfigError {
    let at = span.map_or(0, |s| s.start).min(text.len());
    let before = text.get(..at).unwrap_or_default();
    let line = before.matches('\n').count().saturating_add(1);
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        .saturating_add(1);
    ConfigError::Syntax { line, column }
}

/// Locates the key whose value failed: the line the error points at, under the last `[section]`.
fn bad_value(merged: &str, at: Option<usize>, origins: &Origins) -> ConfigError {
    let key = at.and_then(|at| {
        let before = merged.get(..at)?;
        let line = merged
            .get(before.rfind('\n').map_or(0, |i| i.saturating_add(1))..)?
            .lines()
            .next()?;
        let (name, _) = line.split_once('=')?;
        let section = before
            .lines()
            .rev()
            .find_map(|l| l.trim().strip_prefix('[')?.strip_suffix(']'));
        Some(match section {
            Some(s) => format!("{s}.{}", name.trim()),
            None => name.trim().to_owned(),
        })
    });
    let origin = key.as_ref().and_then(|k| origins.get(k).copied());
    ConfigError::BadValue { key, origin }
}

/// The effective value of every key, after defaults, as `dotted.key → value`: what `status` and
/// `config get` show. Built from the schema, so no key can be left out.
#[must_use]
pub fn effective(config: &Config) -> BTreeMap<String, String> {
    let set: BTreeMap<String, String> =
        toml::Table::try_from(config.resolved()).map_or_default(|t| {
            overrides::leaves(&t)
                .into_iter()
                .map(|(k, v)| {
                    let text = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
                    (k, text)
                })
                .collect()
        });
    // Keys without a default and not set (paths, say) are listed empty rather than left out.
    known_keys()
        .into_iter()
        .map(|k| {
            let v = set.get(&k).cloned().unwrap_or_default();
            (k, v)
        })
        .collect()
}

#[cfg(test)]
mod accessor_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod fuzz_tests;
#[cfg(test)]
mod keystore_tests;
#[cfg(test)]
mod metrics_tests;
#[cfg(test)]
mod public_tests;
#[cfg(test)]
mod tests;
