//! Metadata as the node stores it and as receipts write it.

use super::*;

/// `receipt` with the metadata entries `created` lists for `version` created and those
/// `updated` lists updated (holding a value, unlocked: what is written does not matter to the
/// seed, only whether it creates).
pub(crate) fn creating_metadata(
    receipt: Vec<u8>,
    created: &[MetadataCreated],
    updated: &[MetadataCreated],
    version: u64,
) -> Vec<u8> {
    let at = |list: &[MetadataCreated]| {
        list.iter()
            .filter(|(at, _)| *at == version)
            .flat_map(|(_, entries)| entries.iter().cloned())
            .collect::<Vec<_>>()
    };
    let (created, updated) = (at(created), at(updated));
    if created.is_empty() && updated.is_empty() {
        return receipt;
    }
    let mut r = radixd_ledger_types::decode_receipt(&receipt).unwrap();
    let actions = created
        .into_iter()
        .map(|entry| (entry, true))
        .chain(updated.into_iter().map(|entry| (entry, false)));
    for ((entity, key), create) in actions {
        let new = metadata_entry_bytes(Some("x"), false);
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(entity)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(2))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(key),
                if create {
                    SubstateChangeAction::Create { new }
                } else {
                    SubstateChangeAction::Update {
                        previous: new.clone(),
                        new,
                    }
                },
            );
    }
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(r)).unwrap()
}

/// A metadata entry as the engine stores it: `KeyValueEntrySubstate::V1` holding
/// `VersionedMetadataEntry::V1(MetadataValue::String(value))` (`None`: removed), and its lock.
pub(crate) fn metadata_entry_bytes(value: Option<&str>, locked: bool) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::String { value: v.into() }],
            }],
        }],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(u8::from(locked))],
        }],
    })
    .unwrap()
}
