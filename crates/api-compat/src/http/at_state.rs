//! Which ledger state an answer is given at: the top, or an earlier version the index holds a
//! ledger state for; and how an earlier one is refused.

use axum::response::Response;
use radix_common::types::NodeId;

use crate::at_ledger::At;
use crate::http::errors::{entity_not_found, internal, invalid, not_synced, one};
use crate::http::parse::resolve_at;
use crate::http::{ApiState, check_lag};
use crate::ledger::{ledger_state, ledger_state_at};
use crate::metadata::{Lookup, lookup};
use crate::model::LedgerState;

/// The entities a request asks about, with their addresses, in the order the Gateway looks
/// them up.
pub(super) type AskedEntities<'a> = &'a [(&'a NodeId, &'a str)];

/// The ledger state a request is answered at, and the index's top as it was read with it.
pub(super) struct Pinned {
    pub(super) state: LedgerState,
    pub(super) current: LedgerState,
}

/// The index's top.
pub(super) fn current_state(api: &ApiState) -> Result<LedgerState, Response> {
    match ledger_state(&api.store, &api.network.logical_name) {
        Ok(Some(state)) => Ok(state),
        Ok(None) => Err(not_synced()),
        Err(_) => Err(internal("the ledger state does not read")),
    }
}

/// The ledger state to answer at: the top (if the index is not too far behind) or an earlier
/// version the index holds a ledger state for (so never beyond the index: [`resolve_at`] refuses that). When it holds none, see [`refused`].
pub(super) fn pinned(
    api: &ApiState,
    at: Option<At>,
    asked: AskedEntities<'_>,
) -> Result<Pinned, Response> {
    let at_version = resolve_at(api, at)?;
    let current = current_state(api)?;
    let state = match at_version {
        None => {
            check_lag(api, "Read")?;
            current.clone()
        }
        Some(at) if at == current.state_version => current.clone(),
        Some(at) => ledger_state_at(&api.store, &api.network.logical_name, at)
            .map_err(|_| internal("the ledger state does not read"))?
            .ok_or_else(|| refused(api, asked, at, &current))?,
    };
    Ok(Pinned { state, current })
}

/// The refusal of an earlier version: the Gateway's "Entity not found" for the first of
/// `asked` that did not exist yet then, which needs no ledger state of then; else that the
/// version cannot be read.
pub(super) fn refused(
    api: &ApiState,
    asked: AskedEntities<'_>,
    at: u64,
    current: &LedgerState,
) -> Response {
    asked
        .iter()
        .find(|(entity, _)| matches!(lookup(&api.store, entity, at), Ok(Lookup::NotFound)))
        .map_or_else(
            || not_readable(at, current),
            |(_, address)| entity_not_found(address),
        )
}

/// That `at` cannot be read.
pub(super) fn not_readable(at: u64, current: &LedgerState) -> Response {
    let why = if at > current.state_version {
        format!(
            "state version {at} is not reached yet (the index is at {})",
            current.state_version
        )
    } else {
        format!(
            "state version {at} cannot be read here: the entity changed since, or the version is before the index's history (historical reads of changed entities are not available yet)"
        )
    };
    invalid(one("AtLedgerState", why))
}
