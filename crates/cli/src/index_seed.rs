//! Seeding an empty index from the node's own database, before following starts.

use super::*;

/// Where an empty index is seeded from, and the scratch directory of the node's secondary view.
pub(super) struct Seed {
    pub(super) node_db: String,
    pub(super) secondary: String,
}

/// Seeds an empty index; whether following may start.
pub(super) fn fill(store: &Store, seed: Option<&Seed>, events: &Mutex<Vec<Event>>) -> bool {
    let say = |e: Event| {
        events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(e);
    };
    let Some(seed) = seed else {
        say(Event::NoNodeDb);
        return false;
    };
    say(Event::Seeding {
        node_db: seed.node_db.clone(),
    });
    let started = Instant::now();
    let result = radixd_state_seed::node_db::NodeDb::open_secondary(
        Path::new(&seed.node_db),
        Path::new(&seed.secondary),
    )
    .map_err(|e| e.to_string())
    .and_then(|view| {
        radixd_state_seed::seed(&view, store, SEED_EPOCH_SEARCH).map_err(|e| format!("{e:?}"))
    });
    // The secondary's scratch files are of no use once the seed is over, whichever way.
    let _ = std::fs::remove_dir_all(&seed.secondary);
    match result {
        Ok(report) => {
            say(Event::Seeded {
                version: report.tip,
                seconds: started.elapsed().as_secs(),
            });
            true
        }
        Err(reason) => {
            say(Event::SeedError {
                node_db: seed.node_db.clone(),
                reason,
            });
            false
        }
    }
}
