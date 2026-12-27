//! What a page of transactions says of each, read of the node a few at a time: a transaction is
//! megabytes at the genesis and nearly one at an epoch's change, and as [`Value`]s several times
//! that. Only text is kept, the node's until it is told and then the answer's, and a page ends
//! once it has [`MOST_TOLD`] of the one or has read [`MOST_READ`] of the other.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::response::Response;
use radixd_index_store::Rows as _;
use radixd_ledger_types::RoundInfo;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::{RawValue, to_raw_value};
use tokio::task::JoinSet;

use crate::cost::{Busy, Work, still_paid, turn_at};
use crate::http::ApiState;
use crate::http::errors::{internal, unread};
use crate::http::kept_transactions::{Item, KeptTransactions, Transaction};
use crate::http::node_rounds::NodeRounds;
use crate::http::node_stream::{AT_ONCE, Untold, no_round, not_told, stream};
use crate::http::reads::read;
use crate::turns::{Turn, Turns, free_turn};
use crate::tx_details::{Context, OptIns};

/// Bytes of an answer's transactions after which it has no more.
const MOST_TOLD: usize = 32 << 20;

/// Bytes read of the node's after which a page has no more: a hundred changes of epoch are 80 MB.
const MOST_READ: usize = 96 << 20;

/// Bytes of the node's told in one turn at a thread, a millisecond or two of work, and no more than
/// one transaction past it: whoever comes meanwhile waits for one turn of each of the others.
const TOLD_A_TURN: usize = 128 << 10;

/// How many transactions, one after another, the node is asked for together.
const TOGETHER: usize = 8;

/// The answers of the node that may be held until they are told, over all requests.
static HELD: Turns = Turns::new(AT_ONCE, Work::Transactions);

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
            Untold::Unusable(_) | Untold::Busy => Self::Refused(not_told(why)),
        }
    }
}

/// The node's transactions of the `count` versions from `from` on. There may be fewer: the node
/// bounds the size of an answer. They are kept.
async fn transactions_from(
    (api, kept): (&ApiState, &KeptTransactions),
    opt_ins: OptIns,
    from: u64,
    count: usize,
) -> Result<Vec<Arc<Transaction>>, Untold> {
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
    let transactions = (answer.transactions)
        .into_iter()
        .map(|text| {
            let parts: Parts = serde_json::from_str(text.get()).map_err(Untold::unread)?;
            let of = parts.ledger_transaction;
            let kind = serde_json::json!({"ledger_transaction": {
                "type": of.name,
                "round_update_transaction": of.round_update_transaction,
            }});
            let round = OnceLock::new();
            Ok(Arc::new(Transaction { text, kind, round }))
        })
        .collect::<Result<Vec<_>, Untold>>()?;
    kept.keep(opt_ins.node_form(), from, &transactions);
    Ok(transactions)
}

/// The transactions of some of a page's places, or what will give them.
enum Found {
    /// Kept from before, in the order of their places.
    Kept(Vec<Arc<Transaction>>),
    /// Asked of the node ahead of their turn, with a place among the [`HELD`]: one task, stopped
    /// when this is dropped, as when the request is given up.
    Asked(
        JoinSet<Result<Vec<Arc<Transaction>>, Untold>>,
        Turn<&'static Turns>,
    ),
}

/// The API, and the transactions it keeps.
type Keeping<'a> = (&'a Arc<ApiState>, &'a Arc<KeptTransactions>);

