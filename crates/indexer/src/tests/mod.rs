use radixd_ledger_types::{ByPartition, BySubstate, LedgerStateChanges, LedgerTransactionOutcome};

use super::*;

mod balances;
mod ids;
mod kv;
mod malformed_rows;
mod mints_data;
mod supply;

fn empty_receipt() -> LedgerTransactionReceipt {
    LedgerTransactionReceipt {
        outcome: LedgerTransactionOutcome::Success,
        state_changes: LedgerStateChanges {
            partition_level_changes: ByPartition {
                by_node_id: index_map_new(),
            },
            substate_level_changes: BySubstate {
                by_node_id: index_map_new(),
            },
        },
        application_events: vec![],
    }
}

fn node(kind: EntityType, n: u8) -> NodeId {
    let mut bytes = [n; NodeId::LENGTH];
    bytes[0] = kind as u8;
    NodeId(bytes)
}

/// A receipt moving ids `(n, deposited)` in and out of `vault`.
fn ids(vault: NodeId, changes: &[(u64, bool)]) -> LedgerTransactionReceipt {
    use radixd_ledger_types::SubstateChangeAction::{Create, Delete};
    let mut r = empty_receipt();
    let mut keys = index_map_new();
    for (n, deposited) in changes {
        let key = SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(*n)).unwrap());
        let unit = vec![0x5c, 0x21, 0x00];
        let change = if *deposited {
            Create { new: unit }
        } else {
            Delete { previous: unit }
        };
        keys.insert(key, change);
    }
    let mut parts = index_map_new();
    parts.insert(PartitionNumber(65), keys);
    r.state_changes
        .substate_level_changes
        .by_node_id
        .insert(vault, parts);
    r
}

/// (first seen, place, held, id) of the vault's ids, newest first.
fn order(store: &Store, vault: &NodeId) -> Vec<(u64, u32, bool, NonFungibleLocalId)> {
    store
        .scan_prefix_rev(Table::NfOrder, vault.as_bytes(), None, 100)
        .unwrap()
        .into_iter()
        .map(|(key, value)| {
            let first = u64::from_be_bytes(key[30..38].try_into().unwrap());
            let place = u32::from_be_bytes(key[38..42].try_into().unwrap());
            let (held, id) = radixd_index_store::decode_nf_order_value(&value).unwrap();
            (first, place, held, scrypto_decode(id).unwrap())
        })
        .collect()
}

/// A receipt burning id `n` of `resource`: its data entry emptied and locked
/// (`V1 { value: None, lock_status: Locked }`, built from plain SBOR values).
fn burn(resource: NodeId, n: u64) -> LedgerTransactionReceipt {
    use radixd_ledger_types::SubstateChangeAction::Update;
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let tombstone = scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![unit(0), unit(1)],
        }],
    })
    .unwrap();
    let mut r = empty_receipt();
    let mut keys = index_map_new();
    keys.insert(
        SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(n)).unwrap()),
        Update {
            new: tombstone,
            previous: vec![0x5c, 0x21, 0x00],
        },
    );
    let mut parts = index_map_new();
    parts.insert(PartitionNumber(65), keys);
    r.state_changes
        .substate_level_changes
        .by_node_id
        .insert(resource, parts);
    r
}

/// Adds to `receipt` a blueprint definition of `package` naming `ticket`, and `nft`'s
/// `TypeInfo` with `data_type`.
fn add_types(
    receipt: &mut LedgerTransactionReceipt,
    (nft, package): (NodeId, NodeId),
    ticket: ScopedTypeId,
    data_type: GenericSubstitution,
) {
    use radix_engine_interface::blueprints::package::BlueprintVersionKey;
    use radixd_ledger_types::SubstateChangeAction::Create;
    let as_value = |bytes: Vec<u8>| scrypto_decode::<ScryptoValue>(&bytes).unwrap();
    let v1 = |bytes| ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![as_value(bytes)],
    };
    let kv = |value: ScryptoValue| {
        scrypto_encode(&ScryptoValue::Enum {
            discriminator: 0,
            fields: vec![ScryptoValue::Tuple {
                fields: vec![
                    ScryptoValue::Enum {
                        discriminator: 1,
                        fields: vec![value],
                    },
                    ScryptoValue::Enum {
                        discriminator: 0,
                        fields: vec![],
                    },
                ],
            }],
        })
        .unwrap()
    };
    let (definition, info) = type_fixtures(ticket, data_type);
    let mut defined = index_map_new();
    defined.insert(
        SubstateKey::Map(scrypto_encode(&BlueprintVersionKey::new_default("Shop")).unwrap()),
        Create {
            new: kv(v1(scrypto_encode(&definition).unwrap())),
        },
    );
    let mut package_parts = index_map_new();
    package_parts.insert(PartitionNumber(65), defined);
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .insert(package, package_parts);
    let mut type_info = index_map_new();
    type_info.insert(
        SubstateKey::Field(0),
        Create {
            new: scrypto_encode(&v1(scrypto_encode(&info).unwrap())).unwrap(),
        },
    );
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .get_mut(&nft)
        .unwrap()
        .insert(PartitionNumber(0), type_info);
    let mut id_type = index_map_new();
    id_type.insert(
        SubstateKey::Field(0),
        Create {
            new: scrypto_encode(&ScryptoValue::Enum {
                discriminator: 0,
                fields: vec![ScryptoValue::Tuple {
                    fields: vec![
                        v1(vec![0x5c, 0x22, 0x02, 0x00]),
                        as_value(vec![0x5c, 0x22, 0x00, 0x00]),
                    ],
                }],
            })
            .unwrap(),
        },
    );
    receipt
        .state_changes
        .substate_level_changes
        .by_node_id
        .get_mut(&nft)
        .unwrap()
        .insert(PartitionNumber(64), id_type);
}

