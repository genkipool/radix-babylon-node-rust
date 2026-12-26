//! A metadata entry's value as the Gateway writes it (`EntityMetadataItemValue`): `raw_hex`
//! (the `MetadataValue` SBOR, with its prefix), `programmatic_json` (the toolkit's
//! `ScryptoSborDecodeToStringRepresentation` without a schema) and `typed`
//! (`ScryptoSborUtils.DecodeToGatewayMetadataItemValue`: the value decoded as a
//! `MetadataValue` and each variant written in its own shape).

use radix_common::address::AddressBech32Encoder;
use radix_common::crypto::{PublicKey, PublicKeyHash};
use radix_common::data::scrypto::scrypto_decode;
use radix_common::prelude::{GlobalAddress, NonFungibleGlobalId};
use radix_engine_interface::object_modules::metadata::MetadataValue;

use crate::ledger::iso_millis;
use crate::model::{
    EntityMetadataItemValue, MetadataGlobalId, MetadataPublicKey, MetadataPublicKeyHash,
    MetadataTyped,
};
use crate::sbor_json::programmatic_json_schemaless;

/// The earliest and latest instants the Gateway writes as dates (`ClampDateTimeFormatter`):
/// 1583-01-01T00:00:00Z and 9999-12-31T23:59:59Z, in Unix seconds.
pub(crate) const INSTANT_MIN: i64 = -12_212_553_600;
pub(crate) const INSTANT_MAX: i64 = 253_402_300_799;

/// An instant as the Gateway writes it: to the second, clamped to the years 1583 to 9999.
#[must_use]
pub(crate) fn instant_text(seconds: i64) -> String {
    iso_millis(seconds.clamp(INSTANT_MIN, INSTANT_MAX) * 1000)
}

fn public_key(key: &PublicKey) -> MetadataPublicKey {
    match key {
        PublicKey::Secp256k1(k) => MetadataPublicKey {
            key_type: "EcdsaSecp256k1",
            key_hex: hex::encode(k.0),
        },
        PublicKey::Ed25519(k) => MetadataPublicKey {
            key_type: "EddsaEd25519",
            key_hex: hex::encode(k.0),
        },
    }
}

fn public_key_hash(hash: &PublicKeyHash) -> MetadataPublicKeyHash {
    match hash {
        PublicKeyHash::Secp256k1(h) => MetadataPublicKeyHash {
            key_hash_type: "EcdsaSecp256k1",
            hash_hex: hex::encode(h.0),
        },
        PublicKeyHash::Ed25519(h) => MetadataPublicKeyHash {
            key_hash_type: "EddsaEd25519",
            hash_hex: hex::encode(h.0),
        },
    }
}

fn address(address: &GlobalAddress, enc: &AddressBech32Encoder) -> Option<String> {
    enc.encode(address.as_node_id().as_bytes()).ok()
}

fn global_id(id: &NonFungibleGlobalId, enc: &AddressBech32Encoder) -> Option<MetadataGlobalId> {
    Some(MetadataGlobalId {
        resource_address: enc
            .encode(id.resource_address().as_node_id().as_bytes())
            .ok()?,
        non_fungible_id: id.local_id().to_string(),
    })
}

fn texts<T: ToString>(values: &[T]) -> Vec<String> {
    values.iter().map(ToString::to_string).collect()
}

