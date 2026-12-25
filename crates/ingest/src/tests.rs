use radix_common::prelude::*;
use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::{Emitter, EventTypeIdentifier};
use radixd_ledger_types::{ApplicationEvent, LedgerTransactionOutcome, LedgerTransactionReceipt};

use super::{AmountEvent, FeeError, PayFeeEvent, fee_paid, network_fee_shares, tip_paid};

use radixd_ledger_types::test_support::empty_receipt;
pub(crate) use radixd_ledger_types::test_support::test_node as node;

pub(crate) fn event(emitter: Emitter, name: &str, data: Vec<u8>) -> ApplicationEvent {
    ApplicationEvent {
        type_id: EventTypeIdentifier(emitter, name.to_string()),
        data,
    }
}

pub(crate) fn pay_event(vault: NodeId, amount: &str) -> ApplicationEvent {
    let data = scrypto_encode(&PayFeeEvent {
        amount: Decimal::try_from(amount).unwrap(),
    })
    .unwrap();
    event(Emitter::Method(vault, ModuleId::Main), "PayFeeEvent", data)
}

pub(crate) fn receipt(events: Vec<ApplicationEvent>) -> LedgerTransactionReceipt {
    LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Failure,
        application_events: events,
        ..empty_receipt()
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
        pay_event(a, "0.25"),
        pay_event(b, "0.000000000000000001"),
        pay_event(a, "1"),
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
        pay_event(vault, "2"),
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

pub(crate) fn dec(text: &str) -> Decimal {
    Decimal::try_from(text).unwrap()
}

pub(crate) fn deposit_event(amount: &str) -> ApplicationEvent {
    let data = scrypto_encode(&AmountEvent {
        amount: dec(amount),
    })
    .unwrap();
    event(
        Emitter::Method(node(EntityType::InternalFungibleVault, 9), ModuleId::Main),
        "DepositEvent",
        data,
    )
}

fn burn(resource: NodeId, amount: &str) -> ApplicationEvent {
    let data = scrypto_encode(&AmountEvent {
        amount: dec(amount),
    })
    .unwrap();
    event(
        Emitter::Method(resource, ModuleId::Main),
        "BurnFungibleResourceEvent",
        data,
    )
}

#[test]
fn the_tip_is_the_deposit_less_the_burn() {
    let vault = node(EntityType::InternalFungibleVault, 8);
    // N = 2, tip = 0.5: deposit 0.5 + 2 * 0.5, burn 1.
    let r = receipt(vec![
        pay_event(vault, "2.5"),
        deposit_event("1.5"),
        burn(XRD.into_node_id(), "1"),
    ]);
    assert_eq!(tip_paid(&r), Ok(dec("0.5")));
    // Without a burn (no network fee) the whole deposit is tip.
    let r = receipt(vec![pay_event(vault, "0.3"), deposit_event("0.3")]);
    assert_eq!(tip_paid(&r), Ok(dec("0.3")));
    // A burn of another resource is not the fee's.
    let other = node(EntityType::GlobalFungibleResourceManager, 10);
    let r = receipt(vec![
        pay_event(vault, "0.3"),
        deposit_event("0.3"),
        burn(other, "0.1"),
    ]);
    assert_eq!(tip_paid(&r), Ok(dec("0.3")));
}

#[test]
fn an_odd_burn_takes_the_smaller_consistent_tip() {
    let vault = node(EntityType::InternalFungibleVault, 11);
    // N = 5 attos, q = 1: burn 3, deposit tip + 2; tip 7 attos gives deposit 9.
    let r = receipt(vec![
        pay_event(vault, "0.000000000000000012"),
        deposit_event("0.000000000000000009"),
        burn(XRD.into_node_id(), "0.000000000000000003"),
    ]);
    assert_eq!(tip_paid(&r), Ok(dec("0.000000000000000007")));
}

#[test]
fn a_tip_is_never_negative() {
    let vault = node(EntityType::InternalFungibleVault, 13);
    let attos = |n: u64| Decimal::from_attos(I192::from(n));
    let fee = |deposit: u64, burn_attos: u64| {
        receipt(vec![
            pay_event(vault, &(deposit + burn_attos).to_string()),
            deposit_event(&attos(deposit).to_string()),
            burn(XRD.into_node_id(), &attos(burn_attos).to_string()),
        ])
    };
    // N = 6 attos (N mod 4 = 2), q = 1, no tip: deposit 2, burn 4. The burn's parity alone
    // says N mod 4 is 0 or 2; 0 would make the tip -2 attos, so it is 2: tip 0.
    assert_eq!(
        network_fee_shares(&fee(2, 4)),
        Ok((attos(2), Decimal::ZERO))
    );
    // N = 7 (mod 4 = 3), no tip: deposit 2, burn 5; 1 would give -2, so 3: tip 0.
    assert_eq!(
        network_fee_shares(&fee(2, 5)),
        Ok((attos(2), Decimal::ZERO))
    );
    // N = 7, tip 1 attos: deposit 3, burn 5.
    assert_eq!(network_fee_shares(&fee(3, 5)), Ok((attos(2), attos(1))));
    // A burn no N could give with this deposit: refused, not a negative tip.
    assert_eq!(network_fee_shares(&fee(0, 10)), Err(FeeError::Negative));
    // A negative amount in a fee event is refused.
    let r = receipt(vec![pay_event(vault, "-1"), deposit_event("1")]);
    assert_eq!(fee_paid(&r), Err(FeeError::Negative));
    let r = receipt(vec![pay_event(vault, "1"), deposit_event("-1")]);
    assert_eq!(tip_paid(&r), Err(FeeError::Negative));
}

#[test]
fn no_payment_no_tip_and_a_missing_deposit_is_an_error() {
    assert_eq!(tip_paid(&receipt(vec![])), Ok(Decimal::ZERO));
    let vault = node(EntityType::InternalFungibleVault, 12);
    assert_eq!(
        tip_paid(&receipt(vec![pay_event(vault, "1")])),
        Err(FeeError::NoFinalizationDeposit)
    );
    let r = receipt(vec![pay_event(vault, "1"), burn(XRD.into_node_id(), "1")]);
    assert_eq!(tip_paid(&r), Err(FeeError::NoFinalizationDeposit));
}

/// N10a pages (`RADIXD_N10A_PAGES`, base64) against the same versions of the node's official
/// `/stream/transactions` (`RADIXD_OFFICIAL_PAGES`): the derived fee must equal the node's own
/// fee summary (execution + finalization + royalty + storage + tip) for every transaction.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn derived_fees_match_the_node_s_own() {
    let env = radixd_testdata::var_or_mainnet;
    let mut official = std::collections::HashMap::new();
    for path in env("RADIXD_OFFICIAL_PAGES").split(',') {
        let page: serde_json::Value =
            serde_json::from_slice(&radixd_testdata::read(path).unwrap()).unwrap();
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
                (
                    total,
                    Decimal::try_from(fs["xrd_total_tipping_cost"].as_str().unwrap()).unwrap(),
                ),
            );
        }
    }
    let (mut checked, mut paying, mut tipping) = (0, 0, 0);
    let started = std::time::Instant::now();
    for page in kept_pages() {
        for t in &page.transactions {
            let r = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
            let fee = fee_paid(&r).unwrap();
            let tip = tip_paid(&r).unwrap();
            assert_eq!(
                Some(&(fee, tip)),
                official.get(&t.state_version),
                "version {}",
                t.state_version
            );
            checked += 1;
            paying += usize::from(fee.is_positive());
            tipping += usize::from(tip.is_positive());
        }
    }
    assert!(checked > 0);
    eprintln!(
        "{checked} transactions ({paying} paying, {tipping} tipping) match the node's fee and tip, in {:.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
}

