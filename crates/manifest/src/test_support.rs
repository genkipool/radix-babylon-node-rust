//! What the tests of this crate and of the API share.
#![allow(clippy::unwrap_used, reason = "tests")]

use radix_transactions::model::RawNotarizedTransaction;
use serde_json::Value;

use crate::manifest_classes;

/// The last mainnet transaction whose classes the Gateway worked out with rules older than
/// today's. It keeps them: one manifest shape has fewer classes up to here than from 344752 on.
const LAST_BY_OLDER_RULES: u64 = 344_465;

/// How the classes of a Gateway's transaction differ from ours, when they do.
#[must_use]
pub fn difference(network: &str, transaction: &Value) -> Option<String> {
    let raw = hex::decode(transaction["raw_hex"].as_str().unwrap()).unwrap();
    let parsed = RawNotarizedTransaction::from_vec(raw).into_typed().unwrap();
    let ours: Vec<&str> = manifest_classes(&parsed).iter().map(|c| c.name()).collect();
    let theirs = transaction["manifest_classes"].as_array().unwrap();
    let theirs: Vec<&str> = theirs.iter().map(|c| c.as_str().unwrap()).collect();
    let version = transaction["state_version"].as_u64().unwrap();
    let older = network == "mainnet" && version <= LAST_BY_OLDER_RULES && !theirs.is_empty();
    let same = ours == theirs || (older && theirs.iter().all(|class| ours.contains(class)));
    (!same).then(|| format!("{network} {version} {ours:?} {theirs:?}"))
}
