//! SBOR values as the Gateway writes them: `raw_hex` and `programmatic_json`. The Gateway gets
//! the JSON from the Radix Engine Toolkit (`ScryptoSborUtils.DataToProgrammaticJson`), which
//! checks the payload against the schema and serializes it in sbor's `Programmatic` mode with
//! the type's names; this does the same with sbor itself. One difference with sbor 1.4: the
//! toolkit does not name an array's element type (`element_name`), so it is taken out.

use radix_common::address::AddressBech32Encoder;
use radix_common::data::scrypto::{
    SCRYPTO_SBOR_V1_MAX_DEPTH, ScryptoCustomExtension, ScryptoRawPayload,
    ScryptoValueDisplayContext, VersionedScryptoSchema,
};
use radix_common::prelude::ContextualSerialize;
use radix_common::prelude::LocalTypeId;
use sbor::representations::{SerializationMode, SerializationParameters};
use sbor::validate_payload_against_schema;

/// `payload` (SBOR with its prefix) as programmatic JSON of type `type_id` in `schema`;
/// `None` when it is not valid SBOR of that type.
#[must_use]
pub fn programmatic_json(
    payload: &[u8],
    schema: &VersionedScryptoSchema,
    type_id: LocalTypeId,
    encoder: &AddressBech32Encoder,
) -> Option<serde_json::Value> {
    let mut json = programmatic_json_named(payload, schema, type_id, encoder)?;
    unname_elements(&mut json);
    Some(json)
}

/// As [`programmatic_json`], with each array's `element_name` kept, as the Gateway writes a
/// component's state.
#[must_use]
pub fn programmatic_json_named(
    payload: &[u8],
    schema: &VersionedScryptoSchema,
    type_id: LocalTypeId,
    encoder: &AddressBech32Encoder,
) -> Option<serde_json::Value> {
    let schema = schema.v1();
    validate_payload_against_schema::<ScryptoCustomExtension, _>(
        payload,
        schema,
        type_id,
        &(),
        SCRYPTO_SBOR_V1_MAX_DEPTH,
    )
    .ok()?;
    let raw = ScryptoRawPayload::new_from_valid_slice_with_checks(payload)?;
    serde_json::to_value(raw.serializable(SerializationParameters::WithSchema {
        mode: SerializationMode::Programmatic,
        custom_context: ScryptoValueDisplayContext::with_optional_bech32(Some(encoder)),
        schema,
        type_id,
        depth_limit: SCRYPTO_SBOR_V1_MAX_DEPTH,
    }))
    .ok()
}

/// `payload` (SBOR with its prefix) as programmatic JSON without a schema, as the toolkit
/// writes a value it is given no schema for (no type or field names); `None` when it is not
/// valid Scrypto SBOR.
#[must_use]
pub fn programmatic_json_schemaless(
    payload: &[u8],
    encoder: &AddressBech32Encoder,
) -> Option<serde_json::Value> {
    let raw = ScryptoRawPayload::new_from_valid_slice_with_checks(payload)?;
    serde_json::to_value(raw.serializable(SerializationParameters::Schemaless {
        mode: SerializationMode::Programmatic,
        custom_context: ScryptoValueDisplayContext::with_optional_bech32(Some(encoder)),
        depth_limit: SCRYPTO_SBOR_V1_MAX_DEPTH,
    }))
    .ok()
}

