//! Lab tool: `stokenet_subintent_lab <epoch> <discriminator>` prints two notarized Stokenet
//! transactions valid from `epoch` for ten epochs that commit the same subintent, and its hash:
//! the first pays its fee and fails, the second succeeds. For each, the hex and its intent's
//! hash. The network's faucet pays, so it needs no wallet and no funds; the keys are fixed test
//! keys.

#![allow(clippy::print_stdout, reason = "a lab tool")]

use radix_common::crypto::Ed25519PrivateKey;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::XRD;
use radix_common::types::Epoch;
use radix_transactions::builder::{PartialTransactionV2Builder, TransactionV2Builder};
use radix_transactions::model::{IntentHeaderV2, TransactionHeaderV2, TransactionPayload as _};
use radix_transactions::prelude::TransactionHashBech32Encoder;

fn number(text: &str) -> Result<u64, String> {
    text.parse().map_err(|_| format!("not a number: {text}"))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, epoch, discriminator] = args.as_slice() else {
        return Err("usage: stokenet_subintent_lab <epoch> <discriminator>".into());
    };
    let (epoch, discriminator) = (number(epoch)?, number(discriminator)?);
    let network = NetworkDefinition::stokenet();
    let encoder = TransactionHashBech32Encoder::new(&network);
    let notary = Ed25519PrivateKey::from_u64(7).map_err(|()| "not a key".to_owned())?;
    let header = |n: u64| IntentHeaderV2 {
        network_id: network.id,
        start_epoch_inclusive: Epoch::of(epoch),
        end_epoch_exclusive: Epoch::of(epoch.saturating_add(10)),
        min_proposer_timestamp_inclusive: None,
        max_proposer_timestamp_exclusive: None,
        intent_discriminator: discriminator.saturating_add(n),
    };
    let mut child = PartialTransactionV2Builder::new()
        .intent_header(header(0))
        .manifest_builder(|b| b.yield_to_parent(()));
    let subintent = child.subintent_hash();
    let child = child.build();
    for (n, fails) in [(1, true), (2, false)] {
        let mut builder = TransactionV2Builder::new()
            .add_signed_child("child", child.clone())
            .intent_header(header(n))
            .transaction_header(TransactionHeaderV2 {
                notary_public_key: notary.public_key().into(),
                notary_is_signatory: true,
                tip_basis_points: 0,
            })
            .manifest_builder(|b| {
                let b = b.lock_fee_from_faucet().yield_to_child("child", ());
                if fails {
                    b.assert_worktop_contains(XRD, 1)
                } else {
                    b
                }
            });
        let intent = builder.intent_hash();
        let raw = (builder.notarize(&notary).build_minimal())
            .to_raw()
            .map_err(|e| format!("{e:?}"))?;
        let intent = encoder.encode(&intent).map_err(|e| format!("{e:?}"))?;
        println!("{}\n{intent}", hex::encode(raw));
    }
    let subintent = encoder.encode(&subintent).map_err(|e| format!("{e:?}"))?;
    println!("{subintent}");
    Ok(())
}
