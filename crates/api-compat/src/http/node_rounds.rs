//! The rounds of the transactions before those the index keeps (an index seeded from a node's
//! state starts at the seed), asked of the node.

use std::sync::Arc;

use radixd_indexer::first_round;
use radixd_ledger_types::RoundInfo;
use serde_json::{Value, json};

use crate::at_ledger::At;
use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{other_error, unread};
use crate::http::node_stream::{Untold, ask, not_told, stream};
use crate::http::parse::resolve_from;
use crate::http::reads::read;
use crate::rounds::{genesis_round_in, is_genesis, last_round_in};
use axum::response::Response;

/// How many transactions before one are looked through for the round it is in, in turns: a
/// round has a few, and the first look nearly always finds it.
const LOOK_BACK: [u64; 4] = [8, 64, 512, 1000];

/// The node's rounds, for one request.
pub(super) struct NodeRounds<'a> {
    api: &'a Arc<ApiState>,
    genesis: Option<Genesis>,
    /// The first version the node has, once it has refused an older one: 1 until then.
    kept_from: u64,
}

/// The transactions before the first round.
#[derive(Clone, Copy)]
struct Genesis {
    /// The last of them.
    end: u64,
    /// Where they leave the ledger.
    round: RoundInfo,
}

impl Genesis {
    /// The round told for `version`, one of them: the first only puts the packages there, and
    /// the second sets the clock.
    const fn at(self, version: u64) -> RoundInfo {
        RoundInfo {
            proposer_timestamp_ms: match version {
                0 | 1 => 0,
                _ => self.round.proposer_timestamp_ms,
            },
            ..self.round
        }
    }
}

impl<'a> NodeRounds<'a> {
    pub(super) const fn new(api: &'a Arc<ApiState>) -> Self {
        Self {
            api,
            genesis: None,
            kept_from: 1,
        }
    }

    /// Whether a round is unknown because the node has pruned where it starts.
    pub(super) const fn pruned(&self) -> bool {
        self.kept_from > 1
    }

    /// The round of `transaction`, committed at `version`: the one it starts, if it does.
    pub(super) async fn of(
        &mut self,
        version: u64,
        transaction: &Value,
    ) -> Result<Option<RoundInfo>, Untold> {
        let alone = std::slice::from_ref(transaction);
        if let Some(round) = last_round_in(alone) {
            return Ok(Some(round));
        }
        if is_genesis(transaction) {
            return Ok(Some(self.genesis().await?.at(version)));
        }
        self.before(version).await
    }

    /// The round the ledger stands in just before `version`; `None` when what the node has does
    /// not tell it. The genesis is never looked through: it has no round, and the node's answer
    /// for one of its transactions takes megabytes.
    pub(super) async fn before(&mut self, version: u64) -> Result<Option<RoundInfo>, Untold> {
        let genesis_end = self.genesis_end().await?.unwrap_or(0);
        let first_in_a_round = genesis_end.saturating_add(1);
        let mut before = version;
        for look in LOOK_BACK {
            let mut from = before
                .saturating_sub(look)
                .max(self.kept_from)
                .max(first_in_a_round);
            if from >= before {
                break;
            }
            let mut answer = self.last_round(from, before).await;
            // Next to where a node that prunes starts, only what it still has is looked through.
            if let Err(Untold::Pruned(first)) = answer
                && (from + 1..before).contains(&first)
            {
                (from, self.kept_from) = (first, first);
                answer = self.last_round(from, before).await;
            }
            if let Some(round) = answer? {
                return Ok(Some(round));
            }
            before = from;
        }
        Ok(None)
    }

    /// The first version `from_ledger_state` lets in, for a request read at `at` (refused first,
    /// as the Gateway does). `None` without one, or when the node has pruned that point.
    pub(super) async fn let_in(
        &mut self,
        at: Option<At>,
        from: Option<At>,
    ) -> Result<Option<u64>, Response> {
        let Some(from) = from else {
            return Ok(None);
        };
        let resolved = read(self.api, move |index| {
            pinned(index, at, &[])?;
            let version = resolve_from(index, from)?;
            let first = first_round(&index.store).map_err(unread)?;
            Ok((version, first))
        })
        .await?;
        match resolved {
            (None, Some(first)) => self.first_from(from, first).await,
            (version, _) => Ok(version),
        }
    }

    /// The epoch `version`, before the rounds the index keeps, is in.
    pub(super) async fn epoch_of(&mut self, version: u64) -> Result<Option<u64>, Untold> {
        if let Some(round) = self.before(version.saturating_add(1)).await? {
            return Ok(Some(round.epoch));
        }
        let genesis = self.genesis().await?;
        Ok((version <= genesis.end).then_some(genesis.round.epoch))
    }

