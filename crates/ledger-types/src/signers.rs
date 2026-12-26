//! Who signed a user's transaction.

use radix_common::crypto::{PublicKey, verify_and_recover_secp256k1};
use radix_common::prelude::*;
use radix_transactions::model::{
    IntentSignatureV1, SignatureWithPublicKeyV1, UserTransaction, UserTransactionHashesV2,
};

/// The keys that signed a committed transaction, each once: its intent's, the notary's when it
/// signs for the intent too, and its subintents'. `hashes` are the transaction's own.
///
/// Signatures are not checked again (the network did, or it would not be on the ledger): an
/// Ed25519 one carries its key, and a Secp256k1 one gives it. `None` when one gives no key.
#[must_use]
pub fn signer_keys(
    user: &UserTransaction,
    hashes: &UserTransactionHashesV2,
) -> Option<IndexSet<PublicKey>> {
    let (intent, notary, subintents) = match user {
        UserTransaction::V1(user) => {
            let header = &user.signed_intent.intent.header;
            let notary = header
                .notary_is_signatory
                .then_some(header.notary_public_key);
            let signatures = &user.signed_intent.intent_signatures.signatures;
            (signatures, notary, &[][..])
        }
        UserTransaction::V2(user) => {
            let signed = &user.signed_transaction_intent;
            let header = &signed.transaction_intent.transaction_header;
            let notary = header
                .notary_is_signatory
                .then_some(header.notary_public_key);
            let signatures = &signed.transaction_intent_signatures.signatures;
            let subintents = &signed.non_root_subintent_signatures.by_subintent[..];
            (signatures, notary, subintents)
        }
    };
    let mut keys = index_set_new();
    for signature in intent {
        keys.insert(key_of(signature, hashes.transaction_intent_hash.as_hash())?);
    }
    keys.extend(notary);
    for (signed, hash) in subintents.iter().zip(&hashes.non_root_subintent_hashes) {
        for signature in &signed.signatures {
            keys.insert(key_of(signature, hash.as_hash())?);
        }
    }
    Some(keys)
}

/// The key of a signature over `signed`.
fn key_of(signature: &IntentSignatureV1, signed: &Hash) -> Option<PublicKey> {
    match &signature.0 {
        SignatureWithPublicKeyV1::Ed25519 { public_key, .. } => Some((*public_key).into()),
        SignatureWithPublicKeyV1::Secp256k1 { signature } => {
            verify_and_recover_secp256k1(signed, signature).map(Into::into)
        }
    }
}

#[cfg(test)]
#[path = "signers_tests.rs"]
mod tests;
