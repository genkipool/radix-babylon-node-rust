//! `RADIXD_<SECTION>__<KEY>` environment overrides, and where each value came from.
//!
//! `status` shows the origin of every value, and `config set` warns when a variable hides the key
//! being changed (otherwise the change would look applied and not be).

use std::collections::BTreeMap;

use crate::ConfigError;

/// Every environment override starts with this.
pub const ENV_PREFIX: &str = "RADIXD_";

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

/// Every leaf of `table` as `(dotted path, value)`, in order.
pub(crate) fn leaves(table: &toml::Table) -> Vec<(String, &toml::Value)> {
    let mut out = Vec::new();
    walk(table, "", &mut out);
    out
}

fn walk<'a>(table: &'a toml::Table, prefix: &str, out: &mut Vec<(String, &'a toml::Value)>) {
    for (key, value) in table {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match value {
            toml::Value::Table(inner) => walk(inner, &path, out),
            _ => out.push((path, value)),
        }
    }
}

/// Records every leaf key present in the file.
pub(crate) fn mark_file_keys(table: &toml::Table, origins: &mut Origins) {
    for (path, _) in leaves(table) {
        origins.insert(path, Origin::File);
    }
}

/// The configuration key a `RADIXD_…` variable sets (`RADIXD_IROH__SERVE` → `iroh.serve`), read
/// case-insensitively; `None` for any other variable. The one place that maps names to keys.
pub(crate) fn key_of_var(name: &str) -> Option<String> {
    let rest = name.strip_prefix(ENV_PREFIX)?;
    Some(rest.to_ascii_lowercase().replace("__", "."))
}

/// Applies every `RADIXD_…` variable in `env` to `table`. Other variables are ignored.
pub(crate) fn apply_env(
    table: &mut toml::Table,
    env: &[(&str, &str)],
    known: &[String],
    origins: &mut Origins,
) -> Result<(), ConfigError> {
    for &(name, raw) in env {
        let Some(path) = key_of_var(name) else {
            continue;
        };
        if !known.contains(&path) {
            return Err(ConfigError::UnknownOverride {
                name: name.to_owned(),
            });
        }
        if !set_path(
            table,
            &path,
            literal_or_text(raw, |t| toml::Value::String(t.to_owned())),
        ) {
            return Err(ConfigError::OverrideHitsValue {
                name: name.to_owned(),
            });
        }
        origins.insert(path, Origin::Env);
    }
    Ok(())
}

/// A TOML literal when the whole text is one (`true`, `3`, `["s3"]`), otherwise the text as a
/// string, so `RADIXD_NETWORK=stokenet` needs no quotes. The one rule for overrides and
/// `config set`, over either TOML value type. Text with a comment or a second line is text, never
/// a literal with its tail dropped.
pub(crate) fn literal_or_text<V: std::str::FromStr>(raw: &str, text: impl FnOnce(&str) -> V) -> V {
    raw.trim().parse().unwrap_or_else(|_| text(raw))
}

/// Sets `path` in `table`, creating sections. False when a section on the way is a value in the
/// file (`iroh = 3` and then `RADIXD_IROH__SERVE`).
fn set_path(table: &mut toml::Table, path: &str, value: toml::Value) -> bool {
    let (sections, leaf) = path.rsplit_once('.').unwrap_or(("", path));
    let mut current = table;
    for part in sections.split('.').filter(|s| !s.is_empty()) {
        let entry = current
            .entry(part.to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        let Some(inner) = entry.as_table_mut() else {
            return false;
        };
        current = inner;
    }
    current.insert(leaf.to_owned(), value);
    true
}
