//! `/state/entity/details`'s request: the addresses, explicit metadata keys and opt-ins, checked
//! as the Gateway's validators check them.

use super::*;

/// The Gateway's `StateEntityDetailsMaxPageSize` and `ExplicitMetadataMaxItems`.
const MAX_ADDRESSES: usize = 20;
const MAX_EXPLICIT_KEYS: usize = 20;
/// The longest explicit metadata key, in characters.
const MAX_KEY_LENGTH: usize = 100;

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

/// `addresses`: 1 to 20, each a valid address of this network; those that name no entity (see
/// [`decode_address`]) are left out, as the Gateway leaves them out of its answer.
pub(super) fn parse_addresses(value: &Value, api: &ApiState) -> Result<Vec<NodeId>, Response> {
    let empty = || invalid(one("Addresses", "'Addresses' must not be empty."));
    let Some(list) = value.get("addresses").and_then(Value::as_array) else {
        return Err(empty());
    };
    if list.is_empty() {
        return Err(empty());
    }
    if list.len() > MAX_ADDRESSES {
        return Err(invalid(one(
            "Addresses.Count",
            format!("'Addresses Count' must be less than or equal to '{MAX_ADDRESSES}'."),
        )));
    }
    let mut errors = Vec::new();
    let mut nodes = Vec::new();
    for (i, address) in list.iter().enumerate() {
        let path = format!("Addresses[{i}]");
        match address.as_str() {
            None => errors.push(ValidationError {
                path,
                errors: vec!["'Addresses' must not be empty.".into()],
            }),
            Some(text) => nodes.extend(decode_address(text, &api.network)),
        }
    }
    if errors.is_empty() {
        Ok(nodes)
    } else {
        Err(invalid(errors))
    }
}

pub(super) fn opt_in(value: &Value, name: &str) -> bool {
    value
        .get("opt_ins")
        .and_then(|o| o.get(name))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `opt_ins.explicit_metadata`: at most 20 keys, none blank nor over 100 characters.
pub(in crate::http) fn parse_explicit(value: &Value) -> Result<Option<Keys>, Response> {
    let Some(keys) = value
        .get("opt_ins")
        .and_then(|o| o.get("explicit_metadata"))
        .and_then(Value::as_array)
    else {
        return Ok(None);
    };
    if keys.len() > MAX_EXPLICIT_KEYS {
        return Err(invalid(one(
            "OptIns.ExplicitMetadata",
            format!("Maximum {MAX_EXPLICIT_KEYS} explicit metadata properties are allowed."),
        )));
    }
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, key) in keys.iter().enumerate() {
        let path = format!("OptIns.ExplicitMetadata[{i}]");
        let text = key.as_str().unwrap_or_default();
        if text.trim().is_empty() {
            errors.push(ValidationError {
                path,
                errors: vec!["'Explicit Metadata' must not be empty.".into()],
            });
            continue;
        }
        let length = text.encode_utf16().count();
        if length > MAX_KEY_LENGTH {
            errors.push(ValidationError {
                path,
                errors: vec![format!(
                    "The length of 'Explicit Metadata' must be {MAX_KEY_LENGTH} characters or \
                     fewer. You entered {length} characters."
                )],
            });
            continue;
        }
        if seen.insert(text.to_owned()) {
            let sbor = scrypto_encode(&text.to_owned())
                .map_err(|_| internal("a metadata key does not encode"))?;
            out.push((text.to_owned(), sbor));
        }
    }
    if !errors.is_empty() {
        return Err(invalid(errors));
    }
    Ok(if keys.is_empty() { None } else { Some(out) })
}
