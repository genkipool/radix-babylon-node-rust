//! `/statistics/validators/uptime`'s handler: its request checked as the Gateway's
//! `ValidatorsUptimeRequestValidator` checks it, then read with [`crate::uptime`].

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use radix_common::types::NodeId;
use radixd_indexer::round_at;
use serde::Serialize;

use crate::http::ApiState;
use crate::http::at_state::pinned;
use crate::http::details::parse_addresses;
use crate::http::errors::{internal, invalid, one, unread};
use crate::http::node_rounds::NodeRounds;
use crate::http::node_stream::{Untold, not_told};
use crate::http::parse::{parse_at_version, parse_body, parse_selector};
use crate::http::reads::{Answer, Reading, ok_page, read};
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;
use crate::shapes;
use crate::uptime::{UptimeItem, uptime_between, uptime_from};

#[derive(Serialize)]
struct Body {
    ledger_state: LedgerState,
    validators: Items,
}

#[derive(Serialize)]
struct Items {
    items: Vec<UptimeItem>,
}

/// The proposals and active epochs of some validators.
pub(super) async fn validators_uptime(State(api): State<Arc<ApiState>>, body: Bytes) -> Answer {
    let request = parse_body::<shapes::ValidatorsUptimeRequest>(&body, &api.network)?;
    let at = parse_at_version(&request)?;
    let from = parse_selector(&request, "from_ledger_state")?;
    let asked = parse_addresses(&request, "validator_addresses", &api);
    let from = if from.is_some() {
        let mut node_rounds = NodeRounds::new(&api);
        let version = node_rounds
            .let_in(at, from)
            .await?
            .ok_or_else(|| not_counted("`from_ledger_state`"))?;
        epoch_of(&api, &mut node_rounds, version).await?
    } else {
        0
    };
    let body = read(&api, move |index| {
        let ledger_state = pinned(index, at, &[])?.state;
        let state = (ledger_state.state_version, ledger_state.epoch);
        let validators = items(index, &asked, from, state)?;
        Ok(Body {
            ledger_state,
            validators,
        })
    })
    .await?;
    ok_page(body)
}

/// The epoch `version` is in: the index tells it, or the node when it is older.
async fn epoch_of(
    api: &Arc<ApiState>,
    node_rounds: &mut NodeRounds<'_>,
    version: u64,
) -> Result<u64, Response> {
    let round = read(api, move |index| {
        round_at(&index.store, version).map_err(unread)
    })
    .await?;
    match round {
        Some((_, round)) => Ok(round.epoch),
        None => match node_rounds.epoch_of(version).await {
            Ok(Some(epoch)) => Ok(epoch),
            Ok(None) | Err(Untold::Pruned(_)) => Err(not_counted("`from_ledger_state`")),
            Err(why) => Err(not_told(why)),
        },
    }
}

/// Each entity there was at the ledger state (its version and epoch), once, by its address.
fn items(
    index: &Reading<'_>,
    asked: &[NodeId],
    from: u64,
    (version, epoch): (u64, u64),
) -> Result<Items, Response> {
    let known = uptime_from(&index.store).map_err(unread)?;
    let encoder = index.encoder();
    let mut items = BTreeMap::new();
    for entity in asked {
        if !matches!(
            lookup(&index.store, entity, version).map_err(unread)?,
            Lookup::Exists
        ) {
            continue;
        }
        let address = encoder
            .encode(entity.as_bytes())
            .map_err(|_| internal("an address does not encode"))?;
        let did = known
            .map(|known| uptime_between(&index.store, entity, (from, epoch), known))
            .transpose()
            .map_err(unread)?
            .flatten()
            .ok_or_else(|| not_counted(&address))?;
        items.insert(address.clone(), UptimeItem::new(address, did));
    }
    Ok(Items {
        items: items.into_values().collect(),
    })
}

/// That what `whose` takes is before the epochs the index has.
fn not_counted(whose: &str) -> Response {
    let why = format!(
        "{whose} takes validators' epochs from before this index's history: ask from a later `from_ledger_state`, about validators active since; only an index made from a node that keeps every receipt has them all"
    );
    invalid(one("FromLedgerState", why))
}
