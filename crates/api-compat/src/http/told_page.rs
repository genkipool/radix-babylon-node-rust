//! What a page of transactions says of each, read of the node a few at a time: a transaction is
//! megabytes at the genesis and nearly one at an epoch's change, and as [`Value`]s several times
//! that. Only text is kept, the node's until it is told and then the answer's, and a page ends
//! once it has [`MOST_TOLD`] of the one or has read [`MOST_READ`] of the other.

use std::collections::VecDeque;
use std::sync::Arc;

use axum::response::Response;
use radixd_index_store::Rows as _;
use radixd_ledger_types::RoundInfo;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::{RawValue, to_raw_value};
use tokio::task::JoinSet;

use crate::cost::{lately, still_paid};
use crate::http::ApiState;
use crate::http::errors::{internal, unread};
use crate::http::node_rounds::NodeRounds;
use crate::http::node_stream::{AT_ONCE, Untold, no_round, not_told, stream};
use crate::http::reads::read;
use crate::turns::{Turn, Turns, free_turn, turn};
use crate::tx_details::{Context, OptIns};

/// Bytes of an answer's transactions after which it has no more.
const MOST_TOLD: usize = 32 << 20;

/// Bytes read of the node's after which a page has no more: a hundred changes of epoch are 80 MB.
const MOST_READ: usize = 96 << 20;

/// How many transactions, one after another, the node is asked for together.
const TOGETHER: usize = 8;

/// The answers of the node that may be held until they are told, over all requests.
static HELD: Turns = Turns::new(AT_ONCE);

/// A version to tell, with its round where the index keeps it.
pub(super) type Place = (u64, Option<RoundInfo>);

/// Why a page was not told.
pub(super) enum Stop {
    /// The node has pruned some of it: the first version that can be told.
    Pruned(u64),
    Refused(Response),
}

impl From<Untold> for Stop {
    fn from(why: Untold) -> Self {
        match why {
            Untold::Pruned(first) => Self::Pruned(first),
            Untold::Unusable(_) => Self::Refused(not_told(why)),
        }
    }
}

/// One of the node's transactions, as it wrote it.
#[derive(Debug)]
struct Transaction {
    text: Box<RawValue>,
    /// Its kind, and the round if it starts one: all that [`NodeRounds::of`] looks at.
    kind: Value,
}

/// The node's transactions of the `count` versions from `from` on. There may be fewer: the node
/// bounds the size of an answer.
async fn transactions_from(
    api: &ApiState,
    opt_ins: OptIns,
    from: u64,
    count: usize,
) -> Result<Vec<Transaction>, Untold> {
    #[derive(Deserialize)]
    struct Answer {
        transactions: Vec<Box<RawValue>>,
    }
    #[derive(Deserialize)]
    struct Parts {
        ledger_transaction: Kind,
    }
    #[derive(Deserialize)]
    struct Kind {
        #[serde(rename = "type")]
        name: String,
        round_update_transaction: Option<Value>,
    }
    let request = opt_ins.node_request(&api.network.logical_name, from, count);
    let answer: Answer = stream(api, request).await?;
    answer
        .transactions
        .into_iter()
        .map(|text| {
            let parts: Parts = serde_json::from_str(text.get()).map_err(Untold::unread)?;
            let of = parts.ledger_transaction;
            let kind = serde_json::json!({"ledger_transaction": {
                "type": of.name,
                "round_update_transaction": of.round_update_transaction,
            }});
            Ok(Transaction { text, kind })
        })
        .collect()
}

/// An answer of the node asked for ahead of its turn, and its place among the [`HELD`]; given up
/// with the request.
struct Ahead<'v> {
    places: &'v [Place],
    /// Of one task, stopped when this is dropped.
    answer: JoinSet<Result<Vec<Transaction>, Untold>>,
    _held: Turn<&'static Turns>,
}

/// The transactions of a page told so far.
#[derive(Default)]
pub(super) struct Told {
    pub(super) items: Vec<Box<RawValue>>,
    /// The version the page ends before, when it has all it may.
    pub(super) cut: Option<u64>,
    read: usize,
    told: usize,
}

impl Told {
    /// Whether the page has all it may.
    const fn full(&self) -> bool {
        self.told >= MOST_TOLD || self.read >= MOST_READ
    }

