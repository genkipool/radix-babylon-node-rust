//! Manifests made for the calls the recorded transactions do not have. What is expected is what
//! the toolkit's analysers (2.3.5) say of each.

use radix_common::manifest_args;
use radix_transactions::builder::ManifestBuilder;
use radix_transactions::model::{InstructionV1, InstructionsV1};

use super::super::*;

fn node(kind: EntityType, tail: u8) -> [u8; NodeId::LENGTH] {
    let mut bytes = [tail; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes
}

fn component(kind: EntityType) -> ComponentAddress {
    ComponentAddress::new_or_panic(node(kind, 7))
}

fn account() -> ComponentAddress {
    component(EntityType::GlobalAccount)
}

fn badge() -> ResourceAddress {
    ResourceAddress::new_or_panic(node(EntityType::GlobalNonFungibleResourceManager, 9))
}

fn try_uses(build: impl FnOnce(ManifestBuilder) -> ManifestBuilder) -> Option<ManifestUses> {
    let manifest = build(ManifestBuilder::new()).build_no_validate();
    uses_of(&manifest, &InstructionsV1(manifest.instructions.clone()))
}

fn uses(build: impl FnOnce(ManifestBuilder) -> ManifestBuilder) -> ManifestUses {
    try_uses(build).unwrap()
}

/// Whether a manifest has a call only the owner of `account()` may make.
fn is_owners(build: impl FnOnce(ManifestBuilder) -> ManifestBuilder) -> bool {
    let owners = uses(build).owner_calls;
    assert!(owners.is_empty() || owners == BTreeSet::from([account().into_node_id()]));
    !owners.is_empty()
}

#[test]
fn claiming_from_a_locker_is_the_claimants_call() {
    let locker = component(EntityType::GlobalAccountLocker);
    let amount = Decimal::ONE;
    assert!(is_owners(|m| m.call_method(
        locker,
        "claim",
        manifest_args!(account(), XRD, amount)
    )));
    let ids = BTreeSet::from([NonFungibleLocalId::integer(1)]);
    assert!(is_owners(|m| m.call_method(
        locker,
        "claim_non_fungibles",
        manifest_args!(account(), badge(), ids)
    )));
    assert!(!is_owners(|m| m.call_method(
        locker,
        "get_amount",
        manifest_args!(account(), XRD)
    )));
}

#[test]
fn an_accounts_metadata_roles_and_royalties_are_its_owners() {
    assert!(is_owners(|m| m.set_metadata(account(), "name", "x")));
    assert!(is_owners(|m| m.lock_metadata(account(), "name")));
    assert!(is_owners(|m| m.call_metadata_method(
        account(),
        "remove",
        manifest_args!("name")
    )));
    assert!(!is_owners(|m| m.call_metadata_method(
        account(),
        "get",
        manifest_args!("name")
    )));
    assert!(is_owners(|m| m.set_owner_role(account(), rule!(deny_all))));
    assert!(is_owners(|m| m.lock_owner_role(account())));
    assert!(is_owners(|m| m.set_main_role(
        account(),
        "securify",
        rule!(deny_all)
    )));
    assert!(!is_owners(|m| m.get_role(
        account(),
        ModuleId::Main,
        RoleKey::new("securify")
    )));
    assert!(is_owners(|m| m.claim_component_royalties(account())));
    // Of another component they are no account's.
    let other = component(EntityType::GlobalGenericComponent);
    assert!(!is_owners(|m| m
        .set_metadata(other, "name", "x")
        .claim_component_royalties(other)
        .lock_owner_role(other)));
}

#[test]
fn only_a_deposit_that_may_be_refused_needs_no_owner() {
    let empty: Vec<ManifestBucket> = Vec::new();
    for (method, owners) in [
        ("deposit_batch", true),
        ("try_deposit_batch_or_abort", false),
        ("try_deposit_batch_or_refund", false),
    ] {
        let given = uses(|m| {
            if owners {
                m.call_method(account(), method, manifest_args!(empty.clone()))
            } else {
                let badge = None::<NonFungibleGlobalId>;
                m.call_method(account(), method, manifest_args!(empty.clone(), badge))
            }
        });
        let called = BTreeSet::from([account().into_node_id()]);
        assert_eq!(given.deposited_into, called, "{method}");
        assert_eq!(!given.owner_calls.is_empty(), owners, "{method}");
        assert!(given.withdrawn_from.is_empty(), "{method}");
    }
}

#[test]
fn reading_an_account_is_no_owners_call_and_burning_is() {
    assert!(!is_owners(|m| m.call_method(
        account(),
        "balance",
        manifest_args!(XRD)
    )));
    let burning = uses(|m| m.burn_in_account(account(), XRD, 1));
    assert_eq!(burning.owner_calls.len(), 1);
    assert!(burning.withdrawn_from.is_empty());
    assert_eq!(burning.resources, BTreeSet::from([XRD.into_node_id()]));
}

#[test]
fn a_proof_is_of_a_badge_and_the_fee_is_not() {
    let shown = uses(|m| {
        m.lock_fee(account(), 1)
            .create_proof_from_account_of_non_fungibles(
                account(),
                badge(),
                [NonFungibleLocalId::integer(1)],
            )
    });
    assert_eq!(shown.badges, BTreeSet::from([badge().into_node_id()]));
    assert_eq!(shown.badges, shown.resources);
}

/// An account the manifest allocates has no address to find it by; what its calls name does.
#[test]
fn an_allocated_account_is_not_among_the_accounts() {
    let made = uses(|m| {
        let m = m.allocate_global_address(ACCOUNT_PACKAGE, "Account", "reservation", "address");
        let address = m.name_lookup().named_address("address");
        m.create_proof_from_account_of_amount(address, XRD, 1)
    });
    let xrd = BTreeSet::from([XRD.into_node_id()]);
    assert_eq!(made.badges, xrd);
    assert_eq!(
        made,
        ManifestUses {
            badges: xrd.clone(),
            resources: xrd,
            ..ManifestUses::default()
        }
    );
}

#[test]
fn a_call_that_does_not_read_has_no_uses() {
    assert_eq!(
        try_uses(|m| m.call_method(account(), "withdraw", manifest_args!())),
        None
    );
}

#[test]
fn a_value_cut_short_has_no_resources_to_give() {
    let whole = manifest_encode(&vec![ManifestAddress::Static(XRD.into_node_id()); 2]).unwrap();
    assert_eq!(resources_in(&whole).unwrap().len(), 1);
    assert_eq!(resources_in(&whole[..whole.len() - 1]), None);
}

/// Nothing is known of a call to an address the manifest never allocated.
#[test]
fn a_call_to_an_address_never_allocated_is_no_use() {
    let unknown = ManifestGlobalAddress::Named(ManifestNamedAddress(3));
    let mut instructions = ManifestBuilder::new()
        .lock_fee(account(), 1)
        .build_no_validate();
    for instruction in &mut instructions.instructions {
        if let InstructionV1::CallMethod(call) = instruction {
            call.address = unknown;
        }
    }
    let encodable = InstructionsV1(instructions.instructions.clone());
    assert_eq!(
        uses_of(&instructions, &encodable),
        Some(ManifestUses::default())
    );
}

/// A claimant or a badge the manifest allocates has no address to find it by.
#[test]
fn an_allocated_claimant_or_badge_is_not_told() {
    let locker = component(EntityType::GlobalAccountLocker);
    let claimed = uses(|m| {
        let m = m.allocate_global_address(ACCOUNT_PACKAGE, "Account", "reservation", "address");
        let claimant = ManifestComponentAddress::Named(m.name_lookup().named_address("address"));
        m.call_method(locker, "claim", manifest_args!(claimant, XRD, Decimal::ONE))
    });
    assert_eq!(claimed.owner_calls, BTreeSet::new());
    let shown = uses(|m| {
        let m = m.allocate_global_address(
            RESOURCE_PACKAGE,
            FUNGIBLE_RESOURCE_MANAGER_BLUEPRINT,
            "reservation",
            "address",
        );
        let resource = ManifestResourceAddress::Named(m.name_lookup().named_address("address"));
        let amount = manifest_args!(resource, Decimal::ONE);
        m.call_method(account(), "create_proof_of_amount", amount)
    });
    let owner = BTreeSet::from([account().into_node_id()]);
    assert_eq!((shown.owner_calls, shown.badges), (owner, BTreeSet::new()));
}
