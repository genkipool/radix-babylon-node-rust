//! Request parsing as the Gateway's validators do it: body, addresses, `at_ledger_state`, paging.

use super::*;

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

/// `at_ledger_state`: absent or null for the top, else the selector the request validation let
/// through, taken in the Gateway's order (`LedgerStateQuerier.GetLedgerState`): a
/// `state_version` above 0, an epoch and round, an epoch, or a timestamp. A version that is not
/// a whole number, is 0 or below, or does not fit, is refused, never read as "the top".
pub(super) fn parse_at_version(value: &Value) -> Result<Option<At>, Response> {
    let selector = match value.get("at_ledger_state") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(selector)) => selector,
        Some(_) => {
            return Err(invalid(one(
                "at_ledger_state",
                "The JSON value could not be converted to LedgerStateSelector.",
            )));
        }
    };
    let given = |k: &str| selector.get(k).filter(|v| !v.is_null());
    let positive = |k: &str| given(k).and_then(Value::as_u64).filter(|&n| n > 0);
    if given("state_version").is_none() {
        match (positive("epoch"), positive("round"), given("timestamp")) {
            (Some(epoch), Some(round), _) => return Ok(Some(At::EpochRound(epoch, round))),
            (Some(epoch), None, _) => return Ok(Some(At::Epoch(epoch))),
            (None, _, Some(Value::String(text))) => {
                return match crate::newtonsoft::date_ms(text) {
                    Some(ms) => Ok(Some(At::Timestamp(ms))),
                    None => Err(invalid(one(
                        "at_ledger_state.timestamp",
                        "The JSON value could not be converted to System.Nullable`1[System.DateTime].",
                    ))),
                };
            }
            _ => {}
        }
    }
    match selector.get("state_version") {
        None | Some(Value::Null) => Err(invalid(one(
            "AtLedgerState",
            "The property was not either (A) missing; (B) with only a State Version; (C) with \
             only a Timestamp; (D) with only an Epoch; or (E) with only an Epoch and Round",
        ))),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(v) if v > 0 => Ok(u64::try_from(v).ok().map(At::Version)),
            Some(_) => Err(invalid(one(
                "AtLedgerState.StateVersion",
                "'State Version' must be greater than '0'.",
            ))),
            None => Err(invalid(one(
                "at_ledger_state.state_version",
                "The JSON value could not be converted to System.Int64.",
            ))),
        },
        Some(_) => Err(invalid(one(
            "at_ledger_state.state_version",
            "The JSON value could not be converted to System.Int64.",
        ))),
    }
}

/// The version an `at_ledger_state` selector names (`None`: the top), read from the index's
/// rounds; refused as the Gateway refuses it, or, before the rounds the index keeps, as any
/// version before its history.
pub(super) fn resolve_at(api: &ApiState, at: Option<At>) -> Result<Option<u64>, Response> {
    let Some(at) = at else {
        return Ok(None);
    };
    let tip = match api.store.cursor() {
        Ok(Some(tip)) => tip,
        Ok(None) => return Err(not_synced()),
        Err(_) => return Err(internal("the index does not read")),
    };
    match at_ledger::resolve(&api.store, at, tip) {
        Ok(version) => Ok(Some(version)),
        Err(Unresolved::Gateway(text)) => Err(other_error(text)),
        Err(Unresolved::BeforeHistory(text)) => Err(invalid(one("AtLedgerState", text))),
        Err(Unresolved::NoRounds) => Err(not_synced()),
        Err(Unresolved::Store(_) | Unresolved::BadRound) => {
            Err(internal("the index's rounds do not read"))
        }
    }
}

/// `cursor` and `at_ledger_state.state_version`; the Gateway wants the version with a cursor.
///
/// `limit_per_page` is checked here too: every page route refuses one at 0 or below, though
/// only the ids page reads it (the others hold 100 items whatever it asks, as the Gateway's).
pub(super) fn parse_paging(value: &Value) -> Result<(Option<String>, Option<At>), Response> {
    parse_limit(value)?;
    let cursor = match value.get("cursor") {
        // An empty cursor is no cursor, as at the Gateway.
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if c.is_empty() => None,
        Some(Value::String(c)) => Some(c.clone()),
        Some(_) => {
            return Err(invalid(one(
                "Cursor",
                "'Cursor' must be Base64-encoded value.",
            )));
        }
    };
    let at_version = parse_at_version(value)?;
    if cursor.is_some() && at_version.is_none() {
        return Err(invalid(one(
            "AtLedgerState",
            "AtLedgerState.StateVersion is required if cursor is provided",
        )));
    }
    Ok((cursor, at_version))
}

/// `aggregation_level`, as read and validated (its enum's number): `Vault` (2) or else `Global`
/// (the default, and what `/state/entity/details`, which does not validate it, makes of any
/// other number).
pub(super) fn parse_level(value: &Value) -> bool {
    value.get("aggregation_level").and_then(Value::as_i64) == Some(2)
}
