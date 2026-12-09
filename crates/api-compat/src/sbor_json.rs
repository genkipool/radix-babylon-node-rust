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
