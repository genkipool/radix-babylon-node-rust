//! Lab tool: `stokenet_tx_lab <epoch> <epochs> <nonce> [signed]` prints the hex of a notarized
//! Stokenet transaction valid from `epoch` for `epochs`, and its intent's hash. The network's
//! faucet pays the fee, so it needs no wallet and no funds; the notary's key is a fixed test key.
//! `signed` adds a signature of a second test key: the same intent in another payload.

#![allow(clippy::print_stdout, reason = "a lab tool")]

use radix_common::crypto::Ed25519PrivateKey;
use radix_common::network::NetworkDefinition;
use radix_common::types::Epoch;
use radix_transactions::builder::{ManifestBuilder, TransactionBuilder};
use radix_transactions::model::{TransactionHeaderV1, TransactionPayload as _};
use radix_transactions::prelude::{HasTransactionIntentHash as _, TransactionHashBech32Encoder};
use radix_transactions::validation::TransactionValidator;

fn number<T: std::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("not a number: {text}"))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let (epoch, epochs, nonce, signed) = match args.as_slice() {
        [_, e, n, nonce] => (e, n, nonce, false),
        [_, e, n, nonce, s] if s == "signed" => (e, n, nonce, true),
        _ => return Err("usage: stokenet_tx_lab <epoch> <epochs> <nonce> [signed]".into()),
    };
    let (epoch, epochs) = (number::<u64>(epoch)?, number::<u64>(epochs)?);
    let network = NetworkDefinition::stokenet();
    let key = |n| Ed25519PrivateKey::from_u64(n).map_err(|()| "not a key".to_owned());
    let notary = key(7)?;
    let mut builder = TransactionBuilder::new()
        .header(TransactionHeaderV1 {
            network_id: network.id,
            start_epoch_inclusive: Epoch::of(epoch),
            end_epoch_exclusive: Epoch::of(epoch.saturating_add(epochs)),
            nonce: number(nonce)?,
            notary_public_key: notary.public_key().into(),
            notary_is_signatory: true,
            tip_percentage: 0,
        })
        .manifest(ManifestBuilder::new().lock_fee_from_faucet().build());
    if signed {
        builder = builder.sign(&key(8)?);
    }
    let raw = (builder.notarize(&notary).build())
        .to_raw()
        .map_err(|e| format!("{e:?}"))?;
    let valid = raw
        .validate(&TransactionValidator::new_with_latest_config(&network))
        .map_err(|e| format!("{e:?}"))?;
    let intent = TransactionHashBech32Encoder::new(&network)
        .encode(&valid.transaction_intent_hash())
        .map_err(|e| format!("{e:?}"))?;
    println!("{}\n{intent}", hex::encode(raw));
    Ok(())
}
