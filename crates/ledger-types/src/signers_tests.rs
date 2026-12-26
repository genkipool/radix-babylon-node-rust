#![allow(clippy::unwrap_used, reason = "tests")]

use radix_common::prelude::*;
use radix_transactions::model::{
    LedgerTransaction, PreparationSettings, RawNotarizedTransaction, TransactionPayload as _,
    UserTransaction,
};
use radix_transactions::validation::{TransactionValidationConfig, TransactionValidator};

use super::signer_keys;

/// The keys the engine's own validator finds, once it has checked every signature.
fn validated(user: &UserTransaction) -> IndexSet<PublicKey> {
    let validator = TransactionValidator::new_with_static_config_network_agnostic(
        TransactionValidationConfig::latest(),
    );
    match user {
        UserTransaction::V1(user) => user.prepare_and_validate(&validator).unwrap().signer_keys,
        UserTransaction::V2(user) => {
            let valid = user.prepare_and_validate(&validator).unwrap();
            let subintents = valid.non_root_subintents_info.into_iter();
            let mut keys = valid.transaction_intent_info.signer_keys;
            keys.extend(subintents.flat_map(|info| info.signer_keys));
            keys
        }
    }
}

/// Real transactions of both versions, as the mainnet and Stokenet Gateways gave them.
#[test]
fn the_keys_are_those_the_engine_validates() {
    let cases: Vec<String> = serde_json::from_str(include_str!("user_transactions.json")).unwrap();
    let mut found = Vec::new();
    for case in cases {
        let raw = RawNotarizedTransaction::from_vec(hex::decode(case).unwrap());
        let user = raw.into_typed().unwrap();
        let ledger = match user.clone() {
            UserTransaction::V1(user) => LedgerTransaction::UserV1(Box::new(user)),
            UserTransaction::V2(user) => LedgerTransaction::UserV2(Box::new(user)),
        };
        let prepared = ledger.to_raw().unwrap();
        let prepared = prepared.prepare(&PreparationSettings::latest()).unwrap();
        let hashes = prepared.create_hashes();
        let keys = signer_keys(&user, hashes.as_user().unwrap()).unwrap();
        assert_eq!(keys, validated(&user));
        found.push((matches!(user, UserTransaction::V2(_)), keys));
    }
    assert!(found.iter().any(|(v2, keys)| *v2 && !keys.is_empty()));
    assert!(found.iter().any(|(v2, keys)| !*v2 && !keys.is_empty()));
}
