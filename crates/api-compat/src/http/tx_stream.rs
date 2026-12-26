//! `/stream/transactions`: the transactions a request's filters ask for. The index's markers
//! say which they are, and the node what each one did.

use std::ops::RangeInclusive;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::response::Response;
use radixd_index_store::Rows as _;
use radixd_indexer::{markers_from, round_at};
use radixd_ledger_types::RoundInfo;
use serde::Serialize;
use serde_json::Value;
use tokio::task::JoinSet;

use crate::at_ledger::At;
use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::{internal, unread};
use crate::http::parse::{
    decode_address, parse_at_version, parse_body, parse_selector, resolve_from,
};
use crate::http::reads::{Answer, Reading, ok_page};
use crate::http::tx_details::{Untold, not_told, read, round_from_node, stream};
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;
use crate::shapes;
use crate::tx_details::{Context, OptIns, take};
use crate::tx_stream::{Found, Search, Span, cursor_of, cursor_version, find_page};
use crate::validation::MAX_PAGE_SIZE;

/// Marker rows a page may read before it ends where it is (see [`find_page`]).
const MOST_ROWS: u64 = 100_000;

/// The header that tells the first version this node can find transactions from, on an answer
/// that older ones may be missing from: the body is the Gateway's, which has them all.
const HISTORY_FROM: &str = "radixd-history-from";

/// What the index says of a request.
struct Page {
    ledger_state: LedgerState,
    found: Found,
    /// The round of each version found, where the index keeps it.
    rounds: Vec<Option<RoundInfo>>,
    /// The first version looked at, when the request asks for older ones too.
    history_from: Option<u64>,
}

/// Finds the page `request` asks for, among the versions from `node_from` on.
fn page(
    index: &Reading<'_>,
    request: &Value,
    (at, from): (Option<At>, Option<At>),
    node_from: u64,
) -> Result<Page, Response> {
    let ledger_state = pinned(index, at, &[])?.state;
    let top = ledger_state.state_version;
    let from = resolve_from(index, from)?;
    let search = Search::of(request, |address| {
        let Some(entity) = decode_address(address, index.network) else {
            return Ok(None);
        };
        let known = lookup(&index.store, &entity, top).map_err(unread)?;
        Ok((known == Lookup::Exists).then_some(entity))
    })?;

    let ascending = request["order"].as_i64() == Some(1);
    let cursor = cursor_version(request["cursor"].as_str());
    // A cursor below every version finds nothing going down, and everything going up.
    let cursor = cursor.map(|version| u64::try_from(version).unwrap_or(0));
    let (asked_from, to) = if ascending {
        (cursor.or(from), top)
    } else {
        (from, cursor.map_or(top, |cursor| cursor.min(top)))
    };
    let kept_from = markers_from(&index.store).map_err(unread)?.max(node_from);
    let asked_from = asked_from.unwrap_or(1);
    let limit = request["limit_per_page"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok());
    let span = Span {
        from: asked_from.max(kept_from),
        to,
        ascending,
        limit: limit.unwrap_or(MAX_PAGE_SIZE).min(MAX_PAGE_SIZE),
    };
    let found = match &search {
        Some(search) => find_page(&index.store, search, span, MOST_ROWS).map_err(unread)?,
        None => Found::default(),
    };
    let rounds = found
        .versions
        .iter()
        .map(|&version| Ok(round_at(&index.store, version)?.map(|(_, round)| round)))
        .collect::<Result<_, _>>()
        .map_err(unread::<radixd_indexer::PipelineError>)?;
    // Going down, only a last page can miss any.
    let misses = asked_from < kept_from && (ascending || found.next.is_none());
    Ok(Page {
        ledger_state,
        found,
        rounds,
        history_from: (misses && search.is_some()).then_some(kept_from),
    })
}

/// `versions`, in either order, as the fewest stretches of the ledger.
fn stretches(versions: &[u64]) -> Vec<RangeInclusive<u64>> {
    let mut sorted = versions.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<RangeInclusive<u64>> = Vec::new();
    for version in sorted {
        match out.last_mut() {
            Some(last) if last.end().checked_add(1) == Some(version) => {
                *last = *last.start()..=version;
            }
            _ => out.push(version..=version),
        }
    }
    out
}

