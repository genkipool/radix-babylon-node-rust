//! A request of each route that it answers with what the index and the node have, and the rows it
//! needs besides what the other tests write.

use std::collections::BTreeMap;

use radix_common::address::AddressBech32Encoder;
use radix_common::constants::XRD;
use radix_common::crypto::Hash as EngineHash;
use radix_transactions::model::TransactionPayload as _;
use radix_transactions::prelude::{SubintentHash, TransactionHashBech32Encoder};
use radixd_index_store::{IMPLICIT_FROM_GENESIS, subintent_value, vault_balance_value};

use super::super::submit::{TableRow, notarized};
use super::super::*;
use super::TOP;

/// The epoch of the last round the index has.
const EPOCH: u64 = 32_721;

/// A subintent the index has as committed.
const SUBINTENT: EngineHash = EngineHash([7; 32]);

/// What the transactions of the node touched, a locker with a vault for the account of [`fixture::holdings`], a committed subintent, and the
/// keys behind some signature badges.
pub(super) fn rows() -> Vec<TableRow> {
    let locker = node(EntityType::GlobalAccountLocker, 8);
    let account = node(EntityType::GlobalAccount, 1);
    let resource = node(EntityType::GlobalFungibleResourceManager, 2);
    let vault = node(EntityType::InternalFungibleVault, 9);
    let store = node(EntityType::InternalKeyValueStore, 10);
    let at = 10u64.to_be_bytes();
    let pair = [locker.as_bytes(), account.as_bytes()].concat();
    let mut rows = super::super::implicit_requirements::rows();
    rows.extend(super::super::committed_details::recorded().rows);
    let fees = "internal_vault_rdx1tqfqfs54dew0nw2urkgnxjktr5gr8kln57jgnjc5rm80nen04hh26r";
    rows.extend([
        // What pays the node's transaction, which its recorded answer had no need of.
        (
            Table::VaultResource,
            fixture::entity(fees).as_bytes().to_vec(),
            XRD.as_bytes().to_vec(),
        ),
        (
            Table::Checkpoint,
            IMPLICIT_FROM_GENESIS.to_vec(),
            Vec::new(),
        ),
        (Table::GlobalEntity, locker.as_bytes().to_vec(), at.to_vec()),
        (
            Table::LockerEntry,
            pair.clone(),
            [&at[..], store.as_bytes()].concat(),
        ),
        (
            Table::LockerVault,
            [&pair[..], &at, &0u32.to_be_bytes()].concat(),
            [resource.as_bytes(), vault.as_bytes()].concat(),
        ),
        (
            Table::VaultBalance,
            vault.as_bytes().to_vec(),
            vault_balance_value([1; 24], 10),
        ),
        (Table::LockerTouch, [&pair[..], &at].concat(), Vec::new()),
        (
            Table::Subintent,
            SUBINTENT.0.to_vec(),
            subintent_value(9, &[8; 32]),
        ),
    ]);
    rows
}

const PACKAGE: &str = "package_rdx1pkgxxxxxxxxxresrcexxxxxxxxx000538436477xxxxxxxxxresrce";
const XRD_ADDRESS: &str = "resource_rdx1tknxxxxxxxxxradxrdxxxxxxxxx009923554798xxxxxxxxxradxrd";
/// Of the badges of who owns a package.
const OWNERS: &str = "resource_rdx1nfxxxxxxxxxxpkgwnrxxxxxxxxx002558553505xxxxxxxxxpkgwnr";

fn encoder() -> AddressBech32Encoder {
    AddressBech32Encoder::new(&NetworkDefinition::mainnet())
}

fn address(kind: EntityType, n: u32) -> String {
    encoder().encode(node(kind, n).as_bytes()).unwrap()
}

/// `request` with what every page's has.
fn page(mut request: Value) -> Value {
    request["cursor"] = Value::Null;
    request["limit_per_page"] = json!(1);
    request["at_ledger_state"] = json!({"state_version": TOP});
    request
}

/// A request of each route that it answers, with every member it reads.
pub(super) fn requests() -> BTreeMap<&'static str, Value> {
    let all = [of_entities(), of_accounts_and_others(), of_transactions()];
    all.into_iter().flatten().collect()
}

