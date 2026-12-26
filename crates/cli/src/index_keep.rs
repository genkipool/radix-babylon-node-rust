//! `radixd run`'s index as its loop keeps it: started with the node and, when it does not start,
//! tried again by itself. What stops it may pass (another process holds its folder or its
//! address, a disk that comes later, a `.config` that does not read).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use radixd_config::Config;
use radixd_i18n::{Arg, Catalog};

use crate::index_service::{IndexService, start_reported};
use crate::pauses::Pauses;

/// The first pause after an index or a public address that did not start, and the longest: each try is told.
pub(crate) const PAUSES: (Duration, Duration) = if cfg!(test) {
    (Duration::from_millis(100), Duration::from_millis(200))
} else {
    (Duration::from_secs(60), Duration::from_secs(3600))
};

/// Why the index did not start, for the log: the message and its arguments, but the pause until
/// the next try.
pub(crate) type Refused = (&'static str, Vec<(&'static str, String)>);

/// The index, running or to be tried again.
pub(crate) struct Index {
    config: Config,
    node_config: Option<PathBuf>,
    state: State,
}

enum State {
    Running(IndexService),
    Off,
    /// To be tried at the instant; the pauses from then on.
    Waiting(Instant, Pauses),
}

impl Index {
    /// Starts it as `config` says, against the node whose `.config` is at `node_config`.
    pub(crate) fn start(config: &Config, node_config: Option<PathBuf>, catalog: &Catalog) -> Self {
        let mut index = Self {
            config: config.clone(),
            node_config,
            state: State::Off,
        };
        index.state = index.attempt(Pauses::new(PAUSES), catalog);
        index
    }

    /// One try, told; the next of `pauses` until another if it fails.
    fn attempt(&self, mut pauses: Pauses, catalog: &Catalog) -> State {
        if !self.config.index_enabled() {
            return State::Off;
        }
        let started =
            (self.read_node_config()).and_then(|node| start_reported(&self.config, &node, catalog));
        let (id, why) = match started {
            Ok(service) => return service.map_or(State::Off, State::Running),
            Err(refused) => refused,
        };
        let pause = pauses.take();
        let minutes = pause.as_secs().div_ceil(60).to_string();
        let mut args: Vec<_> = (why.iter())
            .map(|(name, value)| (*name, Arg::Text(value)))
            .collect();
        args.push(("minutes", Arg::Text(&minutes)));
        radix_babylon_node_rust::service_log::say(catalog, id, &args);
        State::Waiting(Instant::now() + pause, pauses)
    }

    /// The node's `.config`: read at each try, it may have been put right.
    fn read_node_config(&self) -> Result<String, Refused> {
        let Some(path) = &self.node_config else {
            return Ok(String::new());
        };
        std::fs::read_to_string(path).map_err(|e| {
            let why = vec![
                ("path", path.display().to_string()),
                ("reason", e.to_string()),
            ];
            ("run-no-index-node-config", why)
        })
    }

    /// Says what happened to it, or tries to start it again when it is time.
    pub(crate) fn tick(&mut self, catalog: &Catalog) {
        match &self.state {
            State::Running(service) => service.report(catalog),
            State::Waiting(at, pauses) if Instant::now() >= *at => {
                self.state = self.attempt(*pauses, catalog);
            }
            State::Off | State::Waiting(..) => {}
        }
    }

    /// Stops it.
    pub(crate) fn stop(self) {
        if let State::Running(service) = self.state {
            service.stop();
        }
    }
}

#[cfg(test)]
#[cfg(feature = "index")]
#[path = "index_keep_tests.rs"]
mod tests;
