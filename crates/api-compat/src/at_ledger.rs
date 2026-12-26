//! `at_ledger_state` selectors resolved to a state version, as the Gateway's
//! `LedgerStateQuerier.GetLedgerState` does: by state version, by epoch and round, by epoch, or
//! by timestamp.
//!
//! The index keeps a row per round (the version of the round's first transaction, its epoch,
//! round and proposer timestamp), so a version's round is the last row at or before it, and
//! epochs, rounds and timestamps grow with the version. Each selector is then a bisection over
//! versions, about 30 reads of that table on mainnet.

use radixd_index_store::View;
use radixd_indexer::{PipelineError, first_round, round_at};
use radixd_ledger_types::RoundInfo;

/// An `at_ledger_state` selector the request validation let through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum At {
    Version(u64),
    /// Epoch and round: the round's first transaction (`IndexInRound == 0`).
    EpochRound(u64, u64),
    /// The epoch's first transaction.
    Epoch(u64),
    /// Unix milliseconds: the last transaction whose round timestamp is at or before it.
    Timestamp(i64),
}

impl At {
    /// Whether the first version whose round is `round` is one this names: a round or an epoch
    /// with no transaction names none.
    pub(crate) fn names(self, round: &RoundInfo) -> bool {
        match self {
            Self::EpochRound(epoch, of) => (round.epoch, round.round) == (epoch, of),
            Self::Epoch(epoch) => round.epoch == epoch,
            Self::Version(_) | Self::Timestamp(_) => true,
        }
    }

    /// The Gateway's words for one that names no version.
    pub(crate) fn not_in_the_ledger(self) -> String {
        let what = match self {
            Self::EpochRound(epoch, round) => format!("Epoch {epoch} round {round}"),
            Self::Epoch(epoch) => format!("Epoch {epoch}"),
            Self::Version(_) => "State version".into(),
            Self::Timestamp(_) => "Timestamp".into(),
        };
        format!("{what} is beyond the end of the known ledger or invalid")
    }
}

/// Why a selector names no version this node can answer at.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unresolved {
    /// The Gateway's own words (`InvalidRequestException.FromOtherError`): past the ledger's
    /// end, or a round or epoch that has no transaction.
    Gateway(String),
    /// Before the first round the index keeps: the Gateway would answer from its full history.
    BeforeHistory(String),
    /// The index has no round yet.
    NoRounds,
    /// The rounds do not read: the store failed, or a row does not decode.
    Unread,
}

impl From<PipelineError> for Unresolved {
    fn from(_: PipelineError) -> Self {
        Self::Unread
    }
}

/// The state version a selector names, with the index at `tip`.
///
/// # Errors
/// [`Unresolved`].
pub(crate) fn resolve(store: &View<'_>, at: At, tip: u64) -> Result<u64, Unresolved> {
    let rounds = Rounds { store };
    match at {
        At::Version(v) if v > tip => Err(Unresolved::Gateway(
            "State version is beyond the end of the known ledger".into(),
        )),
        At::Version(v) => Ok(v),
        At::EpochRound(epoch, round) => {
            let first = rounds.first_at((epoch, round), tip)?;
            match first {
                Some((version, info)) if (info.epoch, info.round) == (epoch, round) => Ok(version),
                _ => Err(Unresolved::Gateway(at.not_in_the_ledger())),
            }
        }
        At::Epoch(epoch) => match rounds.first_at((epoch, 0), tip)? {
            Some((version, info)) if info.epoch == epoch => Ok(version),
            _ => Err(Unresolved::Gateway(at.not_in_the_ledger())),
        },
        At::Timestamp(ms) => rounds.last_at_or_before_time(ms, tip),
    }
}

/// The first version a `from_ledger_state` selector lets in, with the index at `tip`: the same
/// version as [`resolve`]'s, but for a timestamp the first transaction whose round is at or
/// after it (`GetLedgerStateAfterTimestamp`). A point before the rounds the index keeps lets in
/// all of them: `None`.
///
/// # Errors
/// [`Unresolved`], never [`Unresolved::BeforeHistory`].
pub(crate) fn resolve_from(
    store: &View<'_>,
    from: At,
    tip: u64,
) -> Result<Option<u64>, Unresolved> {
    let before = match from {
        // The last version before the timestamp's millisecond.
        At::Timestamp(ms) => At::Timestamp(ms.saturating_sub(1)),
        other => other,
    };
    match (resolve(store, before, tip), from) {
        (Err(Unresolved::BeforeHistory(_)), _) => Ok(None),
        (Ok(version), At::Timestamp(_)) if version >= tip => Err(Unresolved::Gateway(
            "Timestamp is beyond the end of the known ledger".into(),
        )),
        (Ok(version), At::Timestamp(_)) => Ok(Some(version.saturating_add(1))),
        (resolved, _) => resolved.map(Some),
    }
}

struct Rounds<'a> {
    store: &'a View<'a>,
}

impl Rounds<'_> {
    /// The round `version` stands in, with the version it starts at.
    fn at(&self, version: u64) -> Result<Option<(u64, RoundInfo)>, Unresolved> {
        Ok(round_at(self.store, version)?)
    }

    /// The first round the index keeps, with the version it starts at.
    fn first(&self) -> Result<(u64, RoundInfo), Unresolved> {
        first_round(self.store)?.ok_or(Unresolved::NoRounds)
    }

    /// The first version up to `tip` whose round is at or after `(epoch, round)`, with that
    /// round; `None` when even the tip's round is before it.
    fn first_at(
        &self,
        target: (u64, u64),
        tip: u64,
    ) -> Result<Option<(u64, RoundInfo)>, Unresolved> {
        let (first, info) = self.first()?;
        if (info.epoch, info.round) > target {
            return Err(Unresolved::BeforeHistory(format!(
                "epoch {} round {} is before the first round this node keeps (epoch {}, round {}, \
                 state version {first})",
                target.0, target.1, info.epoch, info.round
            )));
        }
        let key = |r: &RoundInfo| (r.epoch, r.round);
        let (mut lo, mut hi) = (first, tip);
        match self.at(tip)? {
            Some((_, r)) if key(&r) >= target => {}
            _ => return Ok(None),
        }
        // The round of `hi` is at or after the target throughout; that of every version before
        // `lo` is before it.
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.at(mid)? {
                Some((_, r)) if key(&r) >= target => hi = mid,
                _ => lo = mid + 1,
            }
        }
        self.at(lo)
    }

    /// The last version up to `tip` whose round timestamp is at or before `ms`.
    fn last_at_or_before_time(&self, ms: i64, tip: u64) -> Result<u64, Unresolved> {
        let (first, info) = self.first()?;
        if info.proposer_timestamp_ms > ms {
            return Err(Unresolved::BeforeHistory(format!(
                "the timestamp is before the first round this node keeps (state version {first}, \
                 round timestamp {} ms)",
                info.proposer_timestamp_ms
            )));
        }
        // Every version up to `lo` stands in a round at or before `ms`; every one after `hi`
        // in a later one.
        let (mut lo, mut hi) = (first, tip);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            // Past the first round, every version stands in one.
            let (start, round) = self.at(mid)?.ok_or(Unresolved::Unread)?;
            if round.proposer_timestamp_ms <= ms {
                lo = mid;
            } else {
                hi = start.saturating_sub(1).max(lo);
            }
        }
        Ok(lo)
    }
}

#[cfg(test)]
#[path = "at_ledger_tests.rs"]
mod tests;