/// The transactions of a page told so far.
#[derive(Default)]
pub(super) struct Told {
    pub(super) items: Vec<Item>,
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
        (api, kept): Keeping<'_>,
        rounds: &mut NodeRounds<'_>,
        opt_ins: OptIns,
        (places, transactions): (&[Place], Vec<Arc<Transaction>>),
    ) -> Result<(), Stop> {
        let mut taken = Vec::new();
        let mut bytes: usize = 0;
        for (&(version, round), transaction) in places.iter().zip(transactions) {
            if self.full() {
                break;
            }
            let size = transaction.text.get().len();
            self.read = self.read.saturating_add(size);
            if kept.told(opt_ins, version).is_none() {
                bytes = bytes.saturating_add(size);
            }
            let round = match round.or_else(|| transaction.round.get().copied()) {
                Some(round) => round,
                None => match rounds.of(version, &transaction.kind).await? {
                    Some(round) => *transaction.round.get_or_init(|| round),
                    // It has the transaction but not the start of its round.
                    None if rounds.pruned() => return Err(Stop::Pruned(version + 1)),
                    None => return Err(Stop::Refused(no_round())),
                },
            };
            taken.push((version, transaction, round));
            if bytes >= TOLD_A_TURN {
                self.tell((api, kept), opt_ins, std::mem::take(&mut taken))
                    .await?;
                bytes = 0;
            }
        }
        if taken.is_empty() {
            return Ok(());
        }
        self.tell((api, kept), opt_ins, taken).await
    }

    /// Tells `taken` in one turn, up to where the page ends.
    async fn tell(
        &mut self,
        (api, kept): Keeping<'_>,
        opt_ins: OptIns,
        taken: Vec<(u64, Arc<Transaction>, RoundInfo)>,
    ) -> Result<(), Stop> {
        let mut told = self.told;
        let kept = Arc::clone(kept);
        let items = read(api, move |index| {
            let top = index.store.cursor().map_err(unread)?.unwrap_or_default();
            let context = Context::new(&index.store, index.network, top);
            let mut items = Vec::new();
            for (version, transaction, round) in taken {
                if told >= MOST_TOLD {
                    break;
                }
                // Also when someone else has told it since this turn was asked for.
                let item = if let Some(item) = kept.told(opt_ins, version) {
                    item
                } else {
                    let item = serde_json::from_str(transaction.text.get())
                        .ok()
                        .and_then(|of| context.committed_info(of, round, opt_ins).ok())
                        .and_then(|info| to_raw_value(&info).ok())
                        .map(Item::new)
                        .ok_or_else(|| internal("a transaction does not read"))?;
                    kept.keep_told(opt_ins, version, &item);
                    item
                };
                told = told.saturating_add(item.text().len());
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

/// Some of a page's places, and their transactions if all are kept.
type Part<'v> = (&'v [Place], Option<Vec<Arc<Transaction>>>);

/// `places` by what is told together: all that are kept one after another, and of the others what
/// the node is asked for together, neighbours in either order.
fn parts_of<'v>(
    kept: &KeptTransactions,
    opt_ins: OptIns,
    mut places: &'v [Place],
) -> VecDeque<Part<'v>> {
    let versions = places.iter().map(|&(version, _)| version);
    let found = kept.at(opt_ins.node_form(), versions);
    let mut parts = VecDeque::new();
    for run in found.chunk_by(|a, b| a.is_some() == b.is_some()) {
        let (these, rest) = places.split_at(run.len());
        places = rest;
        if let Some(run) = run.iter().cloned().collect() {
            parts.push_back((these, Some(run)));
            continue;
        }
        let neighbours = these.chunk_by(|(a, _), (b, _)| a.abs_diff(*b) == 1);
        let together = neighbours.flat_map(|stretch| stretch.chunks(TOGETHER));
        parts.extend(together.map(|part| (part, None)));
    }
    parts
}

/// The transactions of `places` if all are kept by now, in their order.
fn kept_by_now(
    kept: &KeptTransactions,
    opt_ins: OptIns,
    places: &[Place],
) -> Option<Vec<Arc<Transaction>>> {
    let versions = places.iter().map(|&(version, _)| version);
    let found = kept.at(opt_ins.node_form(), versions);
    found.into_iter().collect()
}

/// Tells the transactions of `places`, in their order, or the first of them (see [`Told::cut`]).
pub(super) async fn told(
    (api, kept): Keeping<'_>,
    rounds: &mut NodeRounds<'_>,
    opt_ins: OptIns,
    places: &[Place],
) -> Result<Told, Stop> {
    let mut parts = parts_of(kept, opt_ins, places);
    let mut ahead: VecDeque<(&[Place], Found)> = VecDeque::new();
    let mut told = Told::default();
    while !told.full() {
        while let Some((places, found)) = parts.pop_front() {
            if let Some(found) = found {
                ahead.push_back((places, Found::Kept(found)));
                continue;
            }
            // With an answer to tell there is no waiting for a place: telling it leaves one.
            let held = if ahead.is_empty() {
                Some(
                    turn_at(&HELD, Duration::ZERO)
                        .await
                        .map_err(|Busy| Untold::Busy)?,
                )
            } else {
                free_turn(&HELD)
            };
            let Some(held) = held else {
                parts.push_front((places, None));
                break;
            };
            // Whoever had the turn before may have asked for the same.
            if let Some(found) = kept_by_now(kept, opt_ins, places) {
                ahead.push_back((places, Found::Kept(found)));
                continue;
            }
            let (api, kept) = (Arc::clone(api), Arc::clone(kept));
            let from = places.iter().map(|&(version, _)| version).min();
            let (from, count) = (from.unwrap_or_default(), places.len());
            let mut answer = JoinSet::new();
            let asked = async move { transactions_from((&api, &kept), opt_ins, from, count).await };
            answer.spawn(still_paid(asked));
            ahead.push_back((places, Found::Asked(answer, held)));
        }
        let Some((places, found)) = ahead.pop_front() else {
            break;
        };
        let (mut answer, _held) = match found {
            Found::Kept(found) => {
                told.add((api, kept), rounds, opt_ins, (places, found))
                    .await?;
                continue;
            }
            Found::Asked(answer, held) => (answer, held),
        };
        let mut answer = match answer.join_next().await {
            Some(Ok(answer)) => answer?,
            _ => return Err(Untold::Unusable("the question to it was cut short".into()).into()),
        };
        if answer.len() == places.len() {
            if !places.is_sorted_by_key(|&(version, _)| version) {
                answer.reverse();
            }
            told.add((api, kept), rounds, opt_ins, (places, answer))
                .await?;
            continue;
        }
        // Too large to be given together: one at a time, in the page's order.
        drop(answer);
        for place in places {
            let alone = transactions_from((api, kept), opt_ins, place.0, 1).await?;
            if alone.is_empty() {
                let why = format!("it gave no transaction for version {}", place.0);
                return Err(Untold::Unusable(why).into());
            }
            let place = std::slice::from_ref(place);
            told.add((api, kept), rounds, opt_ins, (place, alone))
                .await?;
            if told.full() {
                break;
            }
        }
    }
    told.cut = places.get(told.items.len()).map(|&(version, _)| version);
    Ok(told)
}
