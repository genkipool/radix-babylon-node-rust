//! The Java node's System API `/system/health` answer.

use serde::Deserialize;

/// The node's health as its System API reports it (`HealthResponse.status`, v1.4.0.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Before genesis.
    BootingPreGenesis,
    /// Catching up with the network.
    Syncing,
    /// Up to date and consensus progresses.
    Up,
    /// Behind the network.
    OutOfSync,
    /// Answered, but with something this build does not know.
    Unknown,
    /// Did not answer.
    Unreachable,
}

#[derive(Deserialize)]
struct Response {
    status: String,
}

/// The `status` a `/system/health` body gives, as written; `None` when it gives none.
#[must_use]
pub fn health_status(body: &str) -> Option<String> {
    serde_json::from_str::<Response>(body)
        .ok()
        .map(|r| r.status)
}

/// Reads a `/system/health` body. A body that does not parse counts as [`Health::Unknown`]: the
/// node answered, so it is not hung.
#[must_use]
pub fn parse_health(body: &str) -> Health {
    match health_status(body).as_deref() {
        Some("UP") => Health::Up,
        Some("SYNCING") => Health::Syncing,
        Some("OUT_OF_SYNC") => Health::OutOfSync,
        Some("BOOTING_PRE_GENESIS") => Health::BootingPreGenesis,
        _ => Health::Unknown,
    }
}
