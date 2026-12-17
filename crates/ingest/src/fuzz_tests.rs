//! Fuzzing of what F2 reads from the network (plan F2, tests): mutated receipt bytes either fail
//! to decode or decode into a receipt every derivation handles without panicking; the same for
//! mutated substate and event payloads inside a well-formed receipt. Deterministic (fixed seeds);
//! `RADIXD_FUZZ_CASES` raises the number of cases.

use radix_common::prelude::*;
use radixd_ledger_types::{
    LedgerTransactionReceipt, SubstateChangeAction, VersionedLedgerTransactionReceipt,
    decode_receipt,
};

use crate::tests::{deposit_event, node, pay_event, receipt, vault_write, xrd_burn};
use crate::{
    Ancestry, entity_changes, fee_paid, fungible_vault_changes, non_fungible_changes,
    non_fungible_vaults_touched, tip_paid,
};

/// xorshift64*: small, fast and the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap_or(0)
    }
}

fn cases() -> usize {
    std::env::var("RADIXD_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000)
}

/// A receipt with fee events, a finalization, a vault write and an owned vault.
fn seed() -> LedgerTransactionReceipt {
    let vault = node(EntityType::InternalFungibleVault, 9);
    let account = node(EntityType::GlobalAccount, 8);
    let mut r = receipt(vec![
        pay_event(vault, "1.5"),
        deposit_event("1"),
        xrd_burn("0.5"),
    ]);
    vault_write(&mut r, vault, "10", "8.5");
    let mut fields = index_map_new();
    fields.insert(
        SubstateKey::Field(0),
        SubstateChangeAction::Create {
            new: scrypto_encode(&(Own(vault),)).unwrap_or_default(),
        },
    );
    r.state_changes
        .substate_level_changes
        .by_node_id
        .entry(account)
        .or_insert_with(index_map_new)
        .insert(PartitionNumber(64), fields);
    r
}

fn mutate(rng: &mut Rng, bytes: &mut Vec<u8>) {
    for _ in 0..=rng.below(4) {
        match rng.below(4) {
            0 if !bytes.is_empty() => {
                let i = rng.below(bytes.len());
                bytes[i] ^= 1 << rng.below(8);
            }
            1 if !bytes.is_empty() => {
                let i = rng.below(bytes.len());
                bytes[i] = rng.next() as u8;
            }
            2 => {
                let i = rng.below(bytes.len() + 1);
                bytes.insert(i, rng.next() as u8);
            }
            _ if !bytes.is_empty() => {
                bytes.truncate(rng.below(bytes.len()));
            }
            _ => {}
        }
    }
}

/// Every derivation, on any receipt: results may be errors, never panics.
fn derive_everything(r: &LedgerTransactionReceipt) {
    let _ = fee_paid(r);
    let _ = tip_paid(r);
    let _ = fungible_vault_changes(r);
    let _ = non_fungible_vaults_touched(r);
    let mut ancestry = Ancestry::default();
    let _ = ancestry.learn_from(r);
    let _ = entity_changes(r, &ancestry);
    let _ = non_fungible_changes(r, &ancestry);
    let _ = (crate::metadata_writes(r), crate::global_entities_created(r));
    let _ = (
        crate::vault_id_changes(r),
        crate::minted_ids(r),
        crate::burned_ids(r),
    );
    let _ = (
        crate::kv_writes(r),
        crate::nf_data_writes(r),
        crate::schema_writes(r),
    );
    let _ = (crate::blueprint_type_writes(r), crate::nf_id_type_writes(r));
    let _ = (crate::kv_type_writes(r), crate::nf_data_type_writes(r));
    let _ = (crate::account_rule_writes(r), crate::locker_claims(r));
    let _ = (crate::original_codes(r), crate::code_touches(r));
    let _ = (crate::substate_writes(r), crate::blueprint_touches(r));
    let _ = crate::vault_balance_writes(r);
    for (node, partitions) in &r.state_changes.substate_level_changes.by_node_id {
        for change in partitions
            .get(&TYPE_INFO)
            .into_iter()
            .flat_map(|p| p.values())
        {
            if let SubstateChangeAction::Create { new } | SubstateChangeAction::Update { new, .. } =
                change
            {
                let _ = crate::vault_resource(node, new);
            }
        }
    }
}

/// The type-info partition every node has (`TypeInfoSubstate` in field 0).
const TYPE_INFO: PartitionNumber = PartitionNumber(0);

#[test]
fn mutated_receipt_bytes_never_panic() {
    let bytes =
        scrypto_encode(&VersionedLedgerTransactionReceipt::from(seed())).unwrap_or_default();
    assert!(decode_receipt(&bytes).is_ok(), "the seed decodes");
    let mut rng = Rng(0x5eed_f2f2);
    let mut decoded = 0;
    for _ in 0..cases() {
        let mut b = bytes.clone();
        mutate(&mut rng, &mut b);
        if let Ok(r) = decode_receipt(&b) {
            decoded += 1;
            derive_everything(&r);
        }
    }
    assert!(
        decoded > 0,
        "some mutants still decode, so the derivations were exercised"
    );
    eprintln!(
        "{decoded} of {} mutants decoded and went through every derivation",
        cases()
    );
}

/// The user transactions' receipts of the mainnet corpus (round changes carry a raw transaction
/// of at most 64 bytes, user transactions of 544 or more).
fn real_user_receipts() -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    for path in radixd_testdata::var_or_mainnet("RADIXD_N10A_PAGES").split(',') {
        let body = radixd_testdata::read(path).unwrap_or_default();
        let first = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["from_state_version"].as_u64())
            .unwrap_or(1);
        let page = radixd_ledger_source::parse_page(&body, first, 1000, 1 << 30).unwrap();
        found.extend(
            page.transactions
                .into_iter()
                .filter(|t| t.raw.len() > 100)
                .map(|t| t.receipt),
        );
    }
    found
}

