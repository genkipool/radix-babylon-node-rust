use super::*;
use crate::nf_schema::{
    BLUEPRINT_DEFINITIONS_PARTITION, SCHEMAS_PARTITION, blueprint_definition,
    blueprint_definition_key, object_info, schema_key,
};
use radix_engine_interface::blueprints::package::BlueprintVersionKey;

/// Mainnet's genesis, as the node wrote it: every schema is stored under the key of its own
/// hash, every package blueprint definition under its default version's key, and every
/// `TypeInfo` is an object's or a key-value store's.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn genesis_schemas_and_definitions_sit_under_the_engine_s_keys() {
    let body = radixd_testdata::read(radixd_testdata::mainnet("genesis-1")).unwrap();
    let page = radixd_ledger_source::parse_page(&body, 1, 1000, 1 << 30).unwrap();
    let (mut schemas, mut definitions, mut objects, mut stores) = (0, 0, 0, 0);
    for t in &page.transactions {
        let r = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
        for (node, parts) in &r.state_changes.substate_level_changes.by_node_id {
            let package = node.entity_type() == Some(EntityType::GlobalPackage);
            for (part, changes) in parts {
                for (key, change) in changes {
                    let SubstateChangeAction::Create { new } = change else {
                        continue;
                    };
                    match (part.0, key) {
                        (SCHEMAS_PARTITION, SubstateKey::Map(k)) => {
                            let schema = schema_entry(new).unwrap();
                            assert_eq!(*k, schema_key(&schema.generate_schema_hash()));
                            schemas += 1;
                        }
                        (BLUEPRINT_DEFINITIONS_PARTITION, SubstateKey::Map(k)) if package => {
                            let version = scrypto_decode::<BlueprintVersionKey>(k).unwrap();
                            assert_eq!(version.version, BlueprintVersion::default());
                            assert_eq!(*k, blueprint_definition_key(&version.blueprint));
                            assert!(blueprint_definition(new).is_some());
                            definitions += 1;
                        }
                        (0, SubstateKey::Field(0)) => {
                            if object_info(new).is_some() {
                                objects += 1;
                            } else {
                                assert!(kv_types(new).is_some(), "version {}", t.state_version);
                                stores += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    eprintln!(
        "genesis: {schemas} schemas, {definitions} definitions, {objects} objects, {stores} stores"
    );
    assert!(schemas > 0 && definitions > 0 && objects > 0 && stores > 0);
}
