//! How much each setting may be changed by someone other than root on the machine (plan §3.7):
//! the service decides this from the key, never from the tool or command that asks.
//!
//! Every key is dangerous unless listed: a new key is protected until someone decides otherwise.
//! Dangerous keys change what runs (paths, the binary, the key store), what listens or answers
//! (ports, `public_http`, iroh), where data goes or the node's identity; until wallet approval
//! exists (F5) only root on the machine changes them.

/// The tier of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// A routine change: recorded, allowed to the node's operators.
    Operation,
    /// A change only root on the machine may make for now.
    Dangerous,
}

/// The keys whose change is a routine operation.
pub const OPERATION_KEYS: [&str; 5] = [
    "java.stop_grace_seconds",
    "metrics.enabled",
    "snapshots.enabled",
    "iroh.relay.enabled",
    "archive.enabled",
];

/// The tier of changing `key` (a dotted key). Unknown keys are dangerous.
#[must_use]
pub fn key_tier(key: &str) -> Tier {
    if OPERATION_KEYS.contains(&key) {
        Tier::Operation
    } else {
        Tier::Dangerous
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_keys_are_operations_and_they_all_exist() {
        let known = crate::known_keys();
        for key in OPERATION_KEYS {
            assert!(known.iter().any(|k| k == key), "{key} is not a key");
            assert_eq!(key_tier(key), Tier::Operation);
        }
        let dangerous = known
            .iter()
            .filter(|k| key_tier(k) == Tier::Dangerous)
            .count();
        assert_eq!(dangerous, known.len() - OPERATION_KEYS.len());
        for key in [
            "public_http",
            "iroh.serve",
            "metrics.bind",
            "admin.socket",
            "admin.audit_log",
            "java.dist_dir",
            "java.keystore_password_credential",
            "java.health_url",
            "network",
            "node_type",
            "index.enabled",
            "archive.destinations",
            "no.such.key",
            "",
        ] {
            assert_eq!(key_tier(key), Tier::Dangerous, "{key}");
        }
    }
}
