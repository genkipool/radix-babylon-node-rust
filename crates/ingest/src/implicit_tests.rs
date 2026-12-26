#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radixd_ledger_types::SubstateChangeAction;
use radixd_ledger_types::test_support::{empty_receipt, receipt_with, test_node};

use super::{
    BLUEPRINT_DEFINITIONS_PARTITION, BlueprintVersionKey, Implied, implied_blueprints,
    implied_by_user,
};

/// The bytes an address or a key is made of.
fn bytes<const N: usize>(text: &str) -> [u8; N] {
    hex::decode(text).unwrap().try_into().unwrap()
}

/// One badge of each kind, as mainnet's Gateway resolves it (asked 2026-12-26).
#[test]
fn badges_are_those_the_gateway_resolves() {
    let ed25519 = "0efbc4e8dff9f4b52b1acb2e53e102ce9b70191745ccdbf11e8fd98ba3f995dc";
    let secp256k1 = "024a17c067ffc0abf194edd2e665a8c994749c3182b785b0b606f386f0e4eb7921";
    let account = "51a73d40d42447bb92a7b4f56ca17bb9c7f924d420331d1ecdeb28411806";
    let machine = "0d0e5cdf7b603aa6cdcf976c48db309364cfccb5b8b93802193da8a79e37";
    let package = "0d9235ed853bee7a60b365cddf60a478aac3096aa62286888e153f45228b";
    let package_of = |text| PackageAddress::try_from(NodeId(bytes(text))).unwrap();
    let cases = [
        (
            Implied::Signer(Ed25519PublicKey(bytes(ed25519)).into()),
            ED25519_SIGNATURE_RESOURCE,
            "002f2994d90ca8e4afc6a14288ffbcd17ad12e36ec7e7e98c57eedc9d2",
        ),
        (
            Implied::Signer(Secp256k1PublicKey(bytes(secp256k1)).into()),
            SECP256K1_SIGNATURE_RESOURCE,
            "000b6c418c5769d8a694ab86908f82b15805f32e13344e9161968b0284",
        ),
        (
            Implied::Caller(GlobalAddress::try_from(NodeId(bytes(account))).unwrap()),
            GLOBAL_CALLER_RESOURCE,
            "002c24bfe72dacdcc8025f63d2f9f5647bf443a6a07b3edaa833a7983de79a62",
        ),
        (
            Implied::Blueprint(BlueprintId::new(&package_of(machine), "GumballMachine")),
            GLOBAL_CALLER_RESOURCE,
            "056837d98ba57f433c6d095219e32d5d89c766788ac1e69e4f1f7262978c03da",
        ),
        (
            Implied::PackageCode(package_of(package)),
            PACKAGE_OF_DIRECT_CALLER_RESOURCE,
            "05274db7a4118cf756f5c5539a44f7699e0c8d037cd7750e555e9e299fe5576a",
        ),
    ];
    for (implied, resource, id) in cases {
        let id = NonFungibleLocalId::bytes(hex::decode(id).unwrap()).unwrap();
        assert_eq!(implied.badge(), NonFungibleGlobalId::new(resource, id));
    }
}

#[test]
fn a_users_transaction_makes_known_its_signers_and_the_global_entities_it_made() {
    let created = |node| {
        let made = SubstateChangeAction::Create { new: vec![1] };
        (node, 0, SubstateKey::Field(0), made)
    };
    let package = test_node(EntityType::GlobalPackage, 1);
    let account = test_node(EntityType::GlobalAccount, 2);
    let receipt = receipt_with([
        created(account),
        created(test_node(EntityType::InternalFungibleVault, 3)),
        created(package),
    ]);
    let key = PublicKey::from(Ed25519PublicKey([4; 32]));
    let caller = |node| Implied::Caller(GlobalAddress::try_from(node).unwrap());
    let expected = [
        Implied::Signer(key),
        caller(account),
        caller(package),
        Implied::PackageCode(PackageAddress::try_from(package).unwrap()),
    ];
    assert_eq!(implied_by_user([key], &receipt), expected);
    assert_eq!(implied_by_user([], &empty_receipt()), []);
}

#[test]
fn only_a_blueprint_definition_written_makes_one_known() {
    let package = test_node(EntityType::GlobalPackage, 1);
    let key = |name: &str| {
        let key = BlueprintVersionKey::new_default(name);
        SubstateKey::Map(scrypto_encode(&key).unwrap())
    };
    let made = || SubstateChangeAction::Create { new: vec![1] };
    let gone = SubstateChangeAction::Delete { previous: vec![1] };
    let definitions = BLUEPRINT_DEFINITIONS_PARTITION;
    let receipt = receipt_with([
        (package, definitions, key("Kept"), made()),
        (package, definitions, key("Gone"), gone),
        (package, definitions, SubstateKey::Map(vec![9]), made()),
        (package, definitions + 1, key("Elsewhere"), made()),
    ]);
    let package = PackageAddress::try_from(package).unwrap();
    let kept = Implied::Blueprint(BlueprintId::new(&package, "Kept"));
    assert_eq!(implied_blueprints(&receipt), [kept]);
}
