//! The Gateway's answer shapes, field for field and in the Gateway's field order
//! (`RadixDlt.NetworkGateway.GatewayApi` generated models). Optional fields the Gateway leaves
//! out when empty are left out here too.

use radix_common::types::NodeId;
use serde::Serialize;

mod metadata;

pub(crate) use metadata::{
    EntityMetadataCollection, EntityMetadataItem, EntityMetadataItemValue,
    EntityMetadataPageResponse, MetadataGlobalId, MetadataPublicKey, MetadataPublicKeyHash,
    MetadataTyped,
};

/// The ledger state an answer was read at (`LedgerState`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LedgerState {
    /// The network's logical name, e.g. `mainnet`.
    pub network: String,
    /// The last version the answer takes in.
    pub state_version: u64,
    /// The time that version's round was proposed, in ISO 8601.
    pub proposer_round_timestamp: String,
    /// The epoch that version is in.
    pub epoch: u64,
    /// Its round within the epoch.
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

/// `StateEntityFungibleResourceVaultsPageResponse` and, with its vaults' items,
/// `StateEntityNonFungibleResourceVaultsPageResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResourceVaultsPage<T> {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<T>,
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
pub(crate) struct NonFungiblesPage {
    pub ledger_state: LedgerState,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<NonFungibleItem>,
    pub address: String,
    /// Aggregated per vault, the vaults of the resource the next page starts at: a page's worth
    /// and one more.
    #[serde(skip)]
    pub next_vaults: Vec<NodeId>,
}

/// `NonFungibleResourcesCollectionItem`, by aggregation level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "aggregation_level")]
pub(crate) enum NonFungibleItem {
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

/// `StateEntityNonFungibleIdsPageResponse`: one vault's ids, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleIdsPage {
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
pub(crate) struct NonFungibleVaultsPage {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<NonFungibleVaultItem>,
}

/// `NonFungibleResourcesCollectionItemVaultAggregatedVaultItem`: `total_count` is the vault's
/// count of ids; `items` (the ids, newest first) only with `non_fungible_include_nfids`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleVaultItem {
    /// The vault `vault_address` names.
    #[serde(skip)]
    pub vault: NodeId,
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
pub(crate) struct ScryptoSborValue {
    pub raw_hex: String,
    pub programmatic_json: serde_json::Value,
}

/// `StateNonFungibleDetailsResponseItem`: one id's data, or that it was burned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleDataItem {
    pub is_burned: bool,
    pub non_fungible_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<ScryptoSborValue>,
    pub last_updated_at_state_version: u64,
}

/// `StateNonFungibleDataResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleDataResponse {
    pub ledger_state: LedgerState,
    pub resource_address: String,
    pub non_fungible_id_type: &'static str,
    pub non_fungible_ids: Vec<NonFungibleDataItem>,
}

/// `StateNonFungibleLocationResponseItem`: where one id is, or that it was burned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleLocationItem {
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
pub(crate) struct NonFungibleLocationPage {
    pub ledger_state: LedgerState,
    pub resource_address: String,
    pub non_fungible_ids: Vec<NonFungibleLocationItem>,
}

/// `StateNonFungibleIdsResponse`: a resource's ids in mint order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleIdsResponse {
    pub ledger_state: LedgerState,
    pub resource_address: String,
    pub non_fungible_ids: NonFungibleIdsCollection,
}

/// `NonFungibleIdsCollection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NonFungibleIdsCollection {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<String>,
}

/// `StateKeyValueStoreKeysResponseItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct KeyValueStoreKeyItem {
    pub key: ScryptoSborValue,
    pub last_updated_at_state_version: u64,
}

/// `StateKeyValueStoreKeysResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct KeyValueStoreKeysResponse {
    pub ledger_state: LedgerState,
    pub key_value_store_address: String,
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<KeyValueStoreKeyItem>,
}

/// `StateKeyValueStoreDataResponseItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct KeyValueStoreDataItem {
    pub key: ScryptoSborValue,
    pub value: ScryptoSborValue,
    pub last_updated_at_state_version: u64,
    pub is_locked: bool,
}

/// `StateKeyValueStoreDataResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct KeyValueStoreDataResponse {
    pub ledger_state: LedgerState,
    pub key_value_store_address: String,
    pub entries: Vec<KeyValueStoreDataItem>,
}

/// `FungibleResourcesCollection` and `NonFungibleResourcesCollection`: the items are the
/// pages' items, each with the resource's `explicit_metadata` when asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ResourcesCollection {
    pub total_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub items: Vec<serde_json::Value>,
}

/// `StateEntityDetailsResponseItemAncestorIdentities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AncestorIdentities {
    pub parent_address: String,
    pub owner_address: String,
    pub global_address: String,
}

/// `StateEntityDetailsResponseItem`. `details` is one of the `StateEntityDetailsResponse*Details`
/// shapes, told by its `type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StateEntityDetailsItem {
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
pub(crate) struct StateEntityDetailsResponse {
    pub ledger_state: LedgerState,
    pub items: Vec<StateEntityDetailsItem>,
}
