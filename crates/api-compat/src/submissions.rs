//! The transactions this API was asked to submit: which are known already, and when each is
//! given to the node again until it is committed or cannot be, as the Gateway's
//! `PendingTransaction` decides it. No I/O and no clock here: the caller gives the time.
//!
//! They are kept in memory. After a restart none is given to the node again; the node keeps
//! what it had taken.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use radix_common::crypto::Hash;
use serde_json::Value;
use tokio::time::Instant;

/// The Gateway's defaults (`MempoolOptions`): the wait after the first attempt, doubled after
/// each; how many attempts; and for how long since the transaction came.
const FIRST_WAIT: Duration = Duration::from_secs(10);
const ATTEMPTS: u32 = 5;
const GIVE_UP_AFTER: Duration = Duration::from_secs(5 * 60);

/// How many transactions are remembered, and how many bytes of those still being submitted.
/// Past either, the oldest go first: their transactions are no longer given to the node again.
const MAX_KNOWN: usize = 10_000;
const MAX_BYTES: usize = 64 * 1024 * 1024;

/// What the node said of a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Said {
    /// It can never be committed, and why.
    Never(String),
    /// Its intent is committed, in this transaction or another.
    Committed,
    /// Taken, refused for now, or no answer: worth another attempt.
    AskAgain,
}

impl Said {
    /// The answer of the Core API's `/core/transaction/submit`, `None` when there was none.
    pub(crate) fn of(answer: Option<&(u16, Vec<u8>)>) -> Self {
        let Some((400..=499, body)) = answer else {
            return Self::AskAgain;
        };
        let body: Value = serde_json::from_slice(body).unwrap_or_default();
        let details = &body["details"];
        match details["type"].as_str() {
            Some("IntentAlreadyCommitted") => Self::Committed,
            Some("Rejected") if details["is_payload_rejection_permanent"] == true => {
                let why = details["error_message"].as_str().unwrap_or_default();
                Self::Never(why.to_owned())
            }
            _ => Self::AskAgain,
        }
    }
}

#[derive(Debug)]
struct Entry {
    /// The transaction, while it is still being submitted.
    payload: Option<Arc<[u8]>>,
    end_epoch: u64,
    came: Instant,
    attempts: u32,
    /// Why it can never be committed, once the node said so.
    never: Option<String>,
}

#[derive(Debug, Default)]
struct Known {
    by_hash: HashMap<Hash, Entry>,
    /// Oldest first.
    order: VecDeque<Hash>,
    /// Of the payloads held.
    bytes: usize,
}

impl Known {
    fn stop(&mut self, hash: &Hash) {
        let payload = self.by_hash.get_mut(hash).and_then(|e| e.payload.take());
        self.bytes -= payload.map_or(0, |p| p.len());
    }

    /// Forgets the oldest past the limits.
    fn trim(&mut self, (most, most_bytes): (usize, usize)) {
        while self.order.len() > most {
            if let Some(oldest) = self.order.pop_front() {
                self.stop(&oldest);
                self.by_hash.remove(&oldest);
            }
        }
        let mut oldest = 0;
        while self.bytes > most_bytes
            && let Some(hash) = self.order.get(oldest).copied()
        {
            self.stop(&hash);
            oldest += 1;
        }
    }
}

/// The transactions submitted through this API.
#[derive(Debug)]
pub(crate) struct Submissions {
    known: Mutex<Known>,
    limits: (usize, usize),
}

impl Default for Submissions {
    fn default() -> Self {
        Self::with_limits(MAX_KNOWN, MAX_BYTES)
    }
}

impl Submissions {
    fn with_limits(most: usize, most_bytes: usize) -> Self {
        Self {
            known: Mutex::default(),
            limits: (most, most_bytes),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers a transaction; whether it was new.
    pub(crate) fn add(&self, hash: Hash, payload: &[u8], end_epoch: u64, now: Instant) -> bool {
        let mut known = self.known();
        if known.by_hash.contains_key(&hash) {
            return false;
        }
        let entry = Entry {
            payload: Some(payload.into()),
            end_epoch,
            came: now,
            attempts: 0,
            never: None,
        };
        known.by_hash.insert(hash, entry);
        known.order.push_back(hash);
        known.bytes += payload.len();
        known.trim(self.limits);
        true
    }

    /// Why the transaction can never be committed, if the node said so.
    pub(crate) fn never(&self, hash: &Hash) -> Option<String> {
        self.known().by_hash.get(hash)?.never.clone()
    }

    /// The transaction to give to the node now, counted as an attempt; `None` when it is not to
    /// be given to it any more. `epoch` is the ledger's, when known.
    pub(crate) fn attempt(
        &self,
        hash: &Hash,
        now: Instant,
        epoch: Option<u64>,
    ) -> Option<Arc<[u8]>> {
        let mut known = self.known();
        let entry = known.by_hash.get_mut(hash)?;
        let expired = epoch.is_some_and(|epoch| epoch >= entry.end_epoch);
        if expired || entry.attempts >= ATTEMPTS || now > entry.came + GIVE_UP_AFTER {
            known.stop(hash);
            return None;
        }
        entry.attempts += 1;
        entry.payload.clone()
    }

    /// Takes in what the node said to the attempt made at `asked`; when to make the next one.
    pub(crate) fn said(&self, hash: &Hash, said: Said, asked: Instant) -> Option<Instant> {
        let mut known = self.known();
        let entry = known.by_hash.get_mut(hash)?;
        let last = entry.attempts >= ATTEMPTS;
        let wait = FIRST_WAIT * 2u32.pow(entry.attempts.saturating_sub(1));
        match said {
            Said::AskAgain if !last => return entry.payload.is_some().then(|| asked + wait),
            Said::Never(why) => entry.never = Some(why),
            Said::AskAgain | Said::Committed => {}
        }
        known.stop(hash);
        None
    }
}

#[cfg(test)]
#[path = "submissions_tests.rs"]
mod tests;
