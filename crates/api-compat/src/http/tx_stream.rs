//! `/stream/transactions`: the transactions a request's filters ask for. The index's markers
//! say which they are, and the node what each one did.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderValue;
use axum::response::Response;
use radixd_indexer::{first_round, markers_from, round_at};
use serde::Serialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::at_ledger::At;
use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::errors::unread;
use crate::http::node_rounds::NodeRounds;
use crate::http::parse::{
    decode_address, parse_at_version, parse_body, parse_selector, resolve_from,
};
use crate::http::reads::{Answer, Reading, ok_page};
use crate::http::told_page::{Place, Stop, told};
use crate::http::tx_details::{Untold, not_told, read};
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;
use crate::shapes;
use crate::tx_details::OptIns;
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
    /// The versions found, with their rounds.
    places: Vec<Place>,
    /// Where the next page starts, if there may be one.
    next: Option<u64>,
    ascending: bool,
    /// The first version looked at, when the request asks for older ones too.
    kept_from: Option<u64>,
}

/// Finds the page `request` asks for, among the versions from `node_from` on.
fn page(
    index: &Reading<'_>,
    request: &Value,
    (at, from): (Option<At>, Option<u64>),
    node_from: u64,
) -> Result<Page, Response> {
    let ledger_state = pinned(index, at, &[])?.state;
    let top = ledger_state.state_version;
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
    let places = found
        .versions
        .iter()
        .map(|&version| {
            let round = round_at(&index.store, version)?;
            Ok((version, round.map(|(_, round)| round)))
        })
        .collect::<Result<_, _>>()
        .map_err(unread::<radixd_indexer::PipelineError>)?;
    Ok(Page {
        ledger_state,
        places,
        next: found.next,
        ascending,
        kept_from: (asked_from < kept_from && search.is_some()).then_some(kept_from),
    })
}

#[derive(Serialize)]
struct Body {
    ledger_state: LedgerState,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
    items: Vec<Box<RawValue>>,
}

/// `/stream/transactions`.
pub(super) async fn transactions(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::StreamTransactionsRequest>(&body, &api.network)?;
    let opt_ins = OptIns::of(&request);
    let at = parse_at_version(&request)?;
    let from = parse_selector(&request, "from_ledger_state")?;
    let mut node_rounds = NodeRounds::new(&api);
    let from = match from {
        None => None,
        Some(from) => {
            let (version, first) = read(&api, move |index| {
                pinned(index, at, &[])?;
                let version = resolve_from(index, Some(from))?;
                let first = first_round(&index.store).map_err(unread)?;
                Ok((version, first))
            })
            .await?;
            match (version, first) {
                (None, Some(first)) => node_rounds.first_from(from, first).await?,
                (version, _) => version,
            }
        }
    };
    let request = Arc::new(request);
    let mut node_from = 1;
    let (page, told) = loop {
        let request = Arc::clone(&request);
        let page = read(&api, move |index| {
            page(index, &request, (at, from), node_from)
        })
        .await?;
        match told(&api, &mut node_rounds, opt_ins, &page.places).await {
            Ok(told) => break (page, told),
            // The node has pruned versions the index still marks: the page is looked for again
            // among those it has, which start later each time.
            Err(Stop::Pruned(first)) if first > node_from => node_from = first,
            Err(Stop::Pruned(first)) => return Err(not_told(Untold::Pruned(first))),
            Err(Stop::Refused(answer)) => return Err(answer),
        }
    };
    let next = told.cut.or(page.next);
    let mut answer = ok_page(Body {
        ledger_state: page.ledger_state,
        next_cursor: next.map(cursor_of),
        items: told.items,
    })?;
    // Going down, only a last page can miss any.
    if let Some(version) = page.kept_from
        && (page.ascending || next.is_none())
    {
        let headers = answer.headers_mut();
        headers.insert(HISTORY_FROM, HeaderValue::from(version));
    }
    Ok(answer)
}