/// A receipt writing `changes` to key-value store entries (store, key byte, change).
fn kv_receipt(
    changes: Vec<(NodeId, u8, radixd_ledger_types::SubstateChangeAction)>,
) -> LedgerTransactionReceipt {
    let mut r = empty_receipt();
    for (kv, key, change) in changes {
        r.state_changes
            .substate_level_changes
            .by_node_id
            .entry(kv)
            .or_insert_with(index_map_new)
            .entry(PartitionNumber(64))
            .or_insert_with(index_map_new)
            .insert(SubstateKey::Map(scrypto_encode(&key).unwrap()), change);
    }
    r
}

/// A blueprint definition naming `ticket`, and a resource's object info whose data type is
/// `data_type`.
fn type_fixtures(
    ticket: ScopedTypeId,
    data_type: GenericSubstitution,
) -> (
    radix_engine_interface::blueprints::package::BlueprintDefinition,
    radix_engine_interface::types::ObjectInfo,
) {
    use radix_engine_interface::blueprints::package::{
        BlueprintDefinition, BlueprintInterface, BlueprintType, BlueprintVersion,
        IndexedStateSchema,
    };
    use radix_engine_interface::types::{BlueprintInfo, ObjectInfo, ObjectType, OuterObjectInfo};
    let definition = BlueprintDefinition {
        interface: BlueprintInterface {
            blueprint_type: BlueprintType::Outer,
            is_transient: false,
            generics: vec![],
            feature_set: index_set_new(),
            state: IndexedStateSchema {
                fields: None,
                collections: vec![],
                num_logical_partitions: 0,
            },
            functions: index_map_new(),
            events: index_map_new(),
            types: [("Ticket".to_string(), ticket)].into_iter().collect(),
        },
        function_exports: index_map_new(),
        hook_exports: index_map_new(),
    };
    let info = ObjectInfo {
        blueprint_info: BlueprintInfo {
            blueprint_id: BlueprintId::new(&RESOURCE_PACKAGE, "NonFungibleResourceManager"),
            blueprint_version: BlueprintVersion::default(),
            outer_obj_info: OuterObjectInfo::None,
            features: index_set_new(),
            generic_substitutions: vec![data_type],
        },
        object_type: ObjectType::Global {
            modules: index_map_new(),
        },
    };
    (definition, info)
}

/// A key-value entry substate holding a `u8` (unlocked), or empty and locked (burned).
fn kv_entry(value: Option<u8>) -> Vec<u8> {
    let unit = |d| ScryptoValue::Enum {
        discriminator: d,
        fields: vec![],
    };
    let (option, lock) = value.map_or((unit(0), unit(1)), |v| {
        let some = ScryptoValue::Enum {
            discriminator: 1,
            fields: vec![ScryptoValue::U8 { value: v }],
        };
        (some, unit(0))
    });
    scrypto_encode(&ScryptoValue::Enum {
        discriminator: 0,
        fields: vec![ScryptoValue::Tuple {
            fields: vec![option, lock],
        }],
    })
    .unwrap()
}

/// A receipt minting `ns` of `resource`, in that order (created data entries).
fn mint(resource: NodeId, ns: &[u64]) -> LedgerTransactionReceipt {
    let mut r = empty_receipt();
    let mut keys = index_map_new();
    for n in ns {
        keys.insert(
            SubstateKey::Map(scrypto_encode(&NonFungibleLocalId::integer(*n)).unwrap()),
            radixd_ledger_types::SubstateChangeAction::Create {
                new: kv_entry(Some(1)),
            },
        );
    }
    let mut parts = index_map_new();
    parts.insert(PartitionNumber(65), keys);
    r.state_changes
        .substate_level_changes
        .by_node_id
        .insert(resource, parts);
    r
}

/// A fungible vault's balance field holding `amount`, as the engine encodes it:
/// `V1({ payload: V1(amount), lock_status: Unlocked })`.
fn balance_field(amount: Decimal) -> Vec<u8> {
    let variant = |fields| ScryptoValue::Enum {
        discriminator: 0,
        fields,
    };
    let value = variant(vec![ScryptoValue::Tuple {
        fields: vec![
            variant(vec![ScryptoValue::Custom {
                value: ScryptoCustomValue::Decimal(amount),
            }]),
            variant(vec![]),
        ],
    }]);
    scrypto_encode(&value).unwrap()
}

fn balance(
    vault: NodeId,
    change: radixd_ledger_types::SubstateChangeAction,
) -> LedgerTransactionReceipt {
    let mut r = empty_receipt();
    let mut fields = index_map_new();
    fields.insert(SubstateKey::Field(0), change);
    let mut parts = index_map_new();
    parts.insert(PartitionNumber(64), fields);
    r.state_changes
        .substate_level_changes
        .by_node_id
        .insert(vault, parts);
    r
}
