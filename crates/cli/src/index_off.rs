//! `radixd run`'s index in a binary built without it (no `index` feature, the validator's
//! build): there is never a running index, and asking for one is said, not refused, so the node
//! still runs (doctor warns, never blocks).

use radixd_i18n::Catalog;

/// No index runs in this build: the type has no values.
pub(crate) enum IndexService {}

impl IndexService {
    /// Never called: there is no value to call it on.
    pub(crate) fn report(&self, _catalog: &Catalog) {
        match *self {}
    }
}

/// Says that `[index] enabled` cannot be honoured by this build; never starts anything.
pub(crate) fn start_reported(
    config: &radixd_config::Config,
    _node_config: &str,
    catalog: &Catalog,
) -> Option<IndexService> {
    if config.index_enabled() {
        eprintln!("radixd: {}", catalog.text("run-index-not-built", &[]));
    }
    None
}
