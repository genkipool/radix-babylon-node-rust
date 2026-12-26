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
use tokio::time::Instant;

use crate::node_said::{IntentStatus, PayloadStatus, Said};

/// The Gateway's defaults (`MempoolOptions`): the wait after the first attempt, doubled after
/// each; how many attempts; and for how long since the transaction came.
pub(crate) const FIRST_WAIT: Duration = Duration::from_secs(10);
const ATTEMPTS: u32 = 5;
const GIVE_UP_AFTER: Duration = Duration::from_secs(5 * 60);

/// How many transactions are remembered, and how many bytes of those still being submitted and,
/// apart, of what the node said of them. Past any, the oldest go first: no longer given to the
/// node again, or forgotten.
const MAX_KNOWN: usize = 10_000;
const MAX_BYTES: usize = 64 * 1024 * 1024;

const SUBMITTING: &str = "Submitting to the network due to being submitted to Gateway";

/// What is known of a submitted transaction, as `/transaction/status` tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tracked {
    pub(crate) hash: Hash,
    pub(crate) end_epoch: u64,
    /// Whether it is still to be given to the node, and why or why not.
    pub(crate) handling: bool,
    pub(crate) handling_reason: &'static str,
    pub(crate) payload_status: PayloadStatus,
    pub(crate) intent_status: IntentStatus,
    /// Why the node refused it first and last.
    pub(crate) first_rejection: Option<String>,
    pub(crate) last_rejection: Option<String>,
    /// What first went wrong when giving it to the node, if anything did.
    pub(crate) submit_error: Option<String>,
}

impl Tracked {
    fn new(hash: Hash, end_epoch: u64) -> Self {
        Self {
            hash,
            end_epoch,
            handling: true,
            handling_reason: SUBMITTING,
            payload_status: PayloadStatus::Unknown,
            intent_status: IntentStatus::Unknown,
            first_rejection: None,
            last_rejection: None,
            submit_error: None,
        }
    }

    fn take_in(&mut self, said: Said) {
        let (payload, intent) = said.statuses();
        if payload.priority() >= self.payload_status.priority() {
            self.payload_status = payload;
        }
        if intent.priority() >= self.intent_status.priority() {
            self.intent_status = intent;
        }
        match said {
            Said::Rejected { why, .. } => {
                self.first_rejection.get_or_insert_with(|| why.clone());
                self.last_rejection = Some(why);
            }
            Said::NotTaken(why) => {
                self.submit_error.get_or_insert(why);
            }
            Said::Accepted | Said::Committed { .. } => {}
        }
    }

    /// The bytes of the texts kept, which the node's answers decide.
    fn texts(&self) -> usize {
        [
            &self.first_rejection,
            &self.last_rejection,
            &self.submit_error,
        ]
        .into_iter()
        .flatten()
        .map(String::len)
        .sum()
    }
}

/// Which transaction, and what it says of itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Submitted {
    pub(crate) hash: Hash,
    pub(crate) intent: Hash,
    pub(crate) end_epoch: u64,
}

#[derive(Debug)]
struct Entry {
    tracked: Tracked,
    intent: Hash,
    /// The transaction, while it is still being submitted.
    payload: Option<Arc<[u8]>>,
    came: Instant,
    attempts: u32,
    /// Whether whoever makes the attempts was told that there are no more.
    ended: bool,
}

impl Entry {
    /// `RetireIfNecessary`: why it is not to be given to the node any more, if it is not.
    fn over(&self, now: Instant, epoch: Option<u64>) -> Option<&'static str> {
        if let Some(why) = self.tracked.payload_status.ends() {
            Some(why)
        } else if epoch.is_some_and(|epoch| epoch >= self.tracked.end_epoch) {
            Some("Concluded due to its end epoch being reached")
        } else if self.attempts >= ATTEMPTS {
            Some("Concluded due to exceeding max submission to node count")
        } else if now > self.came + GIVE_UP_AFTER {
            Some("Concluded due to exceeding max time since submission to the Gateway")
        } else {
            None
        }
    }
}

#[derive(Debug, Default)]
struct Known {
    by_hash: HashMap<Hash, Entry>,
    /// The transactions of each intent, in the order they came.
    by_intent: HashMap<Hash, Vec<Hash>>,
    /// Oldest first.
    order: VecDeque<Hash>,
    /// Of the payloads held.
    bytes: usize,
    /// Of the texts held.
    texts: usize,
}

impl Known {
    fn stop(&mut self, hash: &Hash, why: &'static str) {
        let Some(entry) = self.by_hash.get_mut(hash) else {
            return;
        };
        if let Some(payload) = entry.payload.take() {
            self.bytes -= payload.len();
            entry.tracked.handling = false;
            entry.tracked.handling_reason = why;
        }
    }

