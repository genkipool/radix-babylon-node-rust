//! The newest transactions, kept as the node wrote them and as they were told: most pages asked
//! for are of the ledger's end, the same to everyone, and what is committed never changes. Past
//! what may be kept the oldest version goes first, so whoever reads old pages does not empty it.
//!
//! The starts of rounds are kept apart from all others: there is one a second, and one of nearly a
//! megabyte every five minutes, while the newest page of the users' may go back for hours. In one
//! room, whoever reads the starts of rounds would leave none of the users' in it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use radixd_ledger_types::RoundInfo;
use serde::{Serialize, Serializer};
use serde_json::Value;
use serde_json::value::RawValue;

use crate::tx_details::{NodeForm, OptIns};

/// Bytes kept of what the node gave: of the starts of rounds, and as many of all others.
const MOST_GIVEN: usize = 16 << 20;

/// Bytes kept of what was told of them, for each of the two as well.
const MOST_TOLD: usize = 8 << 20;

/// What a transaction takes besides its text, more or less.
const BESIDES: usize = 1 << 10;

/// One of the node's transactions, as it wrote it.
#[derive(Debug)]
pub(super) struct Transaction {
    pub(super) text: Box<RawValue>,
    /// Its kind, and the round if it starts one: all that `NodeRounds::of` looks at.
    pub(super) kind: Value,
    /// Its round, once the node told it: that takes a question or two more.
    pub(super) round: OnceLock<RoundInfo>,
}

impl Transaction {
    fn starts_round(&self) -> bool {
        self.kind["ledger_transaction"]["type"] == "RoundUpdate"
    }
}

/// A transaction as an answer tells it. The one text is of every page that has it.
#[derive(Debug, Clone)]
pub(super) struct Item(Arc<RawValue>);

impl Item {
    pub(super) fn new(text: Box<RawValue>) -> Self {
        Self(text.into())
    }

    pub(super) fn text(&self) -> &str {
        self.0.get()
    }
}

impl Serialize for Item {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

trait Text {
    fn text(&self) -> &str;

    fn size(&self) -> usize {
        self.text().len().saturating_add(BESIDES)
    }
}

impl Text for Arc<Transaction> {
    fn text(&self) -> &str {
        self.text.get()
    }
}

impl Text for Item {
    fn text(&self) -> &str {
        self.text()
    }
}

/// The newest `T`s, by version and by what was asked of them, up to `most` bytes.
#[derive(Debug)]
struct Newest<F, T> {
    by_version: BTreeMap<(u64, F), T>,
    size: usize,
    most: usize,
}

impl<F: Copy + Ord, T: Text + Clone> Newest<F, T> {
    const fn up_to(most: usize) -> Self {
        Self {
            by_version: BTreeMap::new(),
            size: 0,
            most,
        }
    }

    fn keep(&mut self, version: u64, form: F, one: &T) {
        let before = self.by_version.insert((version, form), one.clone());
        let freed = before.map_or(0, |before| before.size());
        self.size = (self.size + one.size()).saturating_sub(freed);
        while self.size > self.most
            && let Some((_, oldest)) = self.by_version.pop_first()
        {
            self.size = self.size.saturating_sub(oldest.size());
        }
    }
}

/// The newest `T`s of the starts of rounds, and of all other transactions.
#[derive(Debug)]
struct Apart<F, T> {
    rounds: Newest<F, T>,
    others: Newest<F, T>,
}

impl<F: Copy + Ord, T: Text + Clone> Apart<F, T> {
    const fn up_to(most: usize) -> Mutex<Self> {
        Mutex::new(Self {
            rounds: Newest::up_to(most),
            others: Newest::up_to(most),
        })
    }

    fn keep(&mut self, version: u64, form: F, of: &Transaction, one: &T) {
        let kept = if of.starts_round() {
            &mut self.rounds
        } else {
            &mut self.others
        };
        kept.keep(version, form, one);
    }

    fn get(&self, version: u64, form: F) -> Option<T> {
        let at = (version, form);
        let of_others = self.others.by_version.get(&at);
        of_others
            .or_else(|| self.rounds.by_version.get(&at))
            .cloned()
    }
}

/// The transactions kept, by version: what the node gave, by what it was asked to say of them, and
/// what was told, by what was asked for.
#[derive(Debug)]
pub(super) struct KeptTransactions {
    given: Mutex<Apart<NodeForm, Arc<Transaction>>>,
    told: Mutex<Apart<OptIns, Item>>,
}

impl Default for KeptTransactions {
    fn default() -> Self {
        Self {
            given: Apart::up_to(MOST_GIVEN),
            told: Apart::up_to(MOST_TOLD),
        }
    }
}

fn locked<T>(kept: &Mutex<T>) -> MutexGuard<'_, T> {
    kept.lock().unwrap_or_else(PoisonError::into_inner)
}

impl KeptTransactions {
    /// The transaction at each of `versions`, where it is kept.
    pub(super) fn at(
        &self,
        form: NodeForm,
        versions: impl Iterator<Item = u64>,
    ) -> Vec<Option<Arc<Transaction>>> {
        let kept = locked(&self.given);
        versions.map(|version| kept.get(version, form)).collect()
    }

    /// Keeps `transactions`, those from version `first` on.
    pub(super) fn keep(&self, form: NodeForm, first: u64, transactions: &[Arc<Transaction>]) {
        let mut kept = locked(&self.given);
        for (version, transaction) in (first..).zip(transactions) {
            kept.keep(version, form, transaction, transaction);
        }
    }

    /// What was told of the transaction at `version`, if it is kept.
    pub(super) fn told(&self, opt_ins: OptIns, version: u64) -> Option<Item> {
        locked(&self.told).get(version, opt_ins)
    }

    /// Keeps what was told of `of`, the transaction at `version`.
    pub(super) fn keep_told(&self, opt_ins: OptIns, version: u64, of: &Transaction, item: &Item) {
        locked(&self.told).keep(version, opt_ins, of, item);
    }
}

#[cfg(test)]
#[path = "kept_transactions_tests.rs"]
mod tests;
