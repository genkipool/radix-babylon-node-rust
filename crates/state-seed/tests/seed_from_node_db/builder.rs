use super::*;

pub(crate) fn node(kind: EntityType, n: u8) -> NodeId {
    let mut id = [n; NodeId::LENGTH];
    id[0] = kind as u8;
    NodeId(id)
}

pub(crate) fn db_key(node: &NodeId, partition: u8, sort: &[u8]) -> Vec<u8> {
    let prefix = &hash(node.as_bytes()).0[..20];
    [&[50u8][..], prefix, node.as_bytes(), &[partition], sort].concat()
}

pub(crate) fn roots(n: u8) -> LedgerHashes {
    LedgerHashes {
        state_root: Hash([n; 32]),
        transaction_root: Hash([n + 1; 32]),
        receipt_root: Hash([n + 2; 32]),
    }
}

/// A receipt that, besides an optional epoch change, creates the fungible vaults `created` (in
/// that order) and updates the balance of `vaults`.
/// The ids the non-fungible vault holds, in the order its creating receipt lists them.
pub(crate) const NF_IDS: [u64; 2] = [1, 6];

pub(crate) fn id_key(n: u64) -> Vec<u8> {
    scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()
}

/// The badge's data for #1, live (a value, unlocked): not a burn.
pub(crate) fn live_data(badge: NodeId) -> (Vec<u8>, Vec<u8>) {
    let id = id_key(1);
    let sort = [&hash(&id).0[..20], &id[..]].concat();
    let entry = |d, fields| ScryptoValue::Enum {
        discriminator: d,
        fields,
    };
    let live = scrypto_encode(&entry(
        0,
        vec![ScryptoValue::Tuple {
            fields: vec![
                entry(1, vec![ScryptoValue::U8 { value: 1 }]),
                entry(0, vec![]),
            ],
        }],
    ))
    .unwrap();
    (db_key(&badge, 65, &sort), live)
}

/// A burned id's data entry: `V1 { value: None, lock_status: Locked }`, from plain SBOR values.
pub(crate) fn tombstone() -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![unit(0), unit(1)],
        }],
    })
    .unwrap()
}

pub(crate) fn unit() -> Vec<u8> {
    vec![0x5c, 0x21, 0x00]
}

/// `touched` vaults have a field other than their balance changed (field 1, the frozen flag).
pub(crate) fn receipt_changing(
    epoch_change: bool,
    created: &[NodeId],
    vaults: &[NodeId],
    touched: &[NodeId],
    burned: Option<NodeId>,
    minted: Option<(NodeId, &[u64])>,
    updated: Option<NodeId>,
) -> Vec<u8> {
    let events = if epoch_change {
        vec![ApplicationEvent {
            type_id: EventTypeIdentifier(
                Emitter::Method(CONSENSUS_MANAGER.into_node_id(), ModuleId::Main),
                "EpochChangeEvent".into(),
            ),
            data: Vec::new(),
        }]
    } else {
        Vec::new()
    };
    let mut by_node_id = index_map_new();
    for vault in created {
        let mut fields = index_map_new();
        fields.insert(
            SubstateKey::Field(0),
            SubstateChangeAction::Create {
                new: balance_of(Decimal::ONE),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(64), fields);
        // A non-fungible vault is created holding #1 and then #6.
        if vault.entity_type() == Some(EntityType::InternalNonFungibleVault) {
            let mut ids = index_map_new();
            for n in NF_IDS {
                ids.insert(
                    SubstateKey::Map(id_key(n)),
                    SubstateChangeAction::Create { new: unit() },
                );
            }
            partitions.insert(PartitionNumber(65), ids);
        }
        by_node_id.insert(*vault, partitions);
    }
    // A vault created here is changed by its creation already.
    for vault in vaults.iter().filter(|v| !created.contains(v)) {
        let mut fields = index_map_new();
        fields.insert(
            SubstateKey::Field(0),
            SubstateChangeAction::Update {
                new: balance_of(Decimal::ONE),
                previous: balance_of(Decimal::ZERO),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(64), fields);
        by_node_id.insert(*vault, partitions);
    }
    for vault in touched {
        let mut fields = index_map_new();
        fields.insert(
            SubstateKey::Field(1),
            SubstateChangeAction::Update {
                new: unit(),
                previous: unit(),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(64), fields);
        by_node_id.insert(*vault, partitions);
    }
    if let Some(resource) = burned {
        let mut data = index_map_new();
        data.insert(
            SubstateKey::Map(id_key(9)),
            SubstateChangeAction::Update {
                new: tombstone(),
                previous: unit(),
            },
        );
        let mut partitions = index_map_new();
        partitions.insert(PartitionNumber(65), data);
        by_node_id.insert(resource, partitions);
    }
    if let Some((resource, ids)) = minted {
        let data = by_node_id
            .entry(resource)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(65))
            .or_insert_with(index_map_new);
        for n in ids {
            data.insert(
                SubstateKey::Map(id_key(*n)),
                SubstateChangeAction::Create {
                    new: live_data(resource).1,
                },
            );
        }
    }
    // #1's data written again (what is written does not matter to the seed, only that it is).
    if let Some(resource) = updated {
        by_node_id
            .entry(resource)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(65))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(id_key(1)),
                SubstateChangeAction::Update {
                    new: live_data(resource).1,
                    previous: live_data(resource).1,
                },
            );
    }
    let receipt = LedgerTransactionReceiptV1 {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate { by_node_id },
        },
        application_events: events,
    };
    scrypto_encode(&VersionedLedgerTransactionReceipt::from(receipt)).unwrap()
}

