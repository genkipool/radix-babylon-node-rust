//! What happens to the index of `radixd run`, for its loop to tell, and how much each matters.

use radix_babylon_node_rust::service_log::Level;

use super::*;

/// What happened since the caller last asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    /// The follower stopped on an error and will start again after [`RETRY`].
    SyncError(Failure),
    /// The index is empty and the node has nothing to seed it from yet; it is looked at again.
    Waiting { node_db: String },
    /// The index is empty and the node, at this address, serves no ledger to fill it and follow:
    /// it is not filled, and the node is asked again.
    NotFed { node: String },
    /// The index is empty and is being seeded from the node's database.
    Seeding { node_db: String },
    /// The seed goes on after this many minutes, with this many MiB written so far.
    StillSeeding { minutes: u64, mib: u64 },
    /// The index is behind the node, at this version, and advances this many a second.
    CatchingUp { version: u64, rate: u64 },
    /// The index has everything the node has, at this version, and has kept up for a while:
    /// the first time, or again after a [`Event::SyncError`].
    InStep { version: u64 },
    /// The seed is in, at this version, after this many seconds; following starts.
    Seeded { version: u64, seconds: u64 },
    /// The seed failed; it is tried again after the pause `again`, once whatever it wrote is
    /// deleted.
    SeedError {
        node_db: String,
        reason: seed::Reason,
        again: Duration,
    },
    /// The index held rows but no cursor (a seed cut short): they were deleted before
    /// seeding or following, so nothing from that earlier tip stays.
    ClearedLeftovers,
    /// The node has pruned `version`, the next the index in `dir` needs: it is emptied and
    /// filled again.
    Refilling { version: u64, dir: String },
    /// The index was of another `radixd`'s format: deleted, to be filled again.
    ClearedOtherFormat,
    /// Those rows could not be deleted; that is tried again after the pause `again`.
    ClearError { reason: String, again: Duration },
    /// The index is empty, a seed was asked for and the node's `.config` names no database.
    NoNodeDb,
    /// The index, let go of for the seed, does not open; tried again after the pause `again`.
    ReopenError { reason: String, again: Duration },
    /// The API's threads could not be started: nobody is answered (the system's words).
    ApiStopped(String),
    /// The API answers other machines at `address`; each client's thread time a second, if it
    /// has a limit.
    PublicOpen {
        address: SocketAddr,
        https: bool,
        work: Option<Duration>,
    },
    /// The public address could not be taken; tried again after the pause `again`.
    NoPublic {
        bind: String,
        reason: String,
        again: Duration,
    },
    /// The public address uses a new certificate from now on.
    NewCertificate,
    /// The certificate's files cannot be used; `kept` if an earlier one still answers.
    CertificateError { error: TlsError, kept: bool },
    /// The files of the certificate in use can be used again.
    CertificateRestored,
    /// The dates of the certificate in use: it is ending, over, or not good yet.
    CertificateDates(Standing),
}

impl Event {
    /// The severity its line carries in the log.
    pub(super) fn level(&self) -> Level {
        match self {
            Self::SyncError(Failure::Pruned { .. } | Failure::Overtaken { .. })
            | Self::SeedError { .. }
            | Self::ClearError { .. }
            | Self::NoNodeDb
            | Self::NotFed { .. }
            | Self::ReopenError { .. }
            | Self::ApiStopped(_)
            | Self::NoPublic { .. }
            | Self::CertificateError { kept: false, .. }
            | Self::CertificateDates(Standing::Early | Standing::Over) => Level::Error,
            Self::SyncError(_)
            | Self::ClearedLeftovers
            | Self::ClearedOtherFormat
            | Self::Refilling { .. }
            | Self::PublicOpen { work: None, .. }
            | Self::CertificateError { kept: true, .. }
            | Self::CertificateDates(Standing::Ending(_)) => Level::Warning,
            Self::Waiting { .. }
            | Self::Seeding { .. }
            | Self::StillSeeding { .. }
            | Self::Seeded { .. }
            | Self::CatchingUp { .. }
            | Self::InStep { .. }
            | Self::PublicOpen { .. }
            | Self::NewCertificate
            | Self::CertificateRestored
            | Self::CertificateDates(Standing::Good(_)) => Level::Info,
        }
    }
}