/// The node's transactions of `stretch`, by version. An answer may hold fewer than it was asked
/// for (the node bounds its size): the rest is asked for again.
async fn transactions_of(
    api: &ApiState,
    opt_ins: OptIns,
    stretch: RangeInclusive<u64>,
) -> Result<Vec<(u64, Value)>, Untold> {
    let mut out = Vec::new();
    let mut next = *stretch.start();
    while next <= *stretch.end() {
        let left = stretch.end().saturating_sub(next).saturating_add(1);
        let count = usize::try_from(left).unwrap_or(MAX_PAGE_SIZE);
        let request = opt_ins.node_request(&api.network.logical_name, next, count);
        let mut answer = stream(api, request).await?;
        let Value::Array(transactions) = take(&mut answer, "/transactions") else {
            return Err(Untold::Silent);
        };
        if transactions.is_empty() {
            return Err(Untold::Silent);
        }
        for transaction in transactions {
            out.push((next, transaction));
            next = next.saturating_add(1);
        }
    }
    Ok(out)
}

/// Every transaction of `versions`, in their order.
async fn transactions_at(
    api: &Arc<ApiState>,
    opt_ins: OptIns,
    versions: &[u64],
) -> Result<Vec<Value>, Untold> {
    // Dropped with the request: what has not been asked of the node yet never is.
    let mut asked = JoinSet::new();
    for stretch in stretches(versions) {
        let api = Arc::clone(api);
        asked.spawn(async move { transactions_of(&api, opt_ins, stretch).await });
    }
    let mut given = std::collections::HashMap::new();
    while let Some(done) = asked.join_next().await {
        given.extend(done.map_err(|_| Untold::Silent)??);
    }
    versions
        .iter()
        .map(|version| given.remove(version))
        .collect::<Option<_>>()
        .ok_or(Untold::Silent)
}

#[derive(Serialize)]
struct Body {
    ledger_state: LedgerState,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    items: Vec<Value>,
}

/// `/stream/transactions`.
pub(super) async fn transactions(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::StreamTransactionsRequest>(&body, &api.network)?;
    let opt_ins = OptIns::of(&request);
    let at = parse_at_version(&request)?;
    let from = parse_selector(&request, "from_ledger_state")?;
    let request = Arc::new(request);
    let mut node_from = 1;
    let (page, transactions) = loop {
        let request = Arc::clone(&request);
        let page = read(&api, move |index| {
            page(index, &request, (at, from), node_from)
        })
        .await?;
        match transactions_at(&api, opt_ins, &page.found.versions).await {
            Ok(transactions) => break (page, transactions),
            // The node has pruned versions the index still marks: the page is looked for again
            // among those it has, which start later each time.
            Err(Untold::Pruned(first)) if first > node_from => node_from = first,
            Err(untold) => return Err(not_told(untold)),
        }
    };
    let mut told = Vec::new();
    for ((transaction, round), version) in transactions
        .into_iter()
        .zip(page.rounds)
        .zip(page.found.versions)
    {
        let round = match round {
            Some(round) => round,
            None => round_from_node(&api, version).await?,
        };
        told.push((transaction, round));
    }
    let items = read(&api, move |index| {
        let top = index.store.cursor().map_err(unread)?.unwrap_or_default();
        let context = Context::new(&index.store, index.network, top);
        told.into_iter()
            .map(|(transaction, round)| context.committed_info(transaction, round, opt_ins))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| internal("a transaction does not read"))
    })
    .await?;
    let mut answer = ok_page(Body {
        ledger_state: page.ledger_state,
        next_cursor: page.found.next.map(cursor_of),
        items,
    })?;
    if let Some(version) = page.history_from {
        let headers = answer.headers_mut();
        headers.insert(HISTORY_FROM, HeaderValue::from(version));
    }
    Ok(answer)
}
