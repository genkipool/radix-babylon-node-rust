//! The Gateway's metadata answer shapes.

use serde::Serialize;

use super::*;

/// `PublicKey` (`PublicKeyEcdsaSecp256k1`, `PublicKeyEddsaEd25519`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetadataPublicKey {
    pub key_type: &'static str,
    pub key_hex: String,
}

/// `PublicKeyHash` (`PublicKeyHashEcdsaSecp256k1`, `PublicKeyHashEddsaEd25519`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetadataPublicKeyHash {
    pub key_hash_type: &'static str,
    pub hash_hex: String,
}

/// `MetadataNonFungibleGlobalIdArrayValueAllOfValues`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetadataGlobalId {
    pub resource_address: String,
    pub non_fungible_id: String,
}

/// `MetadataTypedValue`: one shape per `MetadataValue` variant, told by `type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub enum MetadataTyped {
    String {
        value: String,
    },
    Bool {
        value: bool,
    },
    U8 {
        value: String,
    },
    U32 {
        value: String,
    },
    U64 {
        value: String,
    },
    I32 {
        value: String,
    },
    I64 {
        value: String,
    },
    Decimal {
        value: String,
    },
    GlobalAddress {
        value: String,
    },
    PublicKey {
        value: MetadataPublicKey,
    },
    NonFungibleGlobalId {
        resource_address: String,
        non_fungible_id: String,
    },
    NonFungibleLocalId {
        value: String,
    },
    Instant {
        value: String,
        unix_timestamp_seconds: String,
    },
    Url {
        value: String,
    },
    Origin {
        value: String,
    },
    PublicKeyHash {
        value: MetadataPublicKeyHash,
    },
    StringArray {
        values: Vec<String>,
    },
    BoolArray {
        values: Vec<bool>,
    },
    U8Array {
        value_hex: String,
    },
    U32Array {
        values: Vec<String>,
    },
    U64Array {
        values: Vec<String>,
    },
    I32Array {
        values: Vec<String>,
    },
    I64Array {
        values: Vec<String>,
    },
    DecimalArray {
        values: Vec<String>,
    },
    GlobalAddressArray {
        values: Vec<String>,
    },
    PublicKeyArray {
        values: Vec<MetadataPublicKey>,
    },
    NonFungibleGlobalIdArray {
        values: Vec<MetadataGlobalId>,
    },
    NonFungibleLocalIdArray {
        values: Vec<String>,
    },
    InstantArray {
        values: Vec<String>,
        values_unix_timestamp_seconds: Vec<String>,
    },
    UrlArray {
        values: Vec<String>,
    },
    OriginArray {
        values: Vec<String>,
    },
    PublicKeyHashArray {
        values: Vec<MetadataPublicKeyHash>,
    },
}

/// `EntityMetadataItemValue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntityMetadataItemValue {
    pub raw_hex: String,
    pub programmatic_json: serde_json::Value,
    pub typed: MetadataTyped,
}

/// `EntityMetadataItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntityMetadataItem {
    pub key: String,
    pub value: EntityMetadataItemValue,
    pub is_locked: bool,
    pub last_updated_at_state_version: u64,
}

/// `StateEntityMetadataPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EntityMetadataPageResponse {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<EntityMetadataItem>,
    pub address: String,
}

/// `EntityMetadataCollection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntityMetadataCollection {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<EntityMetadataItem>,
}