/// A version and the metadata entries (entity, key's SBOR) its receipt creates.
pub(crate) type MetadataCreated = (u64, Vec<(NodeId, Vec<u8>)>);

/// A substate: its key and value as the node stores them.
pub(crate) type Substate = (Vec<u8>, Vec<u8>);

/// `receipt` with the metadata entries `created` lists for `version` created (holding a value,
/// unlocked: what is created does not matter to the seed, only that it is).
pub(crate) fn creating_metadata(
    receipt: Vec<u8>,
    created: &[MetadataCreated],
    version: u64,
) -> Vec<u8> {
    let Some((_, entries)) = created.iter().find(|(at, _)| *at == version) else {
        return receipt;
    };
    let mut r = radixd_ledger_types::decode_receipt(&receipt).unwrap();
    for (entity, key) in entries {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(*entity)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(2))
            .or_insert_with(index_map_new)
            .insert(
                SubstateKey::Map(key.clone()),
                SubstateChangeAction::Create {
                    new: metadata_entry_bytes(Some("x"), false),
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

/// Versions 3 and 4 are round updates (epoch 7, rounds 30 and 31); the rest are not.
pub(crate) fn raw_transaction(version: u64) -> Vec<u8> {
    match version {
        3 | 4 => LedgerTransaction::RoundUpdateV1(Box::new(RoundUpdateTransactionV1 {
            proposer_timestamp_ms: 1_000 * version as i64,
            epoch: Epoch::of(7),
            round: Round::of(27 + version),
            leader_proposal_history: LeaderProposalHistory {
                gap_round_leaders: Vec::new(),
                current_leader: 0,
                is_fallback: false,
            },
        }))
        .to_raw()
        .unwrap()
        .as_slice()
        .to_vec(),
        _ => b"not a round update".to_vec(),
    }
}

pub(crate) fn identifiers(version: u64) -> Vec<u8> {
    let ids = CommittedTransactionIdentifiersV2 {
        transaction_hashes: LedgerTransactionHashesV2 {
            ledger_transaction_hash: LedgerTransactionHash(Hash([9; 32])),
            kinded: KindedTransactionHashesV2::RoundUpdateV1 {
                round_update_hash: RoundUpdateTransactionHash(Hash([8; 32])),
            },
        },
        resultant_ledger_hashes: roots(u8::try_from(version).unwrap()),
        proposer_timestamp_ms: 0,
    };
    scrypto_encode(&VersionedCommittedTransactionIdentifiers::from(ids)).unwrap()
}

pub(crate) fn ancestry(parent: NodeId, partition: u8, root: NodeId) -> Vec<u8> {
    let record = AncestryRecordV1 {
        parent: SubstateReference(parent, PartitionNumber(partition), SubstateKey::Field(0)),
        root: SubstateReference(root, PartitionNumber(5), SubstateKey::Field(0)),
    };
    scrypto_encode(&VersionedAncestryRecord::from(record)).unwrap()
}

#[derive(ScryptoSbor)]
pub(crate) enum BalanceField {
    V1(BalanceFieldV1),
}

#[derive(ScryptoSbor)]
pub(crate) struct BalanceFieldV1 {
    payload: VersionedBalance,
    lock_status: LockStatus,
}

#[derive(ScryptoSbor)]
pub(crate) enum VersionedBalance {
    V1(Decimal),
}

#[derive(ScryptoSbor)]
pub(crate) enum LockStatus {
    Unlocked,
}

pub(crate) fn type_info_naming(resource: NodeId) -> Vec<u8> {
    scrypto_encode(&ScryptoValue::Tuple {
        fields: vec![ScryptoValue::Custom {
            value: ScryptoCustomValue::Reference(Reference(resource)),
        }],
    })
    .unwrap()
}

pub(crate) struct World {
    pub(crate) account: NodeId,
    pub(crate) vault: NodeId,
    pub(crate) nf_vault: NodeId,
    pub(crate) xrd: NodeId,
    pub(crate) amount: Decimal,
}

pub(crate) fn balance_of(amount: Decimal) -> Vec<u8> {
    scrypto_encode(&BalanceField::V1(BalanceFieldV1 {
        payload: VersionedBalance::V1(amount),
        lock_status: LockStatus::Unlocked,
    }))
    .unwrap()
}

/// A `substates` key split as the tree wants it.
pub(crate) fn tree_key(key: &[u8]) -> (Vec<u8>, u8, Vec<u8>) {
    (key[1..51].to_vec(), key[51], key[52..].to_vec())
}

pub(crate) fn updates(sets: &[(Vec<u8>, Vec<u8>)]) -> DatabaseUpdates {
    let mut out = DatabaseUpdates::default();
    for (key, value) in sets {
        let (node_key, partition, sort) = tree_key(key);
        let node = out.node_updates.entry(node_key).or_default();
        let partition = node.partition_updates.entry(partition).or_insert_with(|| {
            PartitionDatabaseUpdates::Delta {
                substate_updates: index_map_new(),
            }
        });
        if let PartitionDatabaseUpdates::Delta { substate_updates } = partition {
            substate_updates.insert(DbSortKey(sort), DatabaseUpdate::Set(value.clone()));
        }
    }
    out
}

/// The node's state tree for versions 1..=5: every substate is written at version 2, and the
/// main vault's balance again at version 4; a clock substate changes at every version so each
/// version has a root, as on a real ledger.
pub(crate) fn write_tree(db: &DB, substates: &[(Vec<u8>, Vec<u8>)], late: &(Vec<u8>, Vec<u8>)) {
    let tree = SerializedInMemoryTreeStore::new();
    let clock_owner = node(EntityType::GlobalConsensusManager, 6);
    let mut previous = None;
    for v in 1..=5u64 {
        let mut sets = vec![(
            db_key(&clock_owner, 1, &[0]),
            vec![u8::try_from(v).unwrap()],
        )];
        match v {
            2 => sets.extend_from_slice(substates),
            4 => sets.push(late.clone()),
            _ => {}
        }
        put_at_next_version(&tree, previous, &updates(&sets));
        previous = Some(v);
    }
    let cf = db.cf_handle(TREE).unwrap();
    for (key, bytes) in tree.memory().iter() {
        let node: TreeNode = scrypto_decode(bytes).unwrap();
        db.put_cf(
            cf,
            key,
            scrypto_encode(&VersionedTreeNode::from(node)).unwrap(),
        )
        .unwrap();
    }
}
