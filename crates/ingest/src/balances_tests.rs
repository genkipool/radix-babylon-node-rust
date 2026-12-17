use radix_common::prelude::*;
use radixd_ledger_types::LedgerTransactionReceipt;

use super::{
    BalanceError, VaultChange, fungible_vault_changes, fungible_vault_deltas,
    non_fungible_vault_changes, vault_creation_order,
};
use crate::tests::{balance_bytes, dec, node, receipt};

fn with_vault_changes(
    changes: Vec<(NodeId, radixd_ledger_types::SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = receipt(vec![]);
    for (vault, change) in changes {
        let mut fields = index_map_new();
        fields.insert(SubstateKey::Field(0), change);
        let mut parts = index_map_new();
        parts.insert(PartitionNumber(64), fields);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .insert(vault, parts);
    }
    r
}

#[test]
fn vault_deltas_count_created_and_deleted_vaults_from_zero() {
    use radixd_ledger_types::SubstateChangeAction::{Create, Delete, Update};
    let a = node(EntityType::InternalFungibleVault, 20);
    let b = node(EntityType::InternalFungibleVault, 21);
    let c = node(EntityType::InternalFungibleVault, 22);
    let d = node(EntityType::InternalFungibleVault, 23);
    let not_a_vault = node(EntityType::GlobalAccount, 24);
    let r = with_vault_changes(vec![
        (
            a,
            Create {
                new: balance_bytes("5"),
            },
        ),
        (
            b,
            Update {
                new: balance_bytes("1.5"),
                previous: balance_bytes("2"),
            },
        ),
        (
            c,
            Delete {
                previous: balance_bytes("0.25"),
            },
        ),
        (
            d,
            Update {
                new: balance_bytes("7"),
                previous: balance_bytes("7"),
            },
        ),
        (
            not_a_vault,
            Create {
                new: vec![0x5c, 0x00],
            },
        ),
    ]);
    let deltas = fungible_vault_deltas(&r).unwrap();
    assert_eq!(deltas.len(), 3);
    assert_eq!(deltas[&a], dec("5"));
    assert_eq!(deltas[&b], dec("-0.5"));
    assert_eq!(deltas[&c], dec("-0.25"));
    let changes = fungible_vault_changes(&r).unwrap();
    assert_eq!(
        changes[&d],
        VaultChange {
            previous: Some(dec("7")),
            new: Some(dec("7"))
        }
    );
}

#[test]
fn a_vault_balance_that_does_not_decode_is_an_error() {
    use radixd_ledger_types::SubstateChangeAction::Create;
    let a = node(EntityType::InternalFungibleVault, 25);
    let r = with_vault_changes(vec![(
        a,
        Create {
            new: vec![0x5c, 0x22, 0x01],
        },
    )]);
    assert_eq!(fungible_vault_deltas(&r), Err(BalanceError::Undecodable(a)));
}

/// Every fungible vault balance the N10a receipts write (`RADIXD_N10A_PAGES`) must equal the
/// new value the node's official stream shows (`RADIXD_OFFICIAL_PAGES`), and a vault's delta must
/// equal the difference between its official values when it was already seen in the window (pages
/// with a gap between them start a new window). Without the variables, the corpus in
/// `testdata/mainnet`.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn vault_balances_match_the_node_s_substates() {
    use radix_common::address::AddressBech32Encoder;
    let env = radixd_testdata::var_or_mainnet;
    let encoder = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let mut official: std::collections::HashMap<(u64, String), Option<Decimal>> =
        Default::default();
    for path in env("RADIXD_OFFICIAL_PAGES").split(',') {
        let page: serde_json::Value =
            serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
        for t in page["transactions"].as_array().unwrap() {
            let v = t["resultant_state_identifiers"]["state_version"]
                .as_u64()
                .unwrap();
            let su = &t["receipt"]["state_updates"];
            for (kind, list) in [
                ("new", &su["created_substates"]),
                ("new", &su["updated_substates"]),
                ("gone", &su["deleted_substates"]),
            ] {
                for u in list.as_array().unwrap() {
                    let id = if kind == "gone" { u } else { &u["substate_id"] };
                    let id = if kind == "gone" {
                        &id["substate_id"]
                    } else {
                        id
                    };
                    if id["substate_type"] != "FungibleVaultFieldBalance" {
                        continue;
                    }
                    let address = id["entity_address"].as_str().unwrap().to_string();
                    let value = (kind == "new").then(|| {
                        Decimal::try_from(
                            u["value"]["substate_data"]["value"]["amount"]
                                .as_str()
                                .or(u["new_value"]["substate_data"]["value"]["amount"].as_str())
                                .unwrap(),
                        )
                        .unwrap()
                    });
                    official.insert((v, address), value);
                }
            }
        }
    }
    let mut last_seen: std::collections::HashMap<String, Option<Decimal>> = Default::default();
    let (mut values, mut deltas) = (0, 0);
    let mut next = None;
    for path in env("RADIXD_N10A_PAGES").split(',') {
        let body = radixd_testdata::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        // After a gap in versions the last value seen is no longer the one before.
        if next != Some(first) {
            last_seen.clear();
        }
        next = page.transactions.last().map(|t| t.state_version + 1);
        for t in &page.transactions {
            let r = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
            let changes = fungible_vault_changes(&r).unwrap();
            let theirs = official
                .iter()
                .filter(|((v, _), _)| *v == t.state_version)
                .count();
            assert_eq!(changes.len(), theirs, "vault count at {}", t.state_version);
            for (vault, change) in changes {
                let address = encoder.encode(vault.as_bytes()).unwrap();
                let want = official
                    .get(&(t.state_version, address.clone()))
                    .unwrap_or_else(|| panic!("{address} at {}", t.state_version));
                assert_eq!(&change.new, want, "{address} at {}", t.state_version);
                values += 1;
                if let Some(before) = last_seen.get(&address) {
                    assert_eq!(
                        &change.previous, before,
                        "{address} before {}",
                        t.state_version
                    );
                    deltas += 1;
                }
                last_seen.insert(address, change.new);
            }
        }
    }
    assert!(values > 0);
    eprintln!(
        "{values} vault balances equal the node's; {deltas} deltas checked against the previous official value"
    );
}