fn of_entities() -> Vec<(&'static str, Value)> {
    let account = address(EntityType::GlobalAccount, 1);
    let fungible = address(EntityType::GlobalFungibleResourceManager, 2);
    let nft = address(EntityType::GlobalNonFungibleResourceManager, 5);
    let vault = address(EntityType::InternalNonFungibleVault, 6);
    let validator = address(EntityType::GlobalValidator, 1);
    // A key-value store of genesis.
    let store = hex::decode("b06c6922ea38c2aca93c6b9268e2c587787d184b8e2d8f227f5506dd37eb");
    let store = encoder().encode(&store.unwrap()).unwrap();
    let of = |address: &str| page(json!({"address": address}));
    let vaults = |resource: &str| {
        page(
            json!({"address": account, "resource_address": resource, "vault_address": vault,
            "opt_ins": {"non_fungible_include_nfids": true}}),
        )
    };
    let ids = json!(["#1#", "#6#", "<symbol>", "[0a]"]);
    vec![
        (
            "/state/entity/page/fungibles",
            page(json!({"address": account,
            "aggregation_level": "Vault", "opt_ins": {"explicit_metadata": ["name"]}})),
        ),
        (
            "/state/entity/page/non-fungibles",
            page(json!({"address": account,
            "aggregation_level": "Vault", "opt_ins": {"non_fungible_include_nfids": true}})),
        ),
        ("/state/entity/page/fungible-vaults", vaults(&fungible)),
        ("/state/entity/page/non-fungible-vaults", vaults(&nft)),
        ("/state/entity/page/non-fungible-vault/ids", vaults(&nft)),
        ("/state/entity/page/metadata", of(&account)),
        ("/state/entity/page/schemas", of(PACKAGE)),
        (
            "/state/entity/details",
            json!({"addresses": [account, fungible, nft, validator],
            "aggregation_level": "Vault", "at_ledger_state": {"state_version": TOP},
            "opt_ins": {"ancestor_identities": true, "component_royalty_config": true,
                "native_resource_details": true, "non_fungible_include_nfids": true,
                "package_royalty_vault_balance": true, "explicit_metadata": ["name"],
                "dapp_two_way_links": true}}),
        ),
        (
            "/state/non-fungible/location",
            json!({"resource_address": nft, "non_fungible_ids": ids,
            "at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/state/non-fungible/data",
            json!({"resource_address": OWNERS, "non_fungible_ids": ids,
            "at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/state/non-fungible/ids",
            page(json!({"resource_address": OWNERS})),
        ),
        (
            "/state/key-value-store/keys",
            page(json!({"key_value_store_address": store})),
        ),
        (
            "/state/key-value-store/data",
            json!({"key_value_store_address": store,
            "at_ledger_state": {"state_version": TOP},
            "keys": [{"key_hex": "5c0701"}, {"key_json": {"kind": "U8", "value": "1"}}]}),
        ),
    ]
}

fn of_accounts_and_others() -> Vec<(&'static str, Value)> {
    let account = address(EntityType::GlobalAccount, 1);
    let nft = address(EntityType::GlobalNonFungibleResourceManager, 5);
    let locker = address(EntityType::GlobalAccountLocker, 8);
    let validator = address(EntityType::GlobalValidator, 1);
    let account_page = page(json!({"account_address": account}));
    let badge = json!({"resource_address": nft, "non_fungible_id": "#1#"});
    let signer = json!({
        "resource_address": "resource_rdx1nfxxxxxxxxxxed25sgxxxxxxxxx002236757237xxxxxxxxxed25sg",
        "non_fungible_id": "[016c664593bc95bc0d040dcbd282d6d0629c4d30d4e18887ada157abb8]",
    });
    vec![
        (
            "/state/account/page/resource-preferences",
            account_page.clone(),
        ),
        ("/state/account/page/authorized-depositors", account_page),
        (
            "/state/account-locker/page/vaults",
            page(json!({"locker_address": locker,
            "account_address": account})),
        ),
        (
            "/state/account-lockers/touched-at",
            json!({"at_ledger_state": {"state_version": TOP},
            "account_lockers": [{"locker_address": locker, "account_address": account}]}),
        ),
        (
            "/state/package/page/blueprints",
            page(json!({"package_address": PACKAGE})),
        ),
        (
            "/state/package/page/codes",
            page(json!({"package_address": PACKAGE})),
        ),
        (
            "/state/validators/list",
            json!({"cursor": null,
            "at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/statistics/validators/uptime",
            json!({"validator_addresses": [validator],
            "from_ledger_state": {"state_version": 1000},
            "at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/extensions/entities-by-role-requirement/page",
            page(badge.clone()),
        ),
        (
            "/extensions/entities-by-role-requirement/lookup",
            json!({"requirements": [badge]}),
        ),
        (
            "/extensions/implicit-requirements/lookup",
            json!({"requirements": [signer]}),
        ),
        (
            "/extensions/resource-holders/page",
            page(json!({"resource_address": XRD_ADDRESS})),
        ),
        ("/status/gateway-status", json!({})),
        ("/status/network-configuration", json!({})),
    ]
}

fn of_transactions() -> Vec<(&'static str, Value)> {
    let account = address(EntityType::GlobalAccount, 1);
    let fungible = address(EntityType::GlobalFungibleResourceManager, 2);
    let nft = address(EntityType::GlobalNonFungibleResourceManager, 5);
    let key = json!({"key_type": "EddsaEd25519", "key_hex": "00"});
    let intent = "txid_rdx1j33jquc9l055p6ma0n2vuvx3pc95tk87qwuhddx2e48w6ddk579sne9enh";
    let subintent = TransactionHashBech32Encoder::new(&NetworkDefinition::mainnet())
        .encode(&SubintentHash(SUBINTENT))
        .unwrap();
    let opt_ins = json!({"raw_hex": true, "receipt_state_changes": true, "receipt_events": true,
        "receipt_fee_summary": true, "receipt_costing_parameters": true, "receipt_output": true,
        "detailed_events": true, "affected_global_entities": true, "balance_changes": true,
        "manifest_instructions": true});
    let transaction = notarized(&NetworkDefinition::mainnet(), EPOCH, EPOCH + 9);
    let transaction = hex::encode(transaction.to_raw().unwrap());
    vec![
        (
            "/stream/transactions",
            json!({"cursor": null, "limit_per_page": 2, "order": "Asc",
            "kind_filter": "All", "at_ledger_state": {"state_version": TOP},
            "from_ledger_state": {"epoch": 32718, "round": 500}, "opt_ins": opt_ins,
            "affected_global_entities_filter": [], "manifest_class_filter": null}),
        ),
        (
            "/transaction/construction",
            json!({"at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/transaction/preview",
            json!({"manifest": "DROP_ALL_PROOFS;", "blobs_hex": ["ab"],
            "start_epoch_inclusive": 1, "end_epoch_exclusive": 9, "tip_percentage": 0, "nonce": 7,
            "notary_is_signatory": true, "signer_public_keys": [key], "notary_public_key": key,
            "message": {"type": "Plaintext"}, "flags": {"use_free_credit": true},
            "opt_ins": {"radix_engine_toolkit_receipt": true}}),
        ),
        (
            "/transaction/preview-v2",
            json!({"flags": {"use_free_credit": true},
            "preview_transaction": {"type": "Compiled", "preview_transaction_hex": "4d22"},
            "opt_ins": {"core_api_receipt": true, "logs": true}}),
        ),
        (
            "/transaction/submit",
            json!({"notarized_transaction_hex": transaction}),
        ),
        ("/transaction/status", json!({"intent_hash": intent})),
        (
            "/transaction/subintent-status",
            json!({"subintent_hash": subintent,
            "at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/transaction/committed-details",
            json!({"intent_hash": intent, "opt_ins": opt_ins,
            "at_ledger_state": {"state_version": TOP}}),
        ),
        (
            "/transaction/account-deposit-pre-validation",
            json!({"account_address": account,
            "resource_addresses": [fungible, nft], "badge": {"badge_type": "NonFungibleBadge",
                "resource_address": nft, "non_fungible_id": "#1#"}}),
        ),
    ]
}
