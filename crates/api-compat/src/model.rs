//! The Gateway's answer shapes, field for field and in the Gateway's field order
//! (`RadixDlt.NetworkGateway.GatewayApi` generated models). Optional fields the Gateway leaves
//! out when empty are left out here too.

use serde::Serialize;

/// The ledger state an answer was read at (`LedgerState`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerState {
    pub network: String,
    pub state_version: u64,
    pub proposer_round_timestamp: String,
    pub epoch: u64,
    pub round: u64,
}

/// `StateEntityFungiblesPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FungiblesPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<FungibleItem>,
    pub address: String,
}

/// `FungibleResourcesCollectionItem`, by aggregation level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "aggregation_level")]
pub enum FungibleItem {
    /// `FungibleResourcesCollectionItemGloballyAggregated`.
    Global {
        resource_address: String,
        amount: String,
        last_updated_at_state_version: u64,
    },
    /// `FungibleResourcesCollectionItemVaultAggregated`.
    Vault {
        resource_address: String,
        vaults: VaultsPage,
    },
}

/// `FungibleResourcesCollectionItemVaultAggregatedVault`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultsPage {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<VaultItem>,
}

/// `StateEntityFungibleResourceVaultsPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FungibleVaultsPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<VaultItem>,
    pub address: String,
    pub resource_address: String,
}

/// `FungibleResourcesCollectionItemVaultAggregatedVaultItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultItem {
    pub vault_address: String,
    pub amount: String,
    pub last_updated_at_state_version: u64,
}

/// `StateEntityNonFungiblesPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungiblesPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<NonFungibleItem>,
    pub address: String,
}

/// `NonFungibleResourcesCollectionItem`, by aggregation level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "aggregation_level")]
pub enum NonFungibleItem {
    /// `NonFungibleResourcesCollectionItemGloballyAggregated`: `amount` is a count of ids.
    Global {
        resource_address: String,
        amount: u64,
        last_updated_at_state_version: u64,
    },
    /// `NonFungibleResourcesCollectionItemVaultAggregated`.
    Vault {
        resource_address: String,
        vaults: NonFungibleVaultsPage,
    },
}

/// `StateEntityNonFungibleResourceVaultsPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleResourceVaultsPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<NonFungibleVaultItem>,
    pub address: String,
    pub resource_address: String,
}

/// `StateEntityNonFungibleIdsPageResponse`: one vault's ids, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleIdsPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<String>,
    pub address: String,
    pub resource_address: String,
}

/// `NonFungibleResourcesCollectionItemVaultAggregatedVault`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleVaultsPage {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<NonFungibleVaultItem>,
}

/// `NonFungibleResourcesCollectionItemVaultAggregatedVaultItem`: `total_count` is the vault's
/// count of ids; `items` (the ids, newest first) only with `non_fungible_include_nfids`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleVaultItem {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<String>>,
    pub vault_address: String,
    pub last_updated_at_state_version: u64,
}

/// `ScryptoSborValue`: a payload's hex and its programmatic JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScryptoSborValue {
    pub raw_hex: String,
    pub programmatic_json: serde_json::Value,
}

/// `StateNonFungibleDetailsResponseItem`: one id's data, or that it was burned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleDataItem {
    pub is_burned: bool,
    pub non_fungible_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<ScryptoSborValue>,
    pub last_updated_at_state_version: u64,
}

/// `StateNonFungibleDataResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleDataResponse {
    pub ledger_state: LedgerState,
    pub resource_address: String,
    pub non_fungible_id_type: &'static str,
    pub non_fungible_ids: Vec<NonFungibleDataItem>,
}

/// `StateNonFungibleLocationResponseItem`: where one id is, or that it was burned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleLocationItem {
    pub non_fungible_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owning_vault_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owning_vault_parent_ancestor_address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owning_vault_global_ancestor_address: Option<String>,
    pub is_burned: bool,
    pub last_updated_at_state_version: u64,
}

/// `StateNonFungibleLocationResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleLocationPage {
    pub ledger_state: LedgerState,
    pub resource_address: String,
    pub non_fungible_ids: Vec<NonFungibleLocationItem>,
}

/// `StateNonFungibleIdsResponse`: a resource's ids in mint order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleIdsResponse {
    pub ledger_state: LedgerState,
    pub resource_address: String,
    pub non_fungible_ids: NonFungibleIdsCollection,
}

/// `NonFungibleIdsCollection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NonFungibleIdsCollection {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<String>,
}

/// `StateKeyValueStoreKeysResponseItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyValueStoreKeyItem {
    pub key: ScryptoSborValue,
    pub last_updated_at_state_version: u64,
}

/// `StateKeyValueStoreKeysResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyValueStoreKeysResponse {
    pub ledger_state: LedgerState,
    pub key_value_store_address: String,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<KeyValueStoreKeyItem>,
}

/// `StateKeyValueStoreDataResponseItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyValueStoreDataItem {
    pub key: ScryptoSborValue,
    pub value: ScryptoSborValue,
    pub last_updated_at_state_version: u64,
    pub is_locked: bool,
}

/// `StateKeyValueStoreDataResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyValueStoreDataResponse {
    pub ledger_state: LedgerState,
    pub key_value_store_address: String,
    pub entries: Vec<KeyValueStoreDataItem>,
}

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
pub struct EntityMetadataPageResponse {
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

/// `FungibleResourcesCollection` and `NonFungibleResourcesCollection`: the items are the
/// pages' items, each with the resource's `explicit_metadata` when asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourcesCollection {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<serde_json::Value>,
}

/// `StateEntityDetailsResponseItemAncestorIdentities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AncestorIdentities {
    pub parent_address: String,
    pub owner_address: String,
    pub global_address: String,
}

/// `StateEntityDetailsResponseItem`. `details` is one of the `StateEntityDetailsResponse*Details`
/// shapes, told by its `type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StateEntityDetailsItem {
    pub address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fungible_resources: Option<ResourcesCollection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub non_fungible_resources: Option<ResourcesCollection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ancestor_identities: Option<AncestorIdentities>,
    pub metadata: EntityMetadataCollection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explicit_metadata: Option<EntityMetadataCollection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

/// `StateEntityDetailsResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StateEntityDetailsResponse {
    pub ledger_state: LedgerState,
    pub items: Vec<StateEntityDetailsItem>,
}
