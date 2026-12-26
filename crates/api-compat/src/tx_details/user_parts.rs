//! What only a user's transaction has.

use radix_transactions::model::RawNotarizedTransaction;
use radixd_manifest::{ManifestClass, manifest_classes};
use serde_json::{Map, Value, json};

use super::{OptIns, put, str_of, take};
use crate::nf_data::DataError;

/// What only a user's transaction has: its hashes, payload, manifest, message and subintents.
pub(super) fn put_user_parts(
    info: &mut Map<String, Value>,
    mut transaction: Value,
    opt_ins: OptIns,
) -> Result<(), DataError> {
    let is_v2 = match transaction["type"].as_str() {
        Some("User") => false,
        Some("UserV2") => true,
        _ => return Ok(()),
    };
    let mut notarized = take(&mut transaction, "/notarized_transaction");
    let mut intent = if is_v2 {
        take(
            &mut notarized,
            "/signed_transaction_intent/transaction_intent",
        )
    } else {
        take(&mut notarized, "/signed_intent/intent")
    };
    put(info, "payload_hash", take(&mut notarized, "/hash_bech32m"));
    put(info, "intent_hash", take(&mut intent, "/hash_bech32m"));
    let raw = hex::decode(str_of(&notarized, "payload_hex")?).map_err(|_| DataError::Malformed)?;
    let typed = RawNotarizedTransaction::from_vec(raw)
        .into_typed()
        .map_err(|_| DataError::Malformed)?;
    let classes = manifest_classes(&typed);
    let classes: Vec<&str> = classes.into_iter().map(ManifestClass::name).collect();
    put(info, "manifest_classes", json!(classes));
    if opt_ins.raw_hex {
        put(info, "raw_hex", take(&mut notarized, "/payload_hex"));
    }
    let mut core = if is_v2 {
        take(&mut intent, "/root_intent_core")
    } else {
        intent.take()
    };
    put(info, "message", take(&mut core, "/message"));
    if opt_ins.manifest_instructions {
        put(
            info,
            "manifest_instructions",
            take(&mut core, "/instructions"),
        );
    }
    if is_v2 {
        let subintents = match take(&mut intent, "/non_root_subintents") {
            Value::Array(subintents) => subintents,
            _ => Vec::new(),
        };
        let details = subintents
            .into_iter()
            .map(|subintent| subintent_details(subintent, opt_ins))
            .collect::<Vec<_>>();
        put(info, "subintent_details", Value::from(details));
        put(
            info,
            "child_subintent_hashes",
            take(&mut core, "/children_specifiers"),
        );
    }
    Ok(())
}

/// `TransactionSubintentDetails`.
fn subintent_details(mut subintent: Value, opt_ins: OptIns) -> Value {
    let mut core = take(&mut subintent, "/intent_core");
    let mut details = Map::new();
    put(
        &mut details,
        "subintent_hash",
        take(&mut subintent, "/hash_bech32m"),
    );
    if opt_ins.manifest_instructions {
        put(
            &mut details,
            "manifest_instructions",
            take(&mut core, "/instructions"),
        );
    }
    put(&mut details, "message", take(&mut core, "/message"));
    put(
        &mut details,
        "child_subintent_hashes",
        take(&mut core, "/children_specifiers"),
    );
    details.into()
}

#[cfg(test)]
#[path = "user_parts_tests.rs"]
mod tests;
