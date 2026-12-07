//! The node's environment file, read the way systemd's `EnvironmentFile=` reads it, so a file that
//! works under the old unit works under `radixd` the same.
//!
//! Supported: `KEY=VALUE`, an optional `export ` prefix, values in single or double quotes,
//! comments only at the start of a line (`#` or `;`). A `#` after a value is part of the value,
//! as in systemd: the tuning guide warns about exactly that.

/// A line that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvFileError {
    /// 1-based line number.
    pub line: usize,
}

/// Parses the file into `(name, value)` pairs, in order.
///
/// # Errors
/// [`EnvFileError`] for a line without `=`, with an invalid name or with an unclosed quote.
pub fn parse_env_file(text: &str) -> Result<Vec<(String, String)>, EnvFileError> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let err = EnvFileError { line: i + 1 };
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (name, value) = line.split_once('=').ok_or_else(|| err.clone())?;
        let name = name.trim();
        if !valid_name(name) {
            return Err(err);
        }
        out.push((name.to_owned(), unquote(value.trim()).ok_or(err)?));
    }
    Ok(out)
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn unquote(value: &str) -> Option<String> {
    for q in ['"', '\''] {
        if let Some(rest) = value.strip_prefix(q) {
            return rest.strip_suffix(q).map(str::to_owned);
        }
    }
    Some(value.to_owned())
}
