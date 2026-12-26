//! `radixd run`'s index in a binary built without it (no `index` feature, the validator's
//! build): there is never a running index, and asking for one is said, not refused, so the node
//! still runs (doctor warns, never blocks).

use std::ffi::OsString;
use std::process::ExitCode;

use radixd_i18n::Catalog;

use crate::index_keep::Refused;

/// Never a seed child: this build has no index to seed.
pub(crate) fn seed_child(_argv: impl IntoIterator<Item = OsString>) -> Option<ExitCode> {
    None
}

/// No index runs in this build: the type has no values.
pub(crate) enum IndexService {}

impl IndexService {
    /// Never called: there is no value to call it on.
    pub(crate) fn report(&self, _catalog: &Catalog) {
        match *self {}
    }

    /// Never called either.
    pub(crate) fn stop(self) {
        match self {}
    }
}

/// `None` in this build. Says that `[index] enabled` cannot be honoured by this build; never starts anything.
pub(crate) fn start_reported(
    config: &radixd_config::Config,
    _node_config: &str,
    catalog: &Catalog,
) -> Result<Option<IndexService>, Refused> {
    if config.index_enabled() {
        radix_babylon_node_rust::service_log::say(catalog, "run-index-not-built", &[]);
    }
    Ok(None)
}