/// Each `stream/transactions` page named in `RADIXD_N10A_PAGES`, or the kept mainnet ones.
pub(crate) fn kept_pages() -> impl Iterator<Item = radixd_ledger_source::Page> {
    let paths = radixd_testdata::var_or_mainnet("RADIXD_N10A_PAGES");
    let paths: Vec<String> = paths.split(',').map(str::to_owned).collect();
    paths.into_iter().map(|path| {
        let body = radixd_testdata::read(path).unwrap();
        let first = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["transactions"][0]
            ["state_version"]
            .as_u64()
            .unwrap();
        radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap()
    })
}

pub(crate) fn xrd_burn(amount: &str) -> ApplicationEvent {
    burn(XRD.into_node_id(), amount)
}

/// FieldSubstate::V1 { payload: V1(amount), lock_status: Unlocked }, as the node writes it.
pub(crate) fn balance_bytes(amount: &str) -> Vec<u8> {
    let mut bytes = vec![0x5c, 0x22, 0x00, 0x01, 0x21, 0x02, 0x22, 0x00, 0x01, 0xa0];
    bytes.extend_from_slice(&dec(amount).attos().to_le_bytes());
    bytes.extend_from_slice(&[0x22, 0x00, 0x00]);
    bytes
}

/// Adds a vault balance update (previous to new) to a receipt.
pub(crate) fn vault_write(
    r: &mut LedgerTransactionReceipt,
    vault: NodeId,
    previous: &str,
    new: &str,
) {
    let mut fields = index_map_new();
    fields.insert(
        SubstateKey::Field(0),
        radixd_ledger_types::SubstateChangeAction::Update {
            new: balance_bytes(new),
            previous: balance_bytes(previous),
        },
    );
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(vault)
        .or_insert_with(index_map_new)
        .insert(PartitionNumber(64), fields);
}
