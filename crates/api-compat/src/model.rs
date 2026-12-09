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
