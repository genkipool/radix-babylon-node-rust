//! Request parsing as the Gateway's validators do it: body, addresses, `at_ledger_state`, paging.

use axum::response::Response;
use radix_common::address::{AddressBech32Decoder, AddressBech32Encoder};
use radix_common::crypto::Hash;
use radix_common::network::NetworkDefinition;
use radix_common::types::{EntityType, NodeId};
use radix_transactions::prelude::{
    IsTransactionHash, SubintentHash, TransactionHashBech32Decoder, TransactionHashBech32Encoder,
    TransactionIntentHash,
};
use radixd_index_store::Rows;
use serde_json::Value;

use crate::at_ledger::{self, At, Unresolved};
use crate::http::errors::{
    entity_not_found, internal, invalid, invalid_entity, not_synced, one, other_error, unread,
};
use crate::http::reads::Reading;
use crate::http::{ApiState, ValidationError, system_now_ms};
use crate::shapes;

/// The body as the Gateway reads and validates a `T` (see [`shapes`]): the model as JSON, or
/// its 400 with every ModelState error.
pub(super) fn parse_body<T: shapes::Shape>(
    body: &[u8],
    network: &NetworkDefinition,
) -> Result<Value, Response> {
    let cx = crate::validation::Context {
        hrp_suffix: &network.hrp_suffix,
        now_ms: system_now_ms(),
    };
    shapes::read::<T>(body, &cx).map_err(|refusals| {
        invalid(
            refusals
                .into_iter()
                .map(|(path, errors)| ValidationError { path, errors })
                .collect(),
        )
    })
}

