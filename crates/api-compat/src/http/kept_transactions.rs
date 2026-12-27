//! The newest transactions the node gave, kept as it wrote them: most pages asked for are of the
//! ledger's end, the same to everyone, and what is committed never changes. Past [`MOST_KEPT`]
//! the oldest version goes first, so whoever reads old pages does not empty it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use radixd_ledger_types::RoundInfo;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::tx_details::NodeForm;

/// Bytes kept, over all transactions.
const MOST_KEPT: usize = 32 << 20;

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
    fn size(&self) -> usize {
        self.text.get().len().saturating_add(BESIDES)
    }
}

#[derive(Debug, Default)]
struct Kept {
    by_version: BTreeMap<(u64, NodeForm), Arc<Transaction>>,
    size: usize,
}

/// The transactions kept, by version and by what the node was asked to say of them.
#[derive(Debug, Default)]
pub(super) struct KeptTransactions(Mutex<Kept>);

impl KeptTransactions {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The transaction at each of `versions`, where it is kept.
    pub(super) fn at(
        &self,
        form: NodeForm,
        versions: impl Iterator<Item = u64>,
    ) -> Vec<Option<Arc<Transaction>>> {
        let kept = self.kept();
        versions
            .map(|version| kept.by_version.get(&(version, form)).cloned())
            .collect()
    }

    /// Keeps `transactions`, those from version `first` on.
    pub(super) fn keep(&self, form: NodeForm, first: u64, transactions: &[Arc<Transaction>]) {
        let mut kept = self.kept();
        for (version, transaction) in (first..).zip(transactions) {
            let before = (kept.by_version).insert((version, form), Arc::clone(transaction));
            let freed = before.map_or(0, |before| before.size());
            kept.size = (kept.size + transaction.size()).saturating_sub(freed);
            while kept.size > MOST_KEPT {
                let Some((_, oldest)) = kept.by_version.pop_first() else {
                    break;
                };
                kept.size = kept.size.saturating_sub(oldest.size());
            }
        }
    }
}

#[cfg(test)]
#[path = "kept_transactions_tests.rs"]
mod tests;
