//! What `radixd run` says about its index, in the operator's language.

use super::*;

/// What `event` means, in the catalog's language.
pub(super) fn describe(event: Event, catalog: &Catalog) -> String {
    match event {
        Event::SyncError(failure) => failure.describe(catalog),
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
        Event::ClearedOtherFormat => catalog.text("run-index-cleared-other-format", &[]),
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
    let node = radix_babylon_node_rust::read_properties(node_config);
    let settings = Settings {
        network: config.network,
        dir: config.index_dir().to_owned(),
        api_bind: config.index_api_bind().to_owned(),
        api_hosts: config.index_api_hosts().to_vec(),
        api_read_threads: usize::from(config.index_api_read_threads()),
        core_api: node.core_api(),
        system_api: node.system_api(),
        start: config.index_start(),
        node_db: node.state_manager_dir(),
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

/// How many distinct sync errors [`Told`] remembers; past that, the one told longest ago is
/// forgotten (and told again at once if it comes back).
const TOLD_KEPT: usize = 8;

/// The sync errors told, and when: an error is told at once, and the same one again only after
/// [`RETELL`], also when errors alternate (two that alternate were told on every retry,
/// every 5 s, while only the last one was remembered).
#[derive(Default)]
pub(super) struct Told(Vec<(Failure, Instant)>);

impl Told {
    /// Whether `error`, met at `now`, is to be told; if so, it is remembered as told.
    pub(super) fn due(&mut self, error: &Failure, now: Instant) -> bool {
        let seen = self.0.iter().position(|(known, _)| known == error);
        if let Some(i) = seen
            && now.saturating_duration_since(self.0[i].1) < RETELL
        {
            return false;
        }
        match seen {
            Some(i) => self.0[i].1 = now,
            None => {
                if self.0.len() == TOLD_KEPT
                    && let Some(oldest) = (0..self.0.len()).min_by_key(|&i| self.0[i].1)
                {
                    self.0.swap_remove(oldest);
                }
                self.0.push((error.clone(), now));
            }
        }
        true
    }
}

#[cfg(test)]
fn no_answer(text: &str) -> Failure {
    Failure::NoAnswer(text.to_owned())
}

#[test]
fn the_same_error_is_told_once_an_hour_and_a_new_one_at_once() {
    let t0 = Instant::now();
    let mut told = Told::default();
    assert!(told.due(&no_answer("hex"), t0));
    assert!(!told.due(&no_answer("hex"), t0 + RETRY));
    assert!(!told.due(&no_answer("hex"), t0 + RETELL - RETRY));
    assert!(told.due(&no_answer("hex"), t0 + RETELL));
    assert!(!told.due(&no_answer("hex"), t0 + RETELL + RETRY));
    // Another error is told at once; the first one, told less than an hour ago, is not.
    assert!(told.due(&no_answer("gap"), t0 + RETELL + RETRY));
    assert!(!told.due(&no_answer("hex"), t0 + RETELL + RETRY + RETRY));
}

#[test]
fn two_errors_that_alternate_are_each_told_once_an_hour() {
    let t0 = Instant::now();
    let mut told = Told::default();
    let mut times = 0;
    for i in 0..(RETELL.as_secs() / RETRY.as_secs()) {
        let now = t0 + RETRY * u32::try_from(i).unwrap_or(u32::MAX);
        let error = no_answer(if i % 2 == 0 { "hex" } else { "gap" });
        times += usize::from(told.due(&error, now));
    }
    assert_eq!(times, 2);
    assert!(told.due(&no_answer("hex"), t0 + RETELL));
    assert!(told.due(&no_answer("gap"), t0 + RETELL + RETRY));
}

#[test]
fn past_the_kept_errors_the_one_told_longest_ago_is_forgotten() {
    let t0 = Instant::now();
    let mut told = Told::default();
    let names: Vec<Failure> = (0..=TOLD_KEPT)
        .map(|i| no_answer(&format!("e{i}")))
        .collect();
    for (i, name) in names.iter().enumerate() {
        assert!(told.due(name, t0 + RETRY * u32::try_from(i).unwrap_or(u32::MAX)));
    }
    assert_eq!(told.0.len(), TOLD_KEPT);
    let later = t0 + RETRY * 20;
    // e0 was dropped for the last one, so it is told again; the others are still quiet.
    assert!(told.due(&names[0], later));
    assert!(!told.due(&names[TOLD_KEPT], later));
    assert!(!told.due(&names[2], later));
}

/// Every event reads in each language with its values in place: no message missing, no
/// variable left unfilled, and a seed's seconds rounded up to whole minutes.
#[test]
fn every_event_is_told_in_each_language() {
    for lang in radixd_i18n::Lang::ALL {
        let catalog = Catalog::new(lang).unwrap();
        let told = |event: Event, ids: &[&str]| {
            let text = describe(event, &catalog);
            assert!(!text.starts_with("run-index-"), "{lang:?}: {text}");
            assert!(
                !text.contains("{$") && !text.contains("{ $"),
                "{lang:?}: {text}"
            );
            for id in ids {
                assert!(text.contains(id), "{lang:?}: {id} not in {text}");
            }
        };
        told(
            Event::SyncError(Failure::NoAnswer("refused".into())),
            &["refused"],
        );
        told(
            Event::Seeding {
                node_db: "/db/x".into(),
            },
            &["/db/x"],
        );
        told(
            Event::Seeded {
                version: 575_632_398,
                seconds: 61,
            },
            &["575632398", "2 min"],
        );
        told(
            Event::Seeded {
                version: 7,
                seconds: 120,
            },
            &["7", "2 min"],
        );
        told(
            Event::SeedError {
                node_db: "/db/y".into(),
                reason: "locked".into(),
            },
            &["/db/y", "locked"],
        );
        told(Event::NoNodeDb, &["db.location"]);
        told(Event::ClearedLeftovers, &[]);
        told(Event::ClearedOtherFormat, &[]);
        told(Event::ClearError("busy".into()), &["busy"]);
        told(Event::ReopenError("gone".into()), &["gone"]);
    }
}
