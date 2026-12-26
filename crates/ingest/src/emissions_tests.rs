//! Emissions of mainnet's own epoch changes, and of made-up events.

use radix_engine_interface::api::ModuleId;
use radix_engine_interface::types::Emitter;

use super::*;
use crate::tests::{event, node, receipt};

fn applied(epoch: u64, made: u64, missed: u64) -> Vec<u8> {
    scrypto_encode(&EmissionAppliedEvent {
        epoch: Epoch::of(epoch),
        starting_stake_pool_xrd: Decimal::ONE,
        stake_pool_added_xrd: Decimal::ONE,
        total_stake_unit_supply: Decimal::ONE,
        validator_fee_xrd: Decimal::ZERO,
        proposals_made: made,
        proposals_missed: missed,
    })
    .unwrap()
}

#[test]
fn only_a_validators_own_emission_counts() {
    let validator = node(EntityType::GlobalValidator, 1);
    let other = node(EntityType::GlobalAccount, 2);
    let from = |node, module| Emitter::Method(node, module);
    let receipt = receipt(vec![
        event(
            from(validator, ModuleId::Main),
            EMISSION_APPLIED,
            applied(7, 3, 1),
        ),
        event(
            from(other, ModuleId::Main),
            EMISSION_APPLIED,
            applied(7, 9, 9),
        ),
        event(
            from(validator, ModuleId::Metadata),
            EMISSION_APPLIED,
            applied(7, 9, 9),
        ),
        event(
            from(validator, ModuleId::Main),
            "StakeEvent",
            applied(7, 9, 9),
        ),
    ]);
    let expected = Emission {
        validator,
        epoch: 7,
        made: 3,
        missed: 1,
    };
    assert_eq!(validator_emissions(&receipt), Ok(vec![expected]));
}

#[test]
fn an_emission_that_does_not_decode_is_refused() {
    let validator = node(EntityType::GlobalValidator, 1);
    let emitter = Emitter::Method(validator, ModuleId::Main);
    let receipt = receipt(vec![event(emitter, EMISSION_APPLIED, vec![1, 2])]);
    assert_eq!(validator_emissions(&receipt), Err(validator));
}

/// Each mainnet epoch change in the corpus applies one emission to each validator of the set,
/// all for the epoch it concludes, and no other transaction applies any.
#[test]
fn mainnet_epoch_changes_apply_one_emission_to_each_active_validator() {
    let mut changes = 0;
    for n in 0..=9 {
        let file = radixd_testdata::mainnet(&format!("epoch-{n}"));
        let Ok(body) = radixd_testdata::read(file) else {
            continue;
        };
        let first =
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["from_state_version"]
                .as_u64()
                .unwrap();
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        for tx in page.transactions {
            let emissions =
                validator_emissions(&radixd_ledger_types::decode_receipt(&tx.receipt).unwrap())
                    .unwrap();
            let Some(last) = emissions.first() else {
                continue;
            };
            changes += 1;
            assert!(emissions.iter().all(|e| e.epoch == last.epoch));
            let validators: std::collections::BTreeSet<_> =
                emissions.iter().map(|e| e.validator).collect();
            assert_eq!(validators.len(), emissions.len());
            assert!((90..=100).contains(&emissions.len()), "{}", emissions.len());
            assert!(emissions.iter().map(|e| e.made).sum::<u64>() > 0);
        }
    }
    assert!(changes > 0, "the corpus holds no epoch change");
}
