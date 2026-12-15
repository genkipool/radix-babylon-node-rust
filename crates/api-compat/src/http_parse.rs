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

/// A required address field, refused as the Gateway's validators refuse it: null or blank is
/// "empty" (blank is also not an address), an address of another network says so.
pub(super) fn parse_address(
    value: &Value,
    (field, path, words): AddressField,
    network: &NetworkDefinition,
) -> Result<(NodeId, String), Response> {
    let Some(address) = value.get(field) else {
        return Err(invalid(one(
            field,
            format!("Required property '{field}' not found in JSON."),
        )));
    };
    let empty = format!("'{words}' must not be empty.");
    let not_bech32 = format!("'{path}' must be a valid Bech32M-encoded RadixAddress.");
    let address = match address {
        Value::String(text) if text.trim().is_empty() => {
            return Err(invalid(vec![ValidationError {
                path: path.into(),
                errors: vec![empty, not_bech32],
            }]));
        }
        Value::String(text) => text,
        // The shape check lets only strings and null through.
        _ => return Err(invalid(one(path, empty))),
    };
    Ok((decode_address(address, path, network)?, address.to_owned()))
}

/// An address's node, refused as the Gateway's `RadixAddressValidator` refuses it (`path` both
/// where and what in its messages).
pub(super) fn decode_address(
    address: &str,
    path: &str,
    network: &NetworkDefinition,
) -> Result<NodeId, Response> {
    let not_bech32 = format!("'{path}' must be a valid Bech32M-encoded RadixAddress.");
    let Ok((_, bytes)) = AddressBech32Decoder::new(network).validate_and_decode(address) else {
        let elsewhere = [
            NetworkDefinition::mainnet(),
            NetworkDefinition::stokenet(),
            NetworkDefinition::simulator(),
        ]
        .iter()
        .any(|n| {
            AddressBech32Decoder::new(n)
                .validate_and_decode(address)
                .is_ok()
        });
        let message = if elsewhere {
            format!(
                "'{path}' doesn't belong to this network. Expected network Hrp suffix: {}",
                network.hrp_suffix
            )
        } else {
            not_bech32
        };
        return Err(invalid(one(path, message)));
    };
    let bad = || {
        invalid(one(
            path,
            format!("'{path}' must be a valid Bech32M-encoded RadixAddress."),
        ))
    };
    Ok(NodeId(bytes.try_into().map_err(|_| bad())?))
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
