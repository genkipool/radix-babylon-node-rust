//! A receipt as the node streams it (SBOR of `VersionedLedgerTransactionReceipt`): decoding it
//! and every fact `ingest` takes out of it must end in a value or an error, never a panic, an
//! overflow or a runaway allocation. Each substate the receipt writes goes through the byte
//! decoders too, so they see real shapes, not only random bytes.
#![no_main]

use libfuzzer_sys::fuzz_target;
use radixd_ingest as ingest;

fuzz_target!(|data: &[u8]| {
    let _ = radixd_ledger_types::decode_identifiers(data);
    let _ = radixd_ledger_types::round_update(data);
    let Ok(receipt) = radixd_ledger_types::decode_receipt(data) else {
        return;
    };
    let ancestry = ingest::Ancestry::default();
    let _ = ingest::fee_paid(&receipt);
    let _ = ingest::tip_paid(&receipt);
    let _ = ingest::paying_vaults(&receipt);
    let _ = ingest::network_fee_shares(&receipt);
    let _ = ingest::entity_changes(&receipt, &ancestry);
    let _ = ingest::non_fungible_changes(&receipt, &ancestry);
    let _ = ingest::fungible_vault_changes(&receipt);
    let _ = ingest::fungible_vault_deltas(&receipt);
    let _ = ingest::non_fungible_vault_changes(&receipt);
    let _ = ingest::non_fungible_vaults_touched(&receipt);
    let _ = ingest::vault_creation_order(&receipt);
    let _ = ingest::vault_id_changes(&receipt);
    let _ = ingest::burned_ids(&receipt);
    let _ = ingest::minted_ids(&receipt);
    let _ = ingest::account_rule_writes(&receipt);
    let _ = ingest::locker_claims(&receipt);
    let _ = ingest::vault_balance_writes(&receipt);
    let _ = ingest::metadata_writes(&receipt);
    let _ = ingest::global_entities_created(&receipt);
    let _ = ingest::code_touches(&receipt);
    let _ = ingest::original_codes(&receipt);
    let _ = ingest::blueprint_touches(&receipt);
    let _ = ingest::kv_writes(&receipt);
    let _ = ingest::kv_type_writes(&receipt);
    let _ = ingest::nf_data_writes(&receipt);
    let _ = ingest::nf_data_type_writes(&receipt);
    let _ = ingest::nf_id_type_writes(&receipt);
    let _ = ingest::schema_writes(&receipt);
    let _ = ingest::blueprint_type_writes(&receipt);
    let _ = radixd_ledger_types::is_epoch_change(&receipt);
    let _ = radixd_ledger_types::consensus_receipt_hash(&receipt);
    let mut learned = ingest::Ancestry::default();
    let _ = learned.learn_from(&receipt);
    for write in ingest::substate_writes(&receipt) {
        if let Some(value) = write.value {
            radixd_fuzz::all(&write.node, &write.key, &value);
        }
    }
});
