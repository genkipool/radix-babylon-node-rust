//! Manifests made to tell the rules apart where the recorded ones do not. What is expected is
//! what the rules of the Gateway's toolkit (2.3.5) say of each.

use radix_transactions::builder::ManifestBuilder;

use super::super::*;

fn node(kind: EntityType) -> [u8; NodeId::LENGTH] {
    let mut bytes = [7; NodeId::LENGTH];
    bytes[0] = kind as u8;
    bytes
}

fn account() -> ComponentAddress {
    ComponentAddress::new_or_panic(node(EntityType::GlobalAccount))
}

fn component(kind: EntityType) -> ComponentAddress {
    ComponentAddress::new_or_panic(node(kind))
}

fn non_fungible() -> ResourceAddress {
    ResourceAddress::new_or_panic(node(EntityType::GlobalNonFungibleResourceManager))
}

fn classes(build: impl FnOnce(ManifestBuilder) -> ManifestBuilder) -> Vec<&'static str> {
    classes_of(&build(ManifestBuilder::new()).build_no_validate())
        .into_iter()
        .map(ManifestClass::name)
        .collect()
}

fn ids() -> [NonFungibleLocalId; 1] {
    [NonFungibleLocalId::integer(1)]
}

#[test]
fn an_access_controller_may_only_give_its_proof() {
    let calling = |method: &str| {
        let controller = component(EntityType::GlobalAccessController);
        classes(|m| m.call_method(controller, method, ()))
    };
    assert_eq!(calling("create_proof"), ["General"]);
    assert!(calling("stop_timed_recovery").is_empty());
}

#[test]
fn an_allocated_address_is_of_the_native_blueprint_it_is_for() {
    let calling = |package: PackageAddress, blueprint: &str| {
        classes(|m| {
            let m = m.allocate_global_address(package, blueprint, "reservation", "address");
            let lookup = m.name_lookup();
            let (reservation, address) = (
                lookup.address_reservation("reservation"),
                lookup.named_address("address"),
            );
            m.call_function(FAUCET_PACKAGE, "Any", "new", (reservation,))
                .call_method(address, "get_amount", (account(), XRD))
        })
    };
    assert_eq!(calling(LOCKER_PACKAGE, "AccountLocker"), ["General"]);
    assert!(calling(FAUCET_PACKAGE, "AccountLocker").is_empty());
}

/// The validator's `method` given a bucket of all that was withdrawn, and the rest deposited.
fn through_validator(resource: ResourceAddress, method: &str) -> Vec<&'static str> {
    classes(|m| {
        let m = if resource.is_fungible() {
            m.withdraw_from_account(account(), resource, 10)
        } else {
            m.withdraw_non_fungibles_from_account(account(), resource, ids())
        };
        let m = m.take_all_from_worktop(resource, "all");
        let all = m.name_lookup().bucket("all");
        m.call_method(component(EntityType::GlobalValidator), method, (all,))
            .deposit_entire_worktop(account())
    })
}

#[test]
fn each_validator_class_is_of_its_own_method() {
    assert_eq!(
        through_validator(XRD, "stake"),
        ["ValidatorStake", "General"]
    );
    assert_eq!(
        through_validator(XRD, "unstake"),
        ["ValidatorUnstake", "General"]
    );
    assert_eq!(
        through_validator(non_fungible(), "claim_xrd"),
        ["ValidatorClaim", "General"]
    );
    assert_eq!(through_validator(non_fungible(), "unstake"), ["General"]);
}

#[test]
fn a_transfer_takes_from_an_account_and_gives_to_one() {
    let nothing_taken = |m: ManifestBuilder| m.deposit_entire_worktop(account());
    assert_eq!(classes(nothing_taken), ["General"]);
    // Only XRD is taken and none is known to come back, but nothing is staked.
    let empty: Vec<ManifestBucket> = Vec::new();
    let unknown = classes(|m| {
        m.withdraw_from_account(account(), XRD, 0)
            .call_method(account(), "deposit_batch", (empty,))
    });
    assert_eq!(unknown, ["Transfer", "General"]);
    let with_fee = classes(|m| {
        m.lock_fee_and_withdraw_non_fungibles(account(), 1, non_fungible(), ids())
            .deposit_entire_worktop(account())
    });
    assert_eq!(with_fee, ["Transfer", "General"]);
}

