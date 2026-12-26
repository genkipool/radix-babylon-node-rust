//! Combinations the operator may choose but should hear about (`doctor` warns, never blocks).

use crate::model::{Config, NodeType, ServeMode};

/// One warning. The reader translates the code (the catalogs hold the words).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Warning {
    /// A validator keeps indices: more disk and memory on the machine that must not miss proposals.
    ValidatorIndex,
    /// A validator serves reads to others.
    ValidatorServesPublic,
    /// A validator turns on `public_http`.
    ValidatorPublicHttp,
    /// A validator keeps and exports full history.
    ValidatorArchive,
    /// A validator runs a relay.
    ValidatorRelay,
    /// A validator takes snapshots.
    ValidatorSnapshots,
    /// Serving others without indices: only preview, light protocol, subscriptions and sync.
    ServeWithoutIndex,
    /// `public_http` on without indices: the Gateway-compatible routes would have nothing to read.
    HttpWithoutIndex,
    /// `public_http` in clear on an address others reach, with no reverse proxy named.
    HttpInClear,
    /// Upload destinations are set but the Archive option is off, so nothing is uploaded.
    DestinationsUnused,
    /// The Archive option is on with no destination: history stays on this machine only.
    ArchiveWithoutDestination,
}

impl Warning {
    /// Every warning, in order.
    pub const ALL: [Self; 11] = [
        Self::ValidatorIndex,
        Self::ValidatorServesPublic,
        Self::ValidatorPublicHttp,
        Self::ValidatorArchive,
        Self::ValidatorRelay,
        Self::ValidatorSnapshots,
        Self::ServeWithoutIndex,
        Self::HttpWithoutIndex,
        Self::HttpInClear,
        Self::DestinationsUnused,
        Self::ArchiveWithoutDestination,
    ];

    /// The stable code: the catalog key and what `--json` prints.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ValidatorIndex => "validator-index",
            Self::ValidatorServesPublic => "validator-serves-public",
            Self::ValidatorPublicHttp => "validator-public-http",
            Self::ValidatorArchive => "validator-archive",
            Self::ValidatorRelay => "validator-relay",
            Self::ValidatorSnapshots => "validator-snapshots",
            Self::ServeWithoutIndex => "serve-without-index",
            Self::HttpWithoutIndex => "http-without-index",
            Self::HttpInClear => "http-in-clear",
            Self::DestinationsUnused => "destinations-unused",
            Self::ArchiveWithoutDestination => "archive-without-destination",
        }
    }
}

/// Every warning that applies, sorted and without repeats.
pub(crate) fn collect(config: &Config) -> Vec<Warning> {
    let mut out = Vec::new();
    if config.node_type == NodeType::Validator {
        validator_warnings(config, &mut out);
    }
    if !config.index_enabled() {
        if config.serve_mode() == ServeMode::Public {
            out.push(Warning::ServeWithoutIndex);
        }
        if config.public_http {
            out.push(Warning::HttpWithoutIndex);
        }
    }
    if config.public_http
        && config.index_enabled()
        && config.public_certificate().is_none()
        && config.trusted_proxies().is_empty()
        && !crate::is_loopback_bind(config.public_bind())
    {
        out.push(Warning::HttpInClear);
    }
    if !config.archive.enabled && !config.archive.destinations.is_empty() {
        out.push(Warning::DestinationsUnused);
    }
    if config.archive.enabled && config.archive.destinations.is_empty() {
        out.push(Warning::ArchiveWithoutDestination);
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn validator_warnings(config: &Config, out: &mut Vec<Warning>) {
    let checks = [
        (config.index_enabled(), Warning::ValidatorIndex),
        (
            config.serve_mode() == ServeMode::Public,
            Warning::ValidatorServesPublic,
        ),
        (config.public_http, Warning::ValidatorPublicHttp),
        (config.archive.enabled, Warning::ValidatorArchive),
        (config.iroh.relay.enabled, Warning::ValidatorRelay),
        (config.snapshots_enabled(), Warning::ValidatorSnapshots),
    ];
    out.extend(checks.into_iter().filter(|(on, _)| *on).map(|(_, w)| w));
}