    /// Takes anew one that was given up on; whether its attempts are to begin. They are not when
    /// it was dropped for room between two of them: those go on.
    fn take_again(&mut self, hash: &Hash, payload: &[u8], now: Instant) -> bool {
        let Some(entry) = self.by_hash.get_mut(hash) else {
            return false;
        };
        if entry.payload.is_some() || entry.tracked.payload_status.ends().is_some() {
            return false;
        }
        entry.payload = Some(payload.into());
        entry.tracked.handling = true;
        entry.tracked.handling_reason = SUBMITTING;
        entry.came = now;
        entry.attempts = 0;
        self.bytes += payload.len();
        self.order.retain(|other| other != hash);
        self.order.push_back(*hash);
        std::mem::take(&mut entry.ended)
    }

    fn forget(&mut self, hash: &Hash) {
        let Some(entry) = self.by_hash.remove(hash) else {
            return;
        };
        self.bytes -= entry.payload.map_or(0, |p| p.len());
        self.texts -= entry.tracked.texts();
        let of_intent = self.by_intent.entry(entry.intent).or_default();
        of_intent.retain(|other| other != hash);
        if of_intent.is_empty() {
            self.by_intent.remove(&entry.intent);
        }
    }

    /// Forgets the oldest past the limits.
    fn trim(&mut self, (most, most_bytes): (usize, usize)) {
        while (self.order.len() > most || self.texts > most_bytes)
            && let Some(oldest) = self.order.pop_front()
        {
            self.forget(&oldest);
        }
        let mut oldest = 0;
        while self.bytes > most_bytes
            && let Some(hash) = self.order.get(oldest).copied()
        {
            self.stop(
                &hash,
                "Concluded due to too many transactions being submitted",
            );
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

    /// Remembers a transaction; whether its attempts are to begin: it was new, or had been given
    /// up on with its fate still open. The Gateway only calls the latter a duplicate, and never
    /// gives it to the node again.
    pub(crate) fn add(&self, of: Submitted, payload: &[u8], now: Instant) -> bool {
        let mut known = self.known();
        if known.by_hash.contains_key(&of.hash) {
            let begin = known.take_again(&of.hash, payload, now);
            known.trim(self.limits);
            return begin;
        }
        let entry = Entry {
            tracked: Tracked::new(of.hash, of.end_epoch),
            intent: of.intent,
            payload: Some(payload.into()),
            came: now,
            attempts: 0,
            ended: false,
        };
        known.by_hash.insert(of.hash, entry);
        known.by_intent.entry(of.intent).or_default().push(of.hash);
        known.order.push_back(of.hash);
        known.bytes += payload.len();
        known.trim(self.limits);
        true
    }

    /// Why the transaction can never be committed, if the node said so.
    pub(crate) fn never(&self, hash: &Hash) -> Option<String> {
        let known = self.known();
        let tracked = &known.by_hash.get(hash)?.tracked;
        (tracked.payload_status == PayloadStatus::PermanentlyRejected)
            .then(|| tracked.last_rejection.clone().unwrap_or_default())
    }

    /// The transactions of an intent, in the order they came.
    pub(crate) fn of_intent(&self, intent: &Hash) -> Vec<Tracked> {
        let known = self.known();
        let hashes = known.by_intent.get(intent).into_iter().flatten();
        hashes
            .filter_map(|hash| Some(known.by_hash.get(hash)?.tracked.clone()))
            .collect()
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
        let over = entry.over(now, epoch);
        entry.ended = over.is_some() || entry.payload.is_none();
        if let Some(why) = over {
            known.stop(hash, why);
            return None;
        }
        entry.attempts += 1;
        entry.payload.clone()
    }

    /// Takes in what the node said to the attempt made at `asked`, in the ledger's `epoch` when
    /// known; when to make the next one.
    pub(crate) fn said(
        &self,
        hash: &Hash,
        said: Said,
        asked: Instant,
        epoch: Option<u64>,
    ) -> Option<Instant> {
        let mut known = self.known();
        let entry = known.by_hash.get_mut(hash)?;
        let texts = entry.tracked.texts();
        entry.tracked.take_in(said);
        let (more, over) = (entry.tracked.texts(), entry.over(asked, epoch));
        let wait = FIRST_WAIT * 2u32.pow(entry.attempts.saturating_sub(1));
        known.texts = known.texts - texts + more;
        if let Some(why) = over {
            known.stop(hash, why);
        }
        known.trim(self.limits);
        let entry = known.by_hash.get_mut(hash)?;
        entry.ended = entry.payload.is_none();
        (!entry.ended).then(|| asked + wait)
    }
}

#[cfg(test)]
#[path = "submissions_tests.rs"]
mod tests;
