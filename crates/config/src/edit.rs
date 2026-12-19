//! `config set`: change one key of `radixd.toml` keeping every comment, blank line and order, and
//! only if the result is a valid configuration (validation before applying).

use toml_edit::{DocumentMut, Item, Table, Value};

use crate::overrides::key_of_var;
use crate::{Checked, ConfigError, check, known_keys};

/// A change that was accepted: the new file text, the checked result and whether an environment
/// variable hides the key (the change would then look applied and not be).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    /// The whole new file.
    pub text: String,
    /// The new configuration, checked with the same environment.
    pub checked: Checked,
    /// The `RADIXD_…` variable that overrides this key, if one is set.
    pub hidden_by: Option<String>,
}

/// Sets `key` (dotted, e.g. `iroh.serve`) to `raw` (a TOML literal, or plain text taken as a
/// string) in `text`, and checks the result with `env`.
///
/// # Errors
/// [`ConfigError::UnknownKey`] for a key the schema does not have, [`ConfigError::Syntax`] when
/// `text` is not TOML, and any refusal of the resulting configuration.
pub fn set_key(
    text: &str,
    key: &str,
    raw: &str,
    env: &[(&str, &str)],
) -> Result<Edited, ConfigError> {
    if !known_keys().iter().any(|k| k == key) {
        return Err(ConfigError::UnknownKey {
            key: key.to_owned(),
        });
    }
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| crate::syntax_error(text, e.span()))?;
    let (sections, leaf) = key.rsplit_once('.').unwrap_or(("", key));
    let mut table: &mut Table = doc.as_table_mut();
    for part in sections.split('.').filter(|s| !s.is_empty()) {
        let entry = table
            .entry(part)
            .or_insert_with(|| Item::Table(Table::new()));
        table = entry.as_table_mut().ok_or_else(|| ConfigError::BadValue {
            key: Some(key.to_owned()),
            origin: None,
        })?;
    }
    let mut value = parse_value(raw);
    match table.get_mut(leaf).and_then(Item::as_value_mut) {
        // Replace the value only: the key, its comments and the trailing comment stay.
        Some(old) => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        None => {
            table.insert(leaf, Item::Value(value));
        }
    }
    let new_text = doc.to_string();
    let checked = check(&new_text, env.to_vec())?;
    // The variable as the environment spells it: names are read case-insensitively.
    let hidden_by = env
        .iter()
        .find(|(name, _)| key_of_var(name).as_deref() == Some(key))
        .map(|(name, _)| (*name).to_owned());
    Ok(Edited {
        text: new_text,
        checked,
        hidden_by,
    })
}

/// A TOML literal when the text is one, otherwise the text as a string (as for overrides).
fn parse_value(raw: &str) -> Value {
    format!("v = {raw}")
        .parse::<DocumentMut>()
        .ok()
        .and_then(|d| d.get("v").and_then(Item::as_value).cloned())
        .unwrap_or_else(|| Value::from(raw))
}
