//! `/status/gateway-status` and `/status/network-configuration`.
//!
//! The network configuration is the network's well-known addresses, as the Gateway lists them
//! (its order, and `access_rules_package`, the role assignment module package under its old
//! name). The gateway status carries the index's ledger state and the release: radixd's own
//! version, with the Gateway API schema version it answers to, as the light Gateway reports
//! its own version.

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::{
    ACCESS_CONTROLLER_PACKAGE, ACCOUNT_OWNER_BADGE, ACCOUNT_PACKAGE, CONSENSUS_MANAGER,
    CONSENSUS_MANAGER_PACKAGE, ED25519_SIGNATURE_RESOURCE, FAUCET, FAUCET_PACKAGE, GENESIS_HELPER,
    GENESIS_HELPER_PACKAGE, GLOBAL_CALLER_RESOURCE, IDENTITY_OWNER_BADGE, IDENTITY_PACKAGE,
    LOCKER_PACKAGE, METADATA_MODULE_PACKAGE, PACKAGE_OF_DIRECT_CALLER_RESOURCE,
    PACKAGE_OWNER_BADGE, PACKAGE_PACKAGE, POOL_PACKAGE, RESOURCE_PACKAGE,
    ROLE_ASSIGNMENT_MODULE_PACKAGE, ROYALTY_MODULE_PACKAGE, SECP256K1_SIGNATURE_RESOURCE,
    SYSTEM_EXECUTION_RESOURCE, TEST_UTILS_PACKAGE, TRANSACTION_PROCESSOR_PACKAGE,
    TRANSACTION_TRACKER, TRANSACTION_TRACKER_PACKAGE, VALIDATOR_OWNER_BADGE, XRD,
};
use radix_common::network::NetworkDefinition;
use radix_common::types::NodeId;
use serde::Serialize;

use crate::model::LedgerState;

/// The Gateway API schema version these routes answer to.
pub(crate) const OPEN_API_SCHEMA_VERSION: &str = "v1.10.6";

/// `GatewayStatusResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct GatewayStatus {
    pub ledger_state: LedgerState,
    pub release_info: ReleaseInfo,
}

/// `GatewayInfoResponseReleaseInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ReleaseInfo {
    pub release_version: String,
    pub open_api_schema_version: String,
    pub image_tag: String,
}

/// The gateway status at `ledger_state`.
#[must_use]
pub(crate) fn gateway_status(ledger_state: LedgerState) -> GatewayStatus {
    let version = env!("CARGO_PKG_VERSION");
    GatewayStatus {
        ledger_state,
        release_info: ReleaseInfo {
            release_version: format!("radixd-{version}"),
            open_api_schema_version: OPEN_API_SCHEMA_VERSION.into(),
            image_tag: format!("v{version}"),
        },
    }
}

/// `NetworkConfigurationResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NetworkConfiguration {
    pub network_id: u8,
    pub network_name: String,
    pub well_known_addresses: InOrder,
}

/// A JSON object written in the order of its entries (the Gateway's order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InOrder(pub Vec<(&'static str, String)>);

impl Serialize for InOrder {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(k, v)| (k, v)))
    }
}

/// The network's well-known addresses, in the Gateway's order.
///
/// # Errors
/// An address that does not encode for the network.
pub(crate) fn network_configuration(
    network: &NetworkDefinition,
) -> Result<NetworkConfiguration, radix_common::address::AddressBech32EncodeError> {
    let well_known: [(&str, NodeId); 31] = [
        ("xrd", XRD.into_node_id()),
        (
            "secp256k1_signature_virtual_badge",
            SECP256K1_SIGNATURE_RESOURCE.into_node_id(),
        ),
        (
            "ed25519_signature_virtual_badge",
            ED25519_SIGNATURE_RESOURCE.into_node_id(),
        ),
        (
            "package_of_direct_caller_virtual_badge",
            PACKAGE_OF_DIRECT_CALLER_RESOURCE.into_node_id(),
        ),
        (
            "global_caller_virtual_badge",
            GLOBAL_CALLER_RESOURCE.into_node_id(),
        ),
        (
            "system_transaction_badge",
            SYSTEM_EXECUTION_RESOURCE.into_node_id(),
        ),
        ("package_owner_badge", PACKAGE_OWNER_BADGE.into_node_id()),
        (
            "validator_owner_badge",
            VALIDATOR_OWNER_BADGE.into_node_id(),
        ),
        ("account_owner_badge", ACCOUNT_OWNER_BADGE.into_node_id()),
        ("identity_owner_badge", IDENTITY_OWNER_BADGE.into_node_id()),
        ("package_package", PACKAGE_PACKAGE.into_node_id()),
        ("resource_package", RESOURCE_PACKAGE.into_node_id()),
        ("account_package", ACCOUNT_PACKAGE.into_node_id()),
        ("identity_package", IDENTITY_PACKAGE.into_node_id()),
        (
            "consensus_manager_package",
            CONSENSUS_MANAGER_PACKAGE.into_node_id(),
        ),
        (
            "access_controller_package",
            ACCESS_CONTROLLER_PACKAGE.into_node_id(),
        ),
        (
            "transaction_processor_package",
            TRANSACTION_PROCESSOR_PACKAGE.into_node_id(),
        ),
        (
            "metadata_module_package",
            METADATA_MODULE_PACKAGE.into_node_id(),
        ),
        (
            "royalty_module_package",
            ROYALTY_MODULE_PACKAGE.into_node_id(),
        ),
        (
            "access_rules_package",
            ROLE_ASSIGNMENT_MODULE_PACKAGE.into_node_id(),
        ),
        (
            "role_assignment_module_package",
            ROLE_ASSIGNMENT_MODULE_PACKAGE.into_node_id(),
        ),
        (
            "genesis_helper_package",
            GENESIS_HELPER_PACKAGE.into_node_id(),
        ),
        ("faucet_package", FAUCET_PACKAGE.into_node_id()),
        ("consensus_manager", CONSENSUS_MANAGER.into_node_id()),
        ("genesis_helper", GENESIS_HELPER.into_node_id()),
        ("faucet", FAUCET.into_node_id()),
        ("pool_package", POOL_PACKAGE.into_node_id()),
        ("locker_package", LOCKER_PACKAGE.into_node_id()),
        ("transaction_tracker", TRANSACTION_TRACKER.into_node_id()),
        (
            "transaction_tracker_package",
            TRANSACTION_TRACKER_PACKAGE.into_node_id(),
        ),
        ("test_utils_package", TEST_UTILS_PACKAGE.into_node_id()),
    ];
    let enc = AddressBech32Encoder::new(network);
    let addresses = well_known
        .iter()
        .map(|(name, node)| Ok((*name, enc.encode(node.as_bytes())?)))
        .collect::<Result<_, _>>()?;
    Ok(NetworkConfiguration {
        network_id: network.id,
        network_name: network.logical_name.to_string(),
        well_known_addresses: InOrder(addresses),
    })
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
