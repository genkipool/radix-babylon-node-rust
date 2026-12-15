use super::*;

#[test]
fn the_data_type_is_the_first_generic_substitution_of_an_object() {
    let local = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([7; 32])),
        LocalTypeId::SchemaLocalIndex(3),
    ));
    let remote = GenericSubstitution::Remote(BlueprintTypeIdentifier {
        package_address: RESOURCE_PACKAGE,
        blueprint_name: "Badges".into(),
        type_name: "Badge".into(),
    });
    assert_eq!(
        data_type(&object(vec![local.clone(), remote.clone()])),
        Some(local.clone())
    );
    assert_eq!(
        data_type(&object(vec![remote.clone()])),
        Some(remote.clone())
    );
    assert_eq!(data_type(&object(vec![])), None);
    // Not an object's TypeInfo, or not one at all.
    let store = kv_store_info(&local, &remote);
    assert_eq!(data_type(&store), None);
    assert_eq!(data_type(&[0x5c, 0x21, 0x00]), None);
}

#[test]
fn a_key_value_store_s_type_info_gives_its_key_and_value_types() {
    let local = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([1; 32])),
        LocalTypeId::SchemaLocalIndex(0),
    ));
    let remote = GenericSubstitution::Local(ScopedTypeId(
        SchemaHash(Hash([2; 32])),
        LocalTypeId::SchemaLocalIndex(3),
    ));
    assert_eq!(
        kv_types(&kv_store_info(&local, &remote)),
        Some((local.clone(), remote.clone()))
    );
    // An object's TypeInfo, or not a TypeInfo: nothing.
    assert_eq!(kv_types(&object(vec![local])), None);
    assert_eq!(kv_types(&[0x5c, 0x21, 0x00]), None);
}

#[test]
fn a_schema_entry_gives_its_schema_and_an_empty_one_nothing() {
    let (local, schema) = generate_full_schema_from_single_type::<Badge, ScryptoCustomSchema>();
    let value: ScryptoValue = scrypto_decode(&scrypto_encode(&schema).unwrap()).unwrap();
    assert_eq!(schema_entry(&entry(Some(value))), Some(schema));
    assert!(matches!(local, LocalTypeId::SchemaLocalIndex(_)));
    assert_eq!(schema_entry(&entry(None)), None);
    // A value that is not a schema, and bytes that are not an entry.
    assert_eq!(
        schema_entry(&entry(Some(ScryptoValue::U8 { value: 1 }))),
        None
    );
    assert_eq!(entry_value(&[0x5c, 0x21, 0x00]), None);
    assert_eq!(
        entry_value(&entry(Some(ScryptoValue::U8 { value: 9 }))),
        Some(vec![0x5c, 0x07, 9])
    );
}

#[test]
fn an_entry_s_payload_is_its_value_with_the_prefix_or_nothing_when_empty() {
    assert_eq!(
        entry_payload(&entry(Some(ScryptoValue::U8 { value: 9 }))),
        Ok(Some(vec![0x5c, 0x07, 9]))
    );
    assert_eq!(entry_payload(&entry(None)), Ok(None));
    assert_eq!(entry_payload(&[0x5c, 0x21, 0x00]), Err(NotAnEntry));
    assert_eq!(entry_payload(&[1, 2, 3]), Err(NotAnEntry));
}