/// An address field: its name in the JSON, its path in the Gateway's messages and its name in
/// words ("Resource Address").
pub(super) type AddressField = (&'static str, &'static str, &'static str);

pub(super) const ADDRESS: AddressField = ("address", "Address", "Address");

pub(super) const RESOURCE_ADDRESS: AddressField =
    ("resource_address", "ResourceAddress", "Resource Address");

pub(super) const VAULT_ADDRESS: AddressField = ("vault_address", "VaultAddress", "Vault Address");

/// A required address field, already checked by the request validation (see [`shapes`]): its
/// entity, or the Gateway's 404 where the text is no entity's address (see [`decode_address`]).
pub(super) fn parse_address(
    value: &Value,
    (field, _, _): AddressField,
    network: &NetworkDefinition,
) -> Result<(NodeId, String), Response> {
    let address = value.get(field).and_then(Value::as_str).unwrap_or_default();
    decode_address(address, network)
        .map(|node| (node, address.to_owned()))
        .ok_or_else(|| entity_not_found(address))
}

/// [`parse_address`], refused unless it names an entity of type `kind`.
pub(super) fn parse_typed(
    value: &Value,
    field: AddressField,
    kind: EntityType,
    api: &ApiState,
) -> Result<(NodeId, String), Response> {
    let (node, address) = parse_address(value, field, &api.network)?;
    if node.entity_type() != Some(kind) {
        return Err(invalid_entity(&address));
    }
    Ok((node, address))
}

/// The entity an address names. The Gateway finds an entity by its address's exact text, so
/// what the request validation lets through (Bech32m with this network's HRP suffix) but is
/// not an entity's canonical address names nothing: an HRP of another kind or of none, an
/// entity byte of another kind, upper case. Data that is not 30 bytes names nothing either (the
/// Gateway fails with a 500 there; see docs/OFFICIAL-ISSUES.md).
pub(super) fn decode_address(address: &str, network: &NetworkDefinition) -> Option<NodeId> {
    let (_, bytes) = AddressBech32Decoder::new(network)
        .validate_and_decode(address)
        .ok()?;
    let node = NodeId(bytes.try_into().ok()?);
    let canonical = AddressBech32Encoder::new(network)
        .encode(node.as_bytes())
        .ok()?;
    (canonical == address).then_some(node)
}

/// The transaction or subintent (`H`) a request's hash names. The Gateway finds it by its hash's
/// exact text too: another address of the network, or the hash in upper case, names none.
fn decode_hash<H: IsTransactionHash>(asked: &str, network: &NetworkDefinition) -> Option<H> {
    let hash: H = TransactionHashBech32Decoder::new(network)
        .validate_and_decode(asked)
        .ok()?;
    let canonical = TransactionHashBech32Encoder::new(network)
        .encode(&hash)
        .ok()?;
    (canonical == asked).then_some(hash)
}

/// The intent a request's `intent_hash` names (see [`decode_hash`]).
pub(super) fn decode_intent(asked: &str, network: &NetworkDefinition) -> Option<Hash> {
    decode_hash::<TransactionIntentHash>(asked, network).map(|intent| intent.0)
}

/// The subintent a request's `subintent_hash` names (see [`decode_hash`]).
pub(super) fn asked_subintent(asked: &str, network: &NetworkDefinition) -> Option<Hash> {
    decode_hash::<SubintentHash>(asked, network).map(|subintent| subintent.0)
}

/// `at_ledger_state` as the request validation (see [`shapes`]) let it through: absent or null
/// for the top, else exactly one selector, taken in the Gateway's order
/// (`LedgerStateQuerier.GetLedgerState`): a `state_version` above 0, an epoch above 0 (with a
/// round above 0), or a timestamp not in the future. The validation refuses every other
/// selector first; one that still gets here is refused, never read as "the top".
pub(super) fn parse_at_version(value: &Value) -> Result<Option<At>, Response> {
    parse_selector(value, "at_ledger_state")
}

/// The ledger state selector under `name`, read as [`parse_at_version`] reads its own.
pub(super) fn parse_selector(value: &Value, name: &str) -> Result<Option<At>, Response> {
    let Some(selector) = value.get(name).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let positive = |k: &str| selector.get(k).and_then(Value::as_u64).filter(|&n| n > 0);
    let timestamp = selector
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(crate::newtonsoft::date_ms);
    let at = match (
        positive("state_version"),
        positive("epoch"),
        positive("round"),
    ) {
        (Some(version), _, _) => At::Version(version),
        (None, Some(epoch), Some(round)) => At::EpochRound(epoch, round),
        (None, Some(epoch), None) => At::Epoch(epoch),
        (None, None, _) => match timestamp {
            Some(ms) => At::Timestamp(ms),
            None => return Err(internal("an unchecked ledger state selector")),
        },
    };
    Ok(Some(at))
}

/// The version an `at_ledger_state` selector names (`None`: the top), read from the index's
/// rounds; refused as the Gateway refuses it, or, before the rounds the index keeps, as any
/// version before its history.
pub(super) fn resolve_at(api: &Reading<'_>, at: Option<At>) -> Result<Option<u64>, Response> {
    let Some(at) = at else {
        return Ok(None);
    };
    let cursor = api.store.cursor().map_err(unread)?;
    let tip = cursor.ok_or_else(not_synced)?;
    at_ledger::resolve(&api.store, at, tip)
        .map(Some)
        .map_err(refused_selector)
}

/// The first version `from_ledger_state` lets in (`None`: every one the index holds).
pub(super) fn resolve_from(api: &Reading<'_>, from: Option<At>) -> Result<Option<u64>, Response> {
    let Some(from) = from else {
        return Ok(None);
    };
    let tip = api.store.cursor().map_err(unread)?.ok_or_else(not_synced)?;
    at_ledger::resolve_from(&api.store, from, tip).map_err(refused_selector)
}

fn refused_selector(why: Unresolved) -> Response {
    match why {
        Unresolved::Gateway(text) => other_error(text),
        Unresolved::BeforeHistory(text) => invalid(one("AtLedgerState", text)),
        Unresolved::NoRounds => not_synced(),
        Unresolved::Unread => internal("the index's rounds do not read"),
    }
}

/// `cursor` and `at_ledger_state`, as the request validation let them through (a cursor is
/// Base64 text and comes with a state version).
///
/// `limit_per_page` is read here too: every page route refuses one at 0 or below, though only
/// the ids page reads it (the others hold 100 items whatever it asks, as the Gateway's).
pub(super) fn parse_paging(value: &Value) -> Result<(Option<String>, Option<At>), Response> {
    // An empty cursor needs no case here: every page reads one as its first page, as the
    // Gateway does.
    let cursor = value
        .get("cursor")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok((cursor, parse_at_version(value)?))
}

/// `aggregation_level`, as read and validated (its enum's number): `Vault` (2) or else `Global`
/// (the default, and what `/state/entity/details`, which does not validate it, makes of any
/// other number).
pub(super) fn parse_level(value: &Value) -> bool {
    value.get("aggregation_level").and_then(Value::as_i64) == Some(2)
}
