//! What the service decides about an action asked over the administration socket:
//! who may, what changes and what the audit record says. The service shell only carries it out.
//!
//! Tiers are enforced here, in the service, never in the MCP or the CLI: a client that talks to
//! the socket directly gets the same answer.

use radixd_admin_core::{Refusal, Request, refuse_because, refuse_with};
use radixd_config::{ConfigError, Tier, key_tier, set_key};

/// The process at the other end of the socket, from the kernel (`SO_PEERCRED`), never from what
/// the client says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caller {
    /// Its user id.
    pub uid: u32,
    /// Its process id.
    pub pid: i32,
}

/// Whether `caller` may ask `request`. A dangerous change needs root on the machine until wallet
/// approval exists (F5); an unknown caller is not root.
///
/// # Errors
/// `not-root` for a dangerous change from anyone else.
pub fn authorize(request: &Request, caller: Option<Caller>) -> Result<(), Refusal> {
    let root = caller.is_some_and(|c| c.uid == 0);
    match request {
        Request::ConfigSet { key, .. } if key_tier(key) == Tier::Dangerous && !root => {
            Err(refuse_with("not-root"))
        }
        _ => Ok(()),
    }
}

/// The new file text for `config_set`, checked as `config set` checks it.
///
/// # Errors
/// `config-syntax` when the file itself does not read, `config-refused` when the key or its new
/// value is not acceptable, `config-hidden` when a
/// `RADIXD_…` variable overrides the key (the change would look applied and not be).
pub fn prepare_config(
    text: &str,
    key: &str,
    value: &str,
    env: &[(String, String)],
) -> Result<String, Refusal> {
    let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let edited = set_key(text, key, value, &pairs).map_err(|e| match e {
        ConfigError::Syntax { line, column } => {
            refuse_because("config-syntax", format!("{line}:{column}"))
        }
        _ => refuse_with("config-refused"),
    })?;
    if edited.hidden_by.is_some() {
        return Err(refuse_with("config-hidden"));
    }
    Ok(edited.text)
}

/// One line of the audit record (JSON, without the newline): when, who, what and the outcome,
/// `accepted` or the refusal code.
#[must_use]
pub fn audit_line(unix: u64, caller: Option<Caller>, request: &Request, outcome: &str) -> String {
    let mut line = serde_json::json!({
        "unix": unix,
        "uid": caller.map(|c| c.uid),
        "pid": caller.map(|c| c.pid),
        "method": request.method(),
        "outcome": outcome,
    });
    if let Request::ConfigSet { key, value } = request {
        line["key"] = key.as_str().into();
        line["value"] = value.as_str().into();
    }
    line.to_string()
}

/// The audit record's size before it is rotated: with the one previous file kept, the record
/// never takes more than twice this, however many requests a local client sends.
pub const AUDIT_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Appends `line` to the audit record, created 0600 if missing, and waits for the disk. A record
/// that would pass [`AUDIT_MAX_BYTES`] is first renamed to `<path>.1`, replacing the older one.
///
/// # Errors
/// When the record cannot be opened, rotated or written: the action is then refused.
pub fn append_audit(path: &std::path::Path, line: &str) -> std::io::Result<()> {
    append_audit_capped(path, line, AUDIT_MAX_BYTES)
}

fn append_audit_capped(path: &std::path::Path, line: &str, max: u64) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let text = format!("{line}\n");
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    if size > 0 && size + text.len() as u64 > max {
        let mut older = path.as_os_str().to_owned();
        older.push(".1");
        std::fs::rename(path, older)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_data()
}

#[cfg(test)]
#[path = "admin_actions_tests.rs"]
mod tests;
