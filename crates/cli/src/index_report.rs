//! What `radixd run` says about its index, in the operator's language.

use super::*;

/// What `event` means, in the catalog's language.
pub(super) fn describe(event: Event, catalog: &Catalog) -> String {
    match event {
        Event::SyncError(reason) => {
            catalog.text("run-index-sync-error", &[("reason", Arg::Text(&reason))])
        }
        Event::Seeding { node_db } => {
            catalog.text("run-index-seeding", &[("node", Arg::Text(&node_db))])
        }
        Event::Seeded { version, seconds } => catalog.text(
            "run-index-seeded",
            &[
                ("version", Arg::Text(&version.to_string())),
                ("minutes", Arg::Text(&seconds.div_ceil(60).to_string())),
            ],
        ),
        Event::SeedError { node_db, reason } => catalog.text(
            "run-index-seed-error",
            &[
                ("node", Arg::Text(&node_db)),
                ("reason", Arg::Text(&reason)),
            ],
        ),
        Event::NoNodeDb => catalog.text("run-index-no-node-db", &[]),
        Event::ClearedLeftovers => catalog.text("run-index-cleared-leftovers", &[]),
        Event::ClearError(reason) => {
            catalog.text("run-index-clear-error", &[("reason", Arg::Text(&reason))])
        }
        Event::ReopenError(reason) => {
            catalog.text("run-index-reopen-error", &[("reason", Arg::Text(&reason))])
        }
    }
}

/// Starts the index and its API when `[index] enabled`; on failure says why and the node runs
/// without them.
pub(crate) fn start_reported(
    config: &radixd_config::Config,
    node_config: &str,
    catalog: &Catalog,
) -> Option<IndexService> {
    if !config.index_enabled() {
        return None;
    }
    let (core_api, system_api) = radix_babylon_node_rust::node_api_urls(node_config);
    let settings = Settings {
        network: config.network,
        dir: config.index_dir().to_owned(),
        api_bind: config.index_api_bind().to_owned(),
        api_hosts: config.index_api_hosts().to_vec(),
        core_api,
        system_api,
        start: config.index_start(),
        node_db: radix_babylon_node_rust::node_db_dir(node_config),
        seeder: Seeder::this_binary(),
    };
    let dir = Arg::Text(&settings.dir);
    match start(&settings) {
        Ok(index) => {
            let bind = index.api_addr().to_string();
            let version = index
                .indexed_version()
                .map_or_else(|| "0".to_owned(), |v| v.to_string());
            let args = [
                ("dir", dir),
                ("bind", Arg::Text(&bind)),
                ("version", Arg::Text(&version)),
                ("core", Arg::Text(&settings.core_api)),
            ];
            eprintln!("radixd: {}", catalog.text("run-index", &args));
            Some(index)
        }
        Err(e) => {
            let (id, reason) = match e {
                StartError::Store(r) => ("run-no-index-store", r),
                StartError::Listen(r) => ("run-no-index-api", r.to_string()),
            };
            let args = [
                ("dir", dir),
                ("bind", Arg::Text(&settings.api_bind)),
                ("reason", Arg::Text(&reason)),
            ];
            eprintln!("radixd: {}", catalog.text(id, &args));
            None
        }
    }
}

/// How often the same sync error is told again while it lasts. The follower retries every
/// [`RETRY`]; a node that keeps refusing filled the log with 720 identical lines an hour
/// (`radixd run` on mainnet against a node build of radixd F1, 2026-12-17).
pub(super) const RETELL: Duration = Duration::from_secs(3600);

/// The last sync error told, and when: a new error is told at once, the same one again only
/// after [`RETELL`].
#[derive(Default)]
pub(super) struct Told(Option<(String, Instant)>);

impl Told {
    /// Whether `error`, met at `now`, is to be told; if so, it is remembered as told.
    pub(super) fn due(&mut self, error: &str, now: Instant) -> bool {
        let due = self
            .0
            .as_ref()
            .is_none_or(|(last, at)| last != error || now.saturating_duration_since(*at) >= RETELL);
        if due {
            self.0 = Some((error.to_owned(), now));
        }
        due
    }
}

#[test]
fn the_same_error_is_told_once_an_hour_and_a_new_one_at_once() {
    let t0 = Instant::now();
    let mut told = Told::default();
    assert!(told.due("hex", t0));
    assert!(!told.due("hex", t0 + RETRY));
    assert!(!told.due("hex", t0 + RETELL - RETRY));
    assert!(told.due("hex", t0 + RETELL));
    assert!(!told.due("hex", t0 + RETELL + RETRY));
    // Another error is told at once, and the first one again after it.
    assert!(told.due("gap", t0 + RETELL + RETRY));
    assert!(told.due("hex", t0 + RETELL + RETRY + RETRY));
}
