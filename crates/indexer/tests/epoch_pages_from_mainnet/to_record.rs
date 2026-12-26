//! What the epoch pages need recorded from a Gateway.

use radix_common::address::AddressBech32Encoder;

use super::*;

/// Lists the vaults the epoch pages touch without making them (`VAULT <address>` lines), for
/// `scripts/testdata/epoch-vault-seed.py` to record from a Gateway.
#[test]
#[ignore = "lists what to record; run by hand when the epoch pages change"]
#[allow(
    clippy::print_stdout,
    reason = "the list is the output, piped to the recording script"
)]
fn lists_the_vaults_to_record() {
    use radixd_ingest::{Ancestry, Parent};
    let receipts: Vec<_> = transactions()
        .iter()
        .map(|t| {
            (
                t.state_version,
                radixd_ledger_types::decode_receipt(&t.receipt).unwrap(),
            )
        })
        .collect();
    let any = radix_common::constants::CONSENSUS_MANAGER.into_node_id();
    let mut unknown: Vec<NodeId> = Vec::new();
    let empty_dir = tempfile::tempdir().expect("a temporary directory");
    let empty = Store::open(empty_dir.path(), false).expect("an empty index");
    loop {
        let mut ancestry = Ancestry::default();
        for v in &unknown {
            let owner = Parent {
                node: any,
                partition: radix_common::types::PartitionNumber(MAIN),
            };
            ancestry.seed_vault(*v, owner, radix_common::constants::XRD.into_node_id());
        }
        let Err(e) = radixd_indexer::stretch_batch(&receipts, &mut ancestry, &empty) else {
            break;
        };
        // UnknownOwner(NodeId("…")) or UnknownResource(NodeId("…")): the vault to record.
        let text = format!("{e:?}");
        let hex = text
            .split("Unknown")
            .nth(1)
            .and_then(|x| x.split("(NodeId(\"").nth(1))
            .and_then(|x| x.split('"').next())
            .unwrap_or_else(|| panic!("{text}"));
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        unknown.push(NodeId(bytes.try_into().unwrap()));
    }
    let encoder = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    for v in &unknown {
        println!("VAULT {}", encoder.encode(v.as_bytes()).unwrap());
    }
}