#[test]
fn creation_order_numbers_only_created_vaults_in_receipt_order() {
    use radixd_ledger_types::SubstateChangeAction::{Create, Update};
    let late = node(EntityType::InternalFungibleVault, 31);
    let updated = node(EntityType::InternalFungibleVault, 32);
    let early = node(EntityType::InternalFungibleVault, 30);
    // Receipt order, not node id order: `late` comes first though its id is greater.
    let r = with_vault_changes(vec![
        (
            late,
            Create {
                new: balance_bytes("1"),
            },
        ),
        (
            updated,
            Update {
                new: balance_bytes("2"),
                previous: balance_bytes("1"),
            },
        ),
        (
            early,
            Create {
                new: balance_bytes("0"),
            },
        ),
    ]);
    let order = vault_creation_order(&r).unwrap();
    assert_eq!(order.len(), 2);
    assert_eq!((order[&late], order[&early]), (0, 1));
}

#[test]
fn non_fungible_vault_counts_are_read_apart_and_numbered_with_the_fungible_vaults() {
    use radixd_ledger_types::SubstateChangeAction::Create;
    let fungible = node(EntityType::InternalFungibleVault, 50);
    let nf = node(EntityType::InternalNonFungibleVault, 51);
    let later = node(EntityType::InternalFungibleVault, 52);
    let r = with_vault_changes(vec![
        (
            fungible,
            Create {
                new: balance_bytes("1.5"),
            },
        ),
        (
            nf,
            Create {
                new: balance_bytes("3"),
            },
        ),
        (
            later,
            Create {
                new: balance_bytes("2"),
            },
        ),
    ]);
    let counts = non_fungible_vault_changes(&r).unwrap();
    assert_eq!(counts.keys().collect::<Vec<_>>(), vec![&nf]);
    assert_eq!(counts[&nf].new, Some(dec("3")));
    assert!(!fungible_vault_changes(&r).unwrap().contains_key(&nf));
    let order = vault_creation_order(&r).unwrap();
    assert_eq!(
        order.into_iter().collect::<Vec<_>>(),
        vec![(fungible, 0), (nf, 1), (later, 2)]
    );
}

#[test]
fn a_negative_vault_balance_is_refused_not_read() {
    use radixd_ledger_types::SubstateChangeAction::Create;
    let a = node(EntityType::InternalFungibleVault, 26);
    let r = with_vault_changes(vec![(
        a,
        Create {
            new: balance_bytes("-0.000000000000000001"),
        },
    )]);
    assert_eq!(fungible_vault_deltas(&r), Err(BalanceError::Negative(a)));
    assert_eq!(
        super::fungible_vault_amount(&a, &balance_bytes("-5")),
        Err(BalanceError::Negative(a))
    );
    // Zero and the largest Decimal are balances.
    assert_eq!(
        super::fungible_vault_amount(&a, &balance_bytes("0")),
        Ok(Decimal::ZERO)
    );
    assert_eq!(
        super::fungible_vault_amount(&a, &balance_bytes(&Decimal::MAX.to_string())),
        Ok(Decimal::MAX)
    );
}