/// Takes `element_name` out of every array in `json`.
fn unname_elements(json: &mut serde_json::Value) {
    match json {
        serde_json::Value::Object(fields) => {
            if fields.get("kind").and_then(serde_json::Value::as_str) == Some("Array") {
                fields.remove("element_name");
            }
            fields.values_mut().for_each(unname_elements);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(unname_elements),
        _ => {}
    }
}

#[cfg(test)]
#[path = "sbor_json_tests.rs"]
mod tests;

/// A `key_json` as the Gateway reads it (the model this crate's `newtonsoft` module gives, with
/// the C# SDK's names and conversions), encoded to SBOR as the toolkit's
/// `ScryptoSborEncodeStringRepresentation` does: the model's JSON read as its
/// `ProgrammaticScryptoValue`, refused when its addresses name more than one network, and
/// `scrypto_encode`d. `None` where the toolkit fails, which the Gateway takes as no key.
#[must_use]
pub fn encode_programmatic(model: &serde_json::Value) -> Option<Vec<u8>> {
    let mut networks = std::collections::BTreeSet::new();
    let value = programmatic::value(model, &mut networks)?;
    if networks.len() > 1 {
        return None;
    }
    radix_common::data::scrypto::scrypto_encode(&value).ok()
}

/// The toolkit's `sbor-json` (`ProgrammaticScryptoValue` and its serde reading), over the JSON
/// the C# SDK writes for the model.
mod programmatic {
    use crate::newtonsoft::BASE_MARK;
    use radix_common::address::AddressBech32Decoder;
    use radix_common::data::scrypto::model::{NonFungibleLocalId, Own, Reference};
    use radix_common::data::scrypto::{ScryptoCustomValue, ScryptoCustomValueKind, ScryptoValue};
    use radix_common::math::{Decimal, PreciseDecimal};
    use radix_common::network::NetworkDefinition;
    use radix_common::types::NodeId;
    use sbor::ValueKind;
    use serde_json::{Map, Value};
    use std::collections::BTreeSet;
    use std::str::FromStr;

    pub(super) fn value(json: &Value, networks: &mut BTreeSet<u8>) -> Option<ScryptoValue> {
        let object = json.as_object()?;
        if object.contains_key(BASE_MARK) {
            return None;
        }
        let text = |name: &str| object.get(name).and_then(Value::as_str);
        let list = |name: &str, networks: &mut BTreeSet<u8>| -> Option<Vec<ScryptoValue>> {
            object
                .get(name)?
                .as_array()?
                .iter()
                .map(|item| value(item, networks))
                .collect()
        };
        Some(match text("kind")? {
            // The C# `bool` is false unless given.
            "Bool" => ScryptoValue::Bool {
                value: object.get("value").map_or(Some(false), Value::as_bool)?,
            },
            "I8" | "I16" | "I32" | "I64" | "I128" | "U8" | "U16" | "U32" | "U64" | "U128" => {
                integer(text("kind")?, text("value")?)?
            }
            "String" => ScryptoValue::String {
                value: text("value")?.to_owned(),
            },
            "Enum" => ScryptoValue::Enum {
                discriminator: discriminator(object.get("variant_id")?)?,
                fields: list("fields", networks)?,
            },
            "Array" => ScryptoValue::Array {
                element_value_kind: kind(object.get("element_kind")?)?,
                elements: list("elements", networks)?,
            },
            "Tuple" => ScryptoValue::Tuple {
                fields: list("fields", networks)?,
            },
            "Map" => ScryptoValue::Map {
                key_value_kind: kind(object.get("key_kind")?)?,
                value_value_kind: kind(object.get("value_kind")?)?,
                entries: object
                    .get("entries")?
                    .as_array()?
                    .iter()
                    .map(|entry| {
                        let entry: &Map<String, Value> = entry.as_object()?;
                        Some((
                            value(entry.get("key")?, networks)?,
                            value(entry.get("value")?, networks)?,
                        ))
                    })
                    .collect::<Option<_>>()?,
            },
            "Reference" => ScryptoValue::Custom {
                value: ScryptoCustomValue::Reference(Reference(node_id(text("value")?, networks)?)),
            },
            "Own" => ScryptoValue::Custom {
                value: ScryptoCustomValue::Own(Own(node_id(text("value")?, networks)?)),
            },
            "Decimal" => ScryptoValue::Custom {
                value: ScryptoCustomValue::Decimal(Decimal::from_str(text("value")?).ok()?),
            },
            "PreciseDecimal" => ScryptoValue::Custom {
                value: ScryptoCustomValue::PreciseDecimal(
                    PreciseDecimal::from_str(text("value")?).ok()?,
                ),
            },
            "NonFungibleLocalId" => ScryptoValue::Custom {
                value: ScryptoCustomValue::NonFungibleLocalId(
                    NonFungibleLocalId::from_str(text("value")?).ok()?,
                ),
            },
            "Bytes" => ScryptoValue::Array {
                element_value_kind: kind(object.get("element_kind")?)?,
                elements: hex::decode(text("hex")?)
                    .ok()?
                    .into_iter()
                    .map(|value| ScryptoValue::U8 { value })
                    .collect(),
            },
            _ => return None,
        })
    }

    /// An integer kind's value from its text (`DisplayFromStr`).
    fn integer(kind: &str, text: &str) -> Option<ScryptoValue> {
        Some(match kind {
            "I8" => ScryptoValue::I8 {
                value: text.parse().ok()?,
            },
            "I16" => ScryptoValue::I16 {
                value: text.parse().ok()?,
            },
            "I32" => ScryptoValue::I32 {
                value: text.parse().ok()?,
            },
            "I64" => ScryptoValue::I64 {
                value: text.parse().ok()?,
            },
            "I128" => ScryptoValue::I128 {
                value: text.parse().ok()?,
            },
            "U8" => ScryptoValue::U8 {
                value: text.parse().ok()?,
            },
            "U16" => ScryptoValue::U16 {
                value: text.parse().ok()?,
            },
            "U32" => ScryptoValue::U32 {
                value: text.parse().ok()?,
            },
            "U64" => ScryptoValue::U64 {
                value: text.parse().ok()?,
            },
            "U128" => ScryptoValue::U128 {
                value: text.parse().ok()?,
            },
            _ => return None,
        })
    }

    /// `deserialize_enum_discriminator`: a number or text naming a `u8`.
    fn discriminator(json: &Value) -> Option<u8> {
        match json {
            Value::Number(n) => n.as_u64().and_then(|v| u8::try_from(v).ok()),
            Value::String(s) => u8::from_str(s).ok(),
            _ => None,
        }
    }

    /// `ProgrammaticScryptoValueKind` (no `Bytes` there).
    fn kind(json: &Value) -> Option<ValueKind<ScryptoCustomValueKind>> {
        Some(match json.as_str()? {
            "Bool" => ValueKind::Bool,
            "I8" => ValueKind::I8,
            "I16" => ValueKind::I16,
            "I32" => ValueKind::I32,
            "I64" => ValueKind::I64,
            "I128" => ValueKind::I128,
            "U8" => ValueKind::U8,
            "U16" => ValueKind::U16,
            "U32" => ValueKind::U32,
            "U64" => ValueKind::U64,
            "U128" => ValueKind::U128,
            "String" => ValueKind::String,
            "Enum" => ValueKind::Enum,
            "Array" => ValueKind::Array,
            "Tuple" => ValueKind::Tuple,
            "Map" => ValueKind::Map,
            "Reference" => ValueKind::Custom(ScryptoCustomValueKind::Reference),
            "Own" => ValueKind::Custom(ScryptoCustomValueKind::Own),
            "Decimal" => ValueKind::Custom(ScryptoCustomValueKind::Decimal),
            "PreciseDecimal" => ValueKind::Custom(ScryptoCustomValueKind::PreciseDecimal),
            "NonFungibleLocalId" => ValueKind::Custom(ScryptoCustomValueKind::NonFungibleLocalId),
            _ => return None,
        })
    }

    /// `SerializableNodeId::from_str`: the network from the address's HRP, then the address
    /// decoded for that network; the network noted for the mismatch check.
    fn node_id(address: &str, networks: &mut BTreeSet<u8>) -> Option<NodeId> {
        let network = network_from_hrp(&address[..address.rfind('1')?].to_lowercase())?;
        let definition = NetworkDefinition {
            id: network,
            logical_name: String::new().into(),
            hrp_suffix: match network {
                0x01 => "rdx".into(),
                0xF0 => "loc".into(),
                0xF1 => "test".into(),
                0xF2 => "sim".into(),
                n => format!("tdx_{n:x}_").into(),
            },
        };
        let (_, bytes) = AddressBech32Decoder::new(&definition)
            .validate_and_decode(address)
            .ok()?;
        let id = NodeId(bytes.try_into().ok()?);
        networks.insert(network);
        Some(id)
    }

    /// `network_id_from_hrp`: the suffix `_(sim|loc|rdx|test|tdx_<1–2 hex digits>_)` ending
    /// the HRP, its leftmost match.
    fn network_from_hrp(hrp: &str) -> Option<u8> {
        let ends = |rest: &str| -> Option<u8> {
            match rest {
                "rdx" => Some(0x01),
                "loc" => Some(0xF0),
                "test" => Some(0xF1),
                "sim" => Some(0xF2),
                _ => {
                    let digits = rest.strip_prefix("tdx_")?.strip_suffix('_')?;
                    if (1..=2).contains(&digits.len())
                        && digits.chars().all(|c| c.is_ascii_hexdigit())
                    {
                        u8::from_str_radix(digits, 16).ok()
                    } else {
                        None
                    }
                }
            }
        };
        hrp.match_indices('_')
            .find_map(|(at, _)| ends(&hrp[at + 1..]))
    }
}