/// Real receipts, mutated: every derivation must still return, whatever the bytes.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn mutated_real_receipts_never_panic() {
    let seeds = real_user_receipts();
    assert!(
        seeds.len() >= 50,
        "{} user receipts in the corpus",
        seeds.len()
    );
    for r in &seeds {
        derive_everything(&decode_receipt(r).unwrap());
    }
    let mut rng = Rng(0x7ea1_f2f2);
    let mut decoded = 0;
    for _ in 0..cases() {
        let mut b = seeds[rng.below(seeds.len())].clone();
        mutate(&mut rng, &mut b);
        if let Ok(r) = decode_receipt(&b) {
            decoded += 1;
            derive_everything(&r);
        }
    }
    assert!(decoded > 0, "some mutants still decode");
    eprintln!(
        "{decoded} of {} mutants of {} real receipts decoded and went through every derivation",
        cases(),
        seeds.len()
    );
}

#[test]
fn mutated_payloads_inside_a_good_receipt_never_panic() {
    let base = seed();
    let mut rng = Rng(0xf2f2_5eed);
    for _ in 0..cases() {
        let mut r = base.clone();
        for e in &mut r.application_events {
            if rng.below(2) == 0 {
                mutate(&mut rng, &mut e.data);
            }
        }
        for partitions in r
            .state_changes
            .substate_level_changes
            .by_node_id
            .values_mut()
        {
            for fields in partitions.values_mut() {
                for action in fields.values_mut() {
                    match action {
                        SubstateChangeAction::Create { new } => mutate(&mut rng, new),
                        SubstateChangeAction::Update { new, previous } => {
                            mutate(&mut rng, new);
                            mutate(&mut rng, previous);
                        }
                        SubstateChangeAction::Delete { previous } => mutate(&mut rng, previous),
                    }
                }
            }
        }
        derive_everything(&r);
    }
}