/// A metadata value in the Gateway's `typed` shape; `None` when an address does not encode.
#[must_use]
pub(crate) fn typed(value: &MetadataValue, enc: &AddressBech32Encoder) -> Option<MetadataTyped> {
    use MetadataTyped as T;
    use MetadataValue as V;
    Some(match value {
        V::String(v) => T::String { value: v.clone() },
        V::Bool(v) => T::Bool { value: *v },
        V::U8(v) => T::U8 {
            value: v.to_string(),
        },
        V::U32(v) => T::U32 {
            value: v.to_string(),
        },
        V::U64(v) => T::U64 {
            value: v.to_string(),
        },
        V::I32(v) => T::I32 {
            value: v.to_string(),
        },
        V::I64(v) => T::I64 {
            value: v.to_string(),
        },
        V::Decimal(v) => T::Decimal {
            value: v.to_string(),
        },
        V::GlobalAddress(v) => T::GlobalAddress {
            value: address(v, enc)?,
        },
        V::PublicKey(v) => T::PublicKey {
            value: public_key(v),
        },
        V::NonFungibleGlobalId(v) => {
            let id = global_id(v, enc)?;
            T::NonFungibleGlobalId {
                resource_address: id.resource_address,
                non_fungible_id: id.non_fungible_id,
            }
        }
        V::NonFungibleLocalId(v) => T::NonFungibleLocalId {
            value: v.to_string(),
        },
        V::Instant(v) => T::Instant {
            value: instant_text(v.seconds_since_unix_epoch),
            unix_timestamp_seconds: v.seconds_since_unix_epoch.to_string(),
        },
        V::Url(v) => T::Url { value: v.0.clone() },
        V::Origin(v) => T::Origin { value: v.0.clone() },
        V::PublicKeyHash(v) => T::PublicKeyHash {
            value: public_key_hash(v),
        },
        _ => return typed_array(value, enc),
    })
}

/// The array variants of [`typed`].
fn typed_array(value: &MetadataValue, enc: &AddressBech32Encoder) -> Option<MetadataTyped> {
    use MetadataTyped as T;
    use MetadataValue as V;
    Some(match value {
        V::StringArray(v) => T::StringArray { values: v.clone() },
        V::BoolArray(v) => T::BoolArray { values: v.clone() },
        V::U8Array(v) => T::U8Array {
            value_hex: hex::encode(v),
        },
        V::U32Array(v) => T::U32Array { values: texts(v) },
        V::U64Array(v) => T::U64Array { values: texts(v) },
        V::I32Array(v) => T::I32Array { values: texts(v) },
        V::I64Array(v) => T::I64Array { values: texts(v) },
        V::DecimalArray(v) => T::DecimalArray { values: texts(v) },
        V::GlobalAddressArray(v) => T::GlobalAddressArray {
            values: v.iter().map(|a| address(a, enc)).collect::<Option<_>>()?,
        },
        V::PublicKeyArray(v) => T::PublicKeyArray {
            values: v.iter().map(public_key).collect(),
        },
        V::NonFungibleGlobalIdArray(v) => T::NonFungibleGlobalIdArray {
            values: v
                .iter()
                .map(|id| global_id(id, enc))
                .collect::<Option<_>>()?,
        },
        V::NonFungibleLocalIdArray(v) => T::NonFungibleLocalIdArray { values: texts(v) },
        V::InstantArray(v) => T::InstantArray {
            values: v
                .iter()
                .map(|i| instant_text(i.seconds_since_unix_epoch))
                .collect(),
            values_unix_timestamp_seconds: v
                .iter()
                .map(|i| i.seconds_since_unix_epoch.to_string())
                .collect(),
        },
        V::UrlArray(v) => T::UrlArray {
            values: v.iter().map(|u| u.0.clone()).collect(),
        },
        V::OriginArray(v) => T::OriginArray {
            values: v.iter().map(|o| o.0.clone()).collect(),
        },
        V::PublicKeyHashArray(v) => T::PublicKeyHashArray {
            values: v.iter().map(public_key_hash).collect(),
        },
        // The scalar variants are [`typed`]'s.
        _ => return None,
    })
}

/// A stored metadata value (`MetadataValue` SBOR with its prefix) as the Gateway writes it;
/// `None` when it is not a metadata value (the Gateway fails such a read).
#[must_use]
pub(crate) fn metadata_item_value(
    raw: &[u8],
    enc: &AddressBech32Encoder,
) -> Option<EntityMetadataItemValue> {
    let value: MetadataValue = scrypto_decode(raw).ok()?;
    Some(EntityMetadataItemValue {
        raw_hex: hex::encode(raw),
        programmatic_json: programmatic_json_schemaless(raw, enc)?,
        typed: typed(&value, enc)?,
    })
}

#[cfg(test)]
#[path = "metadata_value_tests.rs"]
mod tests;
