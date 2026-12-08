use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::{Emitter, EventTypeIdentifier};
use radixd_ledger_types::{
    ApplicationEvent, ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome,
    LedgerTransactionReceipt,
};

use super::{FeeError, PayFeeEvent, fee_paid};

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

fn event(emitter: Emitter, name: &str, data: Vec<u8>) -> ApplicationEvent {
    ApplicationEvent {
        type_id: EventTypeIdentifier(emitter, name.to_string()),
        data,
    }
}

fn pay(vault: NodeId, amount: &str) -> ApplicationEvent {
    let data = scrypto_encode(&PayFeeEvent {
        amount: Decimal::try_from(amount).unwrap(),
    })
    .unwrap();
    event(Emitter::Method(vault, ModuleId::Main), "PayFeeEvent", data)
}

fn receipt(events: Vec<ApplicationEvent>) -> LedgerTransactionReceipt {
    LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Failure,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: events,
    }
}

#[test]
fn no_fee_events_is_no_fee() {
    assert_eq!(fee_paid(&receipt(vec![])), Ok(Decimal::ZERO));
}

#[test]
fn every_paying_vault_adds_up() {
    let a = node(EntityType::InternalFungibleVault, 1);
    let b = node(EntityType::InternalFungibleVault, 2);
    let r = receipt(vec![
        pay(a, "0.25"),
        pay(b, "0.000000000000000001"),
        pay(a, "1"),
    ]);
    assert_eq!(
        fee_paid(&r),
        Ok(Decimal::try_from("1.250000000000000001").unwrap())
    );
}

#[test]
fn only_a_vault_s_main_module_counts() {
    let component = node(EntityType::GlobalGenericComponent, 3);
    let vault = node(EntityType::InternalFungibleVault, 4);
    let nf_vault = node(EntityType::InternalNonFungibleVault, 5);
    let data = scrypto_encode(&PayFeeEvent {
        amount: Decimal::from(7),
    })
    .unwrap();
    let r = receipt(vec![
        event(
            Emitter::Method(component, ModuleId::Main),
            "PayFeeEvent",
            data.clone(),
        ),
        event(
            Emitter::Method(nf_vault, ModuleId::Main),
            "PayFeeEvent",
            data.clone(),
        ),
        event(
            Emitter::Method(vault, ModuleId::Metadata),
            "PayFeeEvent",
            data.clone(),
        ),
        event(
            Emitter::Function(BlueprintId::new(&RESOURCE_PACKAGE, "FungibleVault")),
            "PayFeeEvent",
            data,
        ),
        pay(vault, "2"),
    ]);
    assert_eq!(fee_paid(&r), Ok(Decimal::from(2)));
}

#[test]
fn a_fee_event_that_does_not_decode_is_an_error() {
    let vault = node(EntityType::InternalFungibleVault, 6);
    let r = receipt(vec![event(
        Emitter::Method(vault, ModuleId::Main),
        "PayFeeEvent",
        vec![0x5c, 0x21],
    )]);
    assert_eq!(fee_paid(&r), Err(FeeError::Undecodable));
}

#[test]
fn an_overflowing_sum_is_an_error() {
    let vault = node(EntityType::InternalFungibleVault, 7);
    let max = scrypto_encode(&PayFeeEvent {
        amount: Decimal::MAX,
    })
    .unwrap();
    let e = || {
        event(
            Emitter::Method(vault, ModuleId::Main),
            "PayFeeEvent",
            max.clone(),
        )
    };
    assert_eq!(fee_paid(&receipt(vec![e(), e()])), Err(FeeError::Overflow));
}

/// N10a pages (`RADIXD_N10A_PAGES`, base64) against the same versions of the node's official
/// `/stream/transactions` (`RADIXD_OFFICIAL_PAGES`): the derived fee must equal the node's own
/// fee summary (execution + finalization + royalty + storage + tip) for every transaction.
#[test]
#[ignore = "needs pages saved from a node"]
fn derived_fees_match_the_node_s_own() {
    let env = |name| std::env::var(name).unwrap_or_default();
    let mut official = std::collections::HashMap::new();
    for path in env("RADIXD_OFFICIAL_PAGES").split(',') {
        let page: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        for t in page["transactions"].as_array().unwrap() {
            let fs = &t["receipt"]["fee_summary"];
            let total = [
                "xrd_total_execution_cost",
                "xrd_total_finalization_cost",
                "xrd_total_royalty_cost",
                "xrd_total_storage_cost",
                "xrd_total_tipping_cost",
            ]
            .iter()
            .map(|k| Decimal::try_from(fs[*k].as_str().unwrap()).unwrap())
            .fold(Decimal::ZERO, |a, b| a.checked_add(b).unwrap());
            official.insert(
                t["resultant_state_identifiers"]["state_version"]
                    .as_u64()
                    .unwrap(),
                total,
            );
        }
    }
    let (mut checked, mut paying) = (0, 0);
    let started = std::time::Instant::now();
    for path in env("RADIXD_N10A_PAGES").split(',') {
        let body = std::fs::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        for t in &page.transactions {
            let r = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
            let fee = fee_paid(&r).unwrap();
            assert_eq!(
                Some(&fee),
                official.get(&t.state_version),
                "version {}",
                t.state_version
            );
            checked += 1;
            paying += usize::from(fee.is_positive());
        }
    }
    assert!(checked > 0);
    eprintln!(
        "{checked} transactions ({paying} paying) match the node's fee summary, in {:.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
}