    /// Tells `transactions`, those of `places`, up to where the page ends.
    async fn add(
        &mut self,
        api: &Arc<ApiState>,
        rounds: &mut NodeRounds<'_>,
        opt_ins: OptIns,
        (places, transactions): (&[Place], Vec<Transaction>),
    ) -> Result<(), Stop> {
        let mut taken = Vec::new();
        for (&(version, round), transaction) in places.iter().zip(transactions) {
            if self.full() {
                break;
            }
            self.read = self.read.saturating_add(transaction.text.get().len());
            let round = match round {
                Some(round) => round,
                None => match rounds.of(version, &transaction.kind).await? {
                    Some(round) => round,
                    // It has the transaction but not the start of its round.
                    None if rounds.pruned() => return Err(Stop::Pruned(version + 1)),
                    None => return Err(Stop::Refused(no_round())),
                },
            };
            taken.push((transaction.text, round));
        }
        let mut told = self.told;
        let items = read(api, move |index| {
            let top = index.store.cursor().map_err(unread)?.unwrap_or_default();
            let context = Context::new(&index.store, index.network, top);
            let mut items = Vec::new();
            for (text, round) in taken {
                if told >= MOST_TOLD {
                    break;
                }
                let item = serde_json::from_str(text.get())
                    .ok()
                    .and_then(|of| context.committed_info(of, round, opt_ins).ok())
                    .and_then(|info| to_raw_value(&info).ok())
                    .ok_or_else(|| internal("a transaction does not read"))?;
                told = told.saturating_add(item.get().len());
                items.push(item);
            }
            Ok((items, told))
        });
        let (mut items, told) = items.await.map_err(Stop::Refused)?;
        self.items.append(&mut items);
        self.told = told;
        Ok(())
    }
}

/// `places` by what the node is asked for together: neighbours, in either order.
fn parts_of(places: &[Place]) -> VecDeque<&[Place]> {
    places
        .chunk_by(|(a, _), (b, _)| a.abs_diff(*b) == 1)
        .flat_map(|neighbours| neighbours.chunks(TOGETHER))
        .collect()
}

/// Tells the transactions of `places`, in their order, or the first of them (see [`Told::cut`]).
pub(super) async fn told(
    api: &Arc<ApiState>,
    rounds: &mut NodeRounds<'_>,
    opt_ins: OptIns,
    places: &[Place],
) -> Result<Told, Stop> {
    let mut parts = parts_of(places);
    let mut ahead: VecDeque<Ahead<'_>> = VecDeque::new();
    let mut told = Told::default();
    while !told.full() {
        while let Some(&places) = parts.front() {
            // With an answer to tell there is no waiting for a place: telling it leaves one.
            let held = if ahead.is_empty() {
                Some(turn(&HELD, lately()).await)
            } else {
                free_turn(&HELD)
            };
            let Some(held) = held else { break };
            let api = Arc::clone(api);
            let from = places.iter().map(|&(version, _)| version).min();
            let (from, count) = (from.unwrap_or_default(), places.len());
            let mut answer = JoinSet::new();
            let asked = async move { transactions_from(&api, opt_ins, from, count).await };
            answer.spawn(still_paid(asked));
            ahead.push_back(Ahead {
                places,
                answer,
                _held: held,
            });
            parts.pop_front();
        }
        let Some(mut next) = ahead.pop_front() else {
            break;
        };
        let places = next.places;
        let mut answer = match next.answer.join_next().await {
            Some(Ok(answer)) => answer?,
            _ => return Err(Untold::Unusable("the question to it was cut short".into()).into()),
        };
        if answer.len() == places.len() {
            if !places.is_sorted_by_key(|&(version, _)| version) {
                answer.reverse();
            }
            told.add(api, rounds, opt_ins, (places, answer)).await?;
            continue;
        }
        // Too large to be given together: one at a time, in the page's order.
        drop(answer);
        for place in places {
            let alone = transactions_from(api, opt_ins, place.0, 1).await?;
            if alone.is_empty() {
                let why = format!("it gave no transaction for version {}", place.0);
                return Err(Untold::Unusable(why).into());
            }
            let place = std::slice::from_ref(place);
            told.add(api, rounds, opt_ins, (place, alone)).await?;
            if told.full() {
                break;
            }
        }
    }
    told.cut = places.get(told.items.len()).map(|&(version, _)| version);
    Ok(told)
}
