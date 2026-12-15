use radix_common::crypto::hash;
use radixd_index_store::Table;

use super::*;

mod fields;
mod nodes;

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut id = [n; NodeId::LENGTH];
    id[0] = kind as u8;
    NodeId(id)
}

/// A `substates` key as the node writes it.
fn db_key(node: &NodeId, partition: u8, sort: &[u8]) -> Vec<u8> {
    let prefix = &hash(node.as_bytes()).0[..20];
    [&[50u8][..], prefix, node.as_bytes(), &[partition], sort].concat()
}

#[derive(ScryptoSbor)]
enum BalanceField {
    V1(BalanceFieldV1),
}

#[derive(ScryptoSbor)]
struct BalanceFieldV1 {
    payload: VersionedBalance,
    lock_status: LockStatus,
}

#[derive(ScryptoSbor)]
enum VersionedBalance {
    V1(Decimal),
}

#[derive(ScryptoSbor)]
enum LockStatus {
    Unlocked,
}

fn balance(amount: Decimal) -> Vec<u8> {
    scrypto_encode(&BalanceField::V1(BalanceFieldV1 {
        payload: VersionedBalance::V1(amount),
        lock_status: LockStatus::Unlocked,
    }))
    .unwrap()
}

fn type_info_naming(resource: NodeId) -> Vec<u8> {
    scrypto_encode(&ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(Reference(resource)),
        }],
    })
    .unwrap()
}

fn ancestry(parent: NodeId, partition: u8, root: NodeId) -> Vec<u8> {
    let record = AncestryRecordV1 {
        parent: SubstateReference(parent, PartitionNumber(partition), SubstateKey::Field(0)),
        root: SubstateReference(root, PartitionNumber(5), SubstateKey::Field(0)),
    };
    scrypto_encode(&VersionedAncestryRecord::from(record)).unwrap()
}

/// A key-value entry holding `value` (unlocked), or empty.
fn kv_entry(value: Option<ScryptoValue>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let option = value.map_or(unit(0), |v| ScryptoValue::Enum {
        discriminator: 1,
        fields: vec![v],
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, unit(0)],
        }],
    })
    .unwrap()
}

fn map_sort(key: &[u8]) -> Vec<u8> {
    [&hash(key).0[..20], key].concat()
}
