//! `RADIXD_<SECTION>__<KEY>` environment overrides, and where each value came from.
//!
//! `status` shows the origin of every value, and `config set` warns when a variable hides the key
//! being changed (otherwise the change would look applied and not be).

use std::collections::BTreeMap;

use crate::ConfigError;

/// Every environment override starts with this.
pub const ENV_PREFIX: &str = "RADIXD_";

/// The keys an override may set, as dotted paths. Kept beside the schema and checked against it
/// by the tests, so a new key cannot be forgotten here.
pub(crate) const KNOWN_KEYS: &[&str] = &[
    "schema_version",
    "network",
    "node_type",
    "index.enabled",
    "iroh.serve",
    "iroh.relay.enabled",
    "http.public",
    "archive.enabled",
    "archive.destinations",
    "snapshots.enabled",
];

/// Where a value came from. A key absent from [`Origins`] is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Written in `radixd.toml`.
    File,
    /// Set by an environment variable, which wins over the file.
    Env,
}

/// The origin of each key that was not left at its default, by dotted path.
pub type Origins = BTreeMap<String, Origin>;

/// Records every leaf key present in the file.
pub(crate) fn mark_file_keys(table: &toml::Table, origins: &mut Origins) {
    walk(table, "", &mut |path| {
        origins.insert(path, Origin::File);
    });
}

fn walk(table: &toml::Table, prefix: &str, visit: &mut impl FnMut(String)) {
    for (key, value) in table {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            toml::Value::Table(inner) => walk(inner, &path, visit),
            _ => visit(path),
        }
    }
}

/// Applies every `RADIXD_…` variable in `env` to `table`. Other variables are ignored.
pub(crate) fn apply_env(
    table: &mut toml::Table,
    env: &[(&str, &str)],
    origins: &mut Origins,
) -> Result<(), ConfigError> {
    for &(name, raw) in env {
        let Some(rest) = name.strip_prefix(ENV_PREFIX) else {
            continue;
        };
        let path = rest.to_ascii_lowercase().replace("__", ".");
        if !KNOWN_KEYS.contains(&path.as_str()) {
            return Err(bad(name, "no such key"));
        }
        set_path(table, &path, parse_value(raw)).map_err(|reason| bad(name, reason))?;
        origins.insert(path, Origin::Env);
    }
    Ok(())
}

fn bad(name: &str, reason: &str) -> ConfigError {
    ConfigError::BadOverride {
        name: name.to_owned(),
        reason: reason.to_owned(),
    }
}

/// A TOML literal when the text is one (`true`, `3`, `["s3"]`), otherwise the text as a string,
/// so `RADIXD_NETWORK=stokenet` needs no quotes.
fn parse_value(raw: &str) -> toml::Value {
    format!("v = {raw}")
        .parse::<toml::Table>()
        .ok()
        .and_then(|mut t| t.remove("v"))
        .unwrap_or_else(|| toml::Value::String(raw.to_owned()))
}

fn set_path(table: &mut toml::Table, path: &str, value: toml::Value) -> Result<(), &'static str> {
    let (sections, leaf) = path.rsplit_once('.').unwrap_or(("", path));
    let mut current = table;
    for part in sections.split('.').filter(|s| !s.is_empty()) {
        let entry = current
            .entry(part.to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        current = entry
            .as_table_mut()
            .ok_or("a section in the file has the same name as a value")?;
    }
    current.insert(leaf.to_owned(), value);
    Ok(())
}