/// A stake that brings some of the XRD back is not only a stake.
#[test]
fn what_is_withdrawn_may_not_be_known_to_come_back() {
    let staking = |then: fn(ManifestBuilder) -> ManifestBuilder| {
        classes(|m| {
            let m = m
                .withdraw_from_account(account(), XRD, 10)
                .take_from_worktop(XRD, 6, "part");
            let part = m.name_lookup().bucket("part");
            let validator = component(EntityType::GlobalValidator);
            then(m.call_method(validator, "stake", (part,))).deposit_entire_worktop(account())
        })
    };
    assert_eq!(staking(|m| m), ["General"]);
    // What a pool gives may have any resource but the redeemed one: here at least 1 of another
    // that was withdrawn too, with no known limit.
    let units = ResourceAddress::new_or_panic(node(EntityType::GlobalFungibleResourceManager));
    let redeeming = |then: fn(ManifestBuilder) -> ManifestBuilder| {
        classes(|m| {
            let m = m
                .withdraw_from_account(account(), XRD, 0)
                .withdraw_from_account(account(), units, 10)
                .take_all_from_worktop(units, "all");
            let all = m.name_lookup().bucket("all");
            let pool = component(EntityType::GlobalTwoResourcePool);
            then(m.call_method(pool, "redeem", (all,))).deposit_entire_worktop(account())
        })
    };
    assert_eq!(redeeming(|m| m), ["PoolRedemption", "General"]);
    let asserted = redeeming(|m| m.assert_worktop_contains(XRD, 1));
    assert_eq!(asserted, ["General"]);
}

#[test]
fn paying_a_fee_changes_no_settings_of_the_account() {
    assert_eq!(classes(|m| m.lock_fee(account(), 1)), ["General"]);
}

/// The manifest that allocates an address for `blueprint`, gives its reservation away and then
/// does `then` with the address.
fn with_allocated(
    (package, blueprint): (PackageAddress, &str),
    then: impl FnOnce(ManifestBuilder, ManifestNamedAddress) -> ManifestBuilder,
) -> Vec<&'static str> {
    classes(|m| {
        let m = m.allocate_global_address(package, blueprint, "reservation", "address");
        let lookup = m.name_lookup();
        let reservation = lookup.address_reservation("reservation");
        let address = lookup.named_address("address");
        then(
            m.call_function(FAUCET_PACKAGE, "Any", "new", (reservation,)),
            address,
        )
    })
}

/// An allocated account, access controller or validator is held to the rules of its kind.
#[test]
fn an_allocated_native_component_is_called_by_its_kinds_rules() {
    let account_made = (ACCOUNT_PACKAGE, ACCOUNT_BLUEPRINT);
    let proof = with_allocated(account_made, |m, made| {
        m.create_proof_from_account_of_amount(made, XRD, 1)
    });
    assert_eq!(proof, ["General"]);
    let balance = with_allocated(account_made, |m, made| {
        m.call_method(made, "balance", (XRD,))
    });
    assert!(balance.is_empty());

    let controller = (ACCESS_CONTROLLER_PACKAGE, "AccessController");
    let calling =
        |method: &str| with_allocated(controller, |m, made| m.call_method(made, method, ()));
    assert_eq!(calling("create_proof"), ["General"]);
    assert!(calling("stop_timed_recovery").is_empty());

    let staking = |method: &str| {
        with_allocated(
            (CONSENSUS_MANAGER_PACKAGE, VALIDATOR_BLUEPRINT),
            |m, made| {
                let m = m
                    .withdraw_from_account(account(), XRD, 10)
                    .take_all_from_worktop(XRD, "all");
                let all = m.name_lookup().bucket("all");
                m.call_method(made, method, (all,))
                    .deposit_entire_worktop(account())
            },
        )
    };
    // No class but the general one may call a function.
    assert_eq!(staking("stake"), ["General"]);
    assert!(staking("stake_as_owner").is_empty());
}

#[test]
fn a_burn_is_general_and_a_manifest_that_cannot_run_has_no_class() {
    let burnt = classes(|m| {
        let m = m
            .withdraw_from_account(account(), XRD, 10)
            .take_all_from_worktop(XRD, "all");
        let all = m.name_lookup().bucket("all");
        m.burn_resource(all)
    });
    assert_eq!(burnt, ["General"]);
    let no_such_bucket = classes(|m| m.call_method(account(), "deposit", (ManifestBucket(5),)));
    assert!(no_such_bucket.is_empty());
    let no_such_method = classes(|m| m.call_method(account(), "no_such_method", ()));
    assert!(no_such_method.is_empty());
    assert!(classes(|m| m).is_empty());
}

/// A resource the manifest allocates moves like any other, though it is of no known kind.
#[test]
fn an_allocated_resource_is_withdrawn_and_deposited() {
    let made = (RESOURCE_PACKAGE, FUNGIBLE_RESOURCE_MANAGER_BLUEPRINT);
    let moved = with_allocated(made, |m, resource| {
        let resource = ManifestResourceAddress::Named(resource);
        m.call_method(account(), "withdraw", (resource, Decimal::from(10)))
            .deposit_entire_worktop(account())
    });
    assert_eq!(moved, ["General"]);
}