    /// The first version a `from_ledger_state` selector lets in, when it is before the rounds the
    /// index keeps, whose first is `first`: a bisection of the node's ledger. `None` when the
    /// node has pruned that point: every version it has is after it.
    pub(super) async fn first_from(
        &mut self,
        from: At,
        first: (u64, RoundInfo),
    ) -> Result<Option<u64>, Response> {
        let reached = |r: &RoundInfo| match from {
            At::Version(_) => true,
            At::EpochRound(epoch, round) => (r.epoch, r.round) >= (epoch, round),
            At::Epoch(epoch) => r.epoch >= epoch,
            At::Timestamp(ms) => r.proposer_timestamp_ms >= ms,
        };
        let (mut low, (mut high, mut at_high)) = (1, first);
        match self.genesis().await {
            Ok(genesis) => match [1, 2].into_iter().find(|&v| reached(&genesis.at(v))) {
                Some(version) => {
                    (low, high, at_high) = (version, version, genesis.at(version));
                }
                None => low = genesis.end + 1,
            },
            Err(Untold::Pruned(_)) => {}
            Err(why) => return Err(not_told(why)),
        }
        // The highest version whose round cannot be told: 0 while every one can.
        let mut untold = 0;
        while low < high {
            let mid = low + (high - low) / 2;
            match self.before(mid + 1).await {
                Ok(Some(round)) if reached(&round) => (high, at_high) = (mid, round),
                Ok(Some(_)) => low = mid + 1,
                Ok(None) => (low, untold) = (mid + 1, mid),
                Err(Untold::Pruned(kept)) if kept > mid => {
                    low = kept.min(high);
                    untold = low - 1;
                }
                Err(why) => return Err(not_told(why)),
            }
        }
        let named = from.names(&at_high);
        // Next to what cannot be told, only a round is known to start there: an epoch or a time
        // may have before.
        let starts_here = named && matches!(from, At::EpochRound(..));
        if untold > 0 && untold == high - 1 && !starts_here {
            Ok(None)
        } else if named {
            Ok(Some(high))
        } else {
            Err(other_error(from.not_in_the_ledger()))
        }
    }

    async fn genesis(&mut self) -> Result<Genesis, Untold> {
        if let Some(genesis) = self.genesis {
            return Ok(genesis);
        }
        let end = self.genesis_end().await?;
        // A node that has pruned its genesis says so here.
        let second = self.answer(2, 1, true).await?;
        let end = end.ok_or_else(|| Untold::unread("where its genesis ends is not told"))?;
        let genesis = Genesis {
            end,
            round: genesis_round_in(&second)
                .ok_or_else(|| Untold::unread("no clock in its genesis"))?,
        };
        self.genesis = Some(genesis);
        Ok(genesis)
    }

    /// The genesis's last version; `None` when the node has pruned it, and then does not say.
    async fn genesis_end(&self) -> Result<Option<u64>, Untold> {
        if let Some(&end) = self.api.genesis_end.get() {
            return Ok(end);
        }
        let network = json!({"network": self.api.network.logical_name});
        let status: Value = ask(self.api, "/core/status/network-status", network).await?;
        let end = match &status["post_genesis_state_identifier"] {
            Value::Null => None,
            told => Some(
                told["state_version"]
                    .as_u64()
                    .ok_or_else(|| Untold::unread("the end of its genesis has no version"))?,
            ),
        };
        Ok(*self.api.genesis_end.get_or_init(|| end))
    }

    /// The last round that starts from version `from` until `before`. The node bounds the size
    /// of an answer, so the rest is asked for again until there is none, one answer held at a
    /// time.
    async fn last_round(&self, from: u64, before: u64) -> Result<Option<RoundInfo>, Untold> {
        let (mut next, mut last) = (from, None);
        while next < before {
            let some = self.answer(next, before - next, false).await?;
            if some.is_empty() {
                break;
            }
            last = last_round_in(&some).or(last);
            next += some.len() as u64;
        }
        Ok(last)
    }

    /// `limit` of the node's transactions from `from` on, or as many as fit in its answer, with
    /// little more than their kind, and with the substates they wrote if `typed`.
    async fn answer(&self, from: u64, limit: u64, typed: bool) -> Result<Vec<Value>, Untold> {
        let request = json!({
            "network": self.api.network.logical_name,
            "from_state_version": from,
            "limit": limit,
            "sbor_format_options": {"raw": false, "programmatic_json": false},
            "transaction_format_options": {
                "manifest": false,
                "blobs": false,
                "message": false,
                "balance_changes": false,
                "raw_system_transaction": false,
                "raw_notarized_transaction": false,
                "raw_ledger_transaction": false,
            },
            "substate_format_options": {
                "raw": false,
                "hash": false,
                "typed": typed,
                "previous": false,
            },
        });
        let mut said: Value = stream(self.api, request).await?;
        match said["transactions"].take() {
            Value::Array(transactions) => Ok(transactions),
            _ => Err(Untold::unread("no list of transactions")),
        }
    }
}
