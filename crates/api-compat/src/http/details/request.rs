//! `/state/entity/details`'s request: the addresses, explicit metadata keys and opt-ins, checked
//! as the Gateway's validators check them.

use std::collections::HashSet;

use axum::response::Response;
use radix_common::data::scrypto::scrypto_encode;
use radix_common::types::NodeId;
use serde_json::Value;

use crate::details_state::DetailsOptIns;
use crate::http::ApiState;
use crate::http::errors::internal;
use crate::http::parse::decode_address;

/// Explicit metadata keys: (name, its SBOR), each once in the order asked.
pub(in crate::http) type Keys = Vec<(String, Vec<u8>)>;

/// What the request asks for besides the addresses.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    pub(super) per_vault: bool,
    pub(super) include_ids: bool,
    pub(super) ancestors: bool,
    /// The explicit metadata keys, each once in the order asked: (name, its SBOR). `None`
    /// when none is asked (the Gateway then leaves `explicit_metadata` out).
    pub(super) explicit: Option<Keys>,
    pub(super) details: DetailsOptIns,
}

/// The addresses in `name`, as the request validation (see [`shapes`]) let them through: valid
/// ones of this network. Those that name no entity (see [`decode_address`]) are left
/// out, as the Gateway leaves them out of its answer.
pub(in crate::http) fn parse_addresses(value: &Value, name: &str, api: &ApiState) -> Vec<NodeId> {
    value
        .get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|text| decode_address(text, &api.network))
        .collect()
}

pub(in crate::http) fn opt_in(value: &Value, name: &str) -> bool {
    value
        .get("opt_ins")
        .and_then(|o| o.get(name))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `opt_ins.explicit_metadata`, as the request validation let it through (at most 20 keys,
/// none blank nor over 100 characters): each key once, in the order asked, with its SBOR;
/// `None` when none is asked.
pub(in crate::http) fn parse_explicit(value: &Value) -> Result<Option<Keys>, Response> {
    let keys = value
        .get("opt_ins")
        .and_then(|o| o.get("explicit_metadata"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for text in keys {
        if seen.insert(text) {
            let sbor = scrypto_encode(&text.to_owned())
                .map_err(|_| internal("a metadata key does not encode"))?;
            out.push((text.to_owned(), sbor));
        }
    }
    Ok((!out.is_empty()).then_some(out))
}
