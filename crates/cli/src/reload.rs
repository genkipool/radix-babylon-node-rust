//! What a reload (SIGHUP, `systemctl reload radixd`) does with a changed `radixd.toml`: the few
//! settings radixd can change while the node runs are applied; the rest wait for a restart, and
//! `status` says which (plan §3.1: never pretend a setting was applied).

use radixd_config::{Config, effective};

/// Settings a reload applies at once: how radixd probes the node and how long a stop waits.
pub const HOT_KEYS: [&str; 2] = ["java.health_url", "java.stop_grace_seconds"];

/// What changed, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reload {
    /// Hot settings that differ from the ones in use: apply them now.
    pub apply: Vec<String>,
    /// Every other setting that differs from the one the node was started with.
    pub pending_restart: Vec<String>,
}

/// Compares `new` with the settings the node was started with (`started`) and the ones in use now
/// (`current`, which hot changes have moved on from `started`).
#[must_use]
pub fn plan_reload(started: &Config, current: &Config, new: &Config) -> Reload {
    let (started, current, new) = (effective(started), effective(current), effective(new));
    let differs =
        |a: &std::collections::BTreeMap<String, String>, k: &String| a.get(k) != new.get(k);
    let hot = |k: &String| HOT_KEYS.contains(&k.as_str());
    Reload {
        apply: new
            .keys()
            .filter(|k| hot(k) && differs(&current, k))
            .cloned()
            .collect(),
        pending_restart: new
            .keys()
            .filter(|k| !hot(k) && differs(&started, k))
            .cloned()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(extra: &str) -> Config {
        let text =
            format!("schema_version = 1\nnetwork = \"stokenet\"\nnode_type = \"full\"\n{extra}");
        radixd_config::check(&text, std::iter::empty())
            .unwrap()
            .config
    }

    #[test]
    fn hot_settings_apply_and_the_rest_wait_for_a_restart() {
        let started = config("");
        let new = config(
            "[java]\nstop_grace_seconds = 5\n[metrics]\nbind = \"127.0.0.1:9000\"\n[index]\nenabled = false\n",
        );
        assert_eq!(
            plan_reload(&started, &started, &new),
            Reload {
                apply: vec!["java.stop_grace_seconds".into()],
                pending_restart: vec!["index.enabled".into(), "metrics.bind".into()],
            }
        );
    }

    #[test]
    fn an_applied_setting_is_not_applied_twice_and_a_reverted_one_is_no_longer_pending() {
        let started = config("");
        let current = config("[java]\nhealth_url = \"http://127.0.0.1:4334/system/health\"\n");
        assert_eq!(plan_reload(&started, &current, &current), Reload::default());
        // Back to the started settings: the health URL moves back, nothing waits.
        assert_eq!(
            plan_reload(&started, &current, &started),
            Reload {
                apply: vec!["java.health_url".into()],
                pending_restart: Vec::new(),
            }
        );
    }
}
