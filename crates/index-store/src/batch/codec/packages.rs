//! The tables of packages: their blueprints' and codes' writes, named types and schemas.

/// A `package_blueprint_touch` or `package_code_touch` key: the package ‖ the state version ‖
/// the place.
#[must_use]
pub fn package_touch_key(package: &[u8], version: u64, place: u32) -> Vec<u8> {
    [
        package,
        &version.to_be_bytes()[..],
        &place.to_be_bytes()[..],
    ]
    .concat()
}

/// A [`package_touch_key`] back into (package, version, place); `None` when malformed.
#[must_use]
pub fn decode_package_touch_key(key: &[u8]) -> Option<([u8; 30], u64, u32)> {
    let (package, rest) = key.split_first_chunk::<30>()?;
    let (version, place) = super::decode_first_seen(rest)?;
    Some((*package, version, place))
}

/// A `blueprint_type` key: the package ‖ the blueprint's name ‖ 0 ‖ the type's name.
#[must_use]
pub fn blueprint_type_key(package: &[u8], blueprint: &str, type_name: &str) -> Vec<u8> {
    [package, blueprint.as_bytes(), &[0], type_name.as_bytes()].concat()
}

/// A `BlueprintType` value: the schema's hash ‖ the type's id (SBOR).
#[must_use]
pub fn blueprint_type_value(schema: &[u8; 32], type_id: &[u8]) -> Vec<u8> {
    [schema, type_id].concat()
}

/// A `BlueprintType` value back into (schema hash, type id); `None` when malformed.
#[must_use]
pub fn decode_blueprint_type(value: &[u8]) -> Option<([u8; 32], &[u8])> {
    let (schema, type_id) = value.split_first_chunk::<32>()?;
    Some((*schema, type_id))
}

/// A `Schema` key: the node holding the schema ‖ the schema's hash.
#[must_use]
pub fn schema_row_key(node: &[u8], hash: &[u8; 32]) -> Vec<u8> {
    [node, hash].concat()
}

/// A `PackageCodeTouch` value: the code's hash ‖ 1 when the write deleted it.
#[must_use]
pub fn code_touch_value(hash: &[u8; 32], deleted: bool) -> Vec<u8> {
    [&hash[..], &[u8::from(deleted)]].concat()
}

/// A `PackageCodeTouch` value back into (code hash, deleted); `None` when malformed.
#[must_use]
pub fn decode_code_touch(value: &[u8]) -> Option<([u8; 32], bool)> {
    match value.split_first_chunk::<32>()? {
        (hash, [deleted @ (0 | 1)]) => Some((*hash, *deleted == 1)),
        _ => None,
    }
}
