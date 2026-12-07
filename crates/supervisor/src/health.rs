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

/// Reads a `/system/health` body. A body that does not parse counts as [`Health::Unknown`]: the
/// node answered, so it is not hung.
#[must_use]
pub fn parse_health(body: &str) -> Health {
    match serde_json::from_str::<Response>(body).map(|r| r.status) {
        Ok(s) if s == "UP" => Health::Up,
        Ok(s) if s == "SYNCING" => Health::Syncing,
        Ok(s) if s == "OUT_OF_SYNC" => Health::OutOfSync,
        Ok(s) if s == "BOOTING_PRE_GENESIS" => Health::BootingPreGenesis,
        _ => Health::Unknown,
    }
}
