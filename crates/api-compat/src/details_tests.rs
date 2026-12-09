use radix_common::address::AddressBech32Encoder;
use radix_common::network::NetworkDefinition;
use radix_common::prelude::NodeId;

use super::*;

#[test]
fn a_pre_allocated_account_s_details_are_the_gateway_s() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::stokenet());
    let mut bytes = [7u8; 30];
    bytes[0] = EntityType::GlobalPreallocatedEd25519Account as u8;
    let details = pre_allocated_details(&NodeId(bytes), &enc).unwrap();
    assert_eq!(details["blueprint_name"], "Account");
    assert_eq!(details["state"], json!({"default_deposit_rule": "Accept"}));
    let owner = &details["role_assignments"]["owner"];
    assert_eq!(owner["updater"], "Object");
    let required = &owner["rule"]["access_rule"]["proof_rule"]["requirement"]["non_fungible"];
    // The badge's id is the key hash: the address without its entity byte.
    assert_eq!(
        required["local_id"]["sbor_hex"],
        format!("5cc0021d{}", "07".repeat(29))
    );
    assert_eq!(required["local_id"]["id_type"], "Bytes");
    assert_eq!(
        required["resource_address"],
        enc.encode(ED25519_SIGNATURE_RESOURCE.as_node_id().as_bytes())
            .unwrap()
    );
    let entries = details["role_assignments"]["entries"].as_array().unwrap();
    let names: Vec<_> = entries
        .iter()
        .map(|e| e["role_key"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "securify",
            "metadata_locker",
            "metadata_locker_updater",
            "metadata_setter",
            "metadata_setter_updater"
        ]
    );
    assert_eq!(entries[0]["assignment"]["explicit_rule"], owner["rule"]);
    assert_eq!(
        entries[1]["updater_roles"][0]["name"],
        "metadata_locker_updater"
    );
    assert_eq!(
        entries[2]["updater_roles"][0]["name"],
        "metadata_locker_updater"
    );
}

#[test]
fn a_pre_allocated_identity_has_no_state_and_another_entity_no_details() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let mut bytes = [9u8; 30];
    bytes[0] = EntityType::GlobalPreallocatedSecp256k1Identity as u8;
    let details = pre_allocated_details(&NodeId(bytes), &enc).unwrap();
    assert_eq!(details["blueprint_name"], "Identity");
    assert!(details.get("state").is_none());
    bytes[0] = EntityType::GlobalGenericComponent as u8;
    assert!(pre_allocated_details(&NodeId(bytes), &enc).is_none());
}

#[test]
fn access_rules_are_written_in_the_core_api_s_json() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let xrd = radix_common::constants::XRD;
    let rule = AccessRule::Protected(CompositeRequirement::AnyOf(vec![
        CompositeRequirement::BasicRequirement(BasicRequirement::AmountOf(
            radix_common::math::Decimal::from(5),
            xrd,
        )),
        CompositeRequirement::BasicRequirement(BasicRequirement::CountOf(
            2,
            vec![ResourceOrNonFungible::Resource(xrd)],
        )),
    ]));
    let xrd_address = enc.encode(xrd.as_node_id().as_bytes()).unwrap();
    assert_eq!(
        access_rule_json(&enc, &rule).unwrap(),
        json!({"type": "Protected", "access_rule": {"type": "AnyOf", "access_rules": [
            {"type": "ProofRule", "proof_rule": {"type": "AmountOf", "amount": "5", "resource": xrd_address}},
            {"type": "ProofRule", "proof_rule": {"type": "CountOf", "count": 2, "list": [
                {"type": "Resource", "resource": xrd_address}]}},
        ]}})
    );
    assert_eq!(
        access_rule_json(&enc, &AccessRule::DenyAll).unwrap(),
        json!({"type": "DenyAll"})
    );
    assert_eq!(core_id_type(NonFungibleIdType::RUID), "RUID");
}
