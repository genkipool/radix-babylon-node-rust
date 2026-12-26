#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{AuthConfig, FunctionAuth, MethodAuthTemplate};
use radix_engine_interface::prelude::{
    AccessRule, BasicRequirement, CompositeRequirement, ResourceOrNonFungible,
};
use radixd_ledger_types::SubstateChangeAction;
use radixd_ledger_types::test_support::{receipt_with, test_node};

use super::{role_badges, rule_badges, substate_badges};
use crate::account_rules::tests::stored;
use crate::{OWNER_ROLE_PARTITION, PACKAGE_AUTH_TEMPLATE_PARTITION, ROLE_RULES_PARTITION};

fn resource(n: u8) -> ResourceAddress {
    let node = test_node(EntityType::GlobalFungibleResourceManager, n);
    ResourceAddress::try_from(node.as_bytes()).unwrap()
}

fn fungible(n: u8) -> ResourceOrNonFungible {
    ResourceOrNonFungible::Resource(resource(n))
}

fn id(n: u8, id: u64) -> ResourceOrNonFungible {
    let local = NonFungibleLocalId::integer(id);
    ResourceOrNonFungible::NonFungible(NonFungibleGlobalId::new(resource(n), local))
}

fn asks(basic: BasicRequirement) -> CompositeRequirement {
    CompositeRequirement::BasicRequirement(basic)
}

fn rule(badge: ResourceOrNonFungible) -> AccessRule {
    AccessRule::Protected(asks(BasicRequirement::Require(badge)))
}

fn role_entry(rule: &AccessRule) -> Vec<u8> {
    stored(Some(scrypto_encode(rule).unwrap()), false)
}

fn create(new: Vec<u8>) -> SubstateChangeAction {
    SubstateChangeAction::Create { new }
}

fn map_key(n: u8) -> SubstateKey {
    SubstateKey::Map(vec![n])
}

#[test]
fn every_kind_of_requirement_names_its_badges_once() {
    let nested = CompositeRequirement::AnyOf(vec![
        asks(BasicRequirement::Require(fungible(1))),
        CompositeRequirement::AllOf(vec![
            asks(BasicRequirement::AmountOf(Decimal::from(3), resource(2))),
            asks(BasicRequirement::CountOf(1, vec![id(3, 1), id(3, 2)])),
        ]),
        asks(BasicRequirement::AllOf(vec![fungible(4), fungible(1)])),
        asks(BasicRequirement::AnyOf(vec![id(5, 7)])),
    ]);
    let found: Vec<_> = rule_badges(&AccessRule::Protected(nested))
        .into_iter()
        .collect();
    let expected = [
        fungible(1),
        fungible(2),
        id(3, 1),
        id(3, 2),
        fungible(4),
        id(5, 7),
    ];
    assert_eq!(found, expected);
    assert!(rule_badges(&AccessRule::AllowAll).is_empty());
    assert!(rule_badges(&AccessRule::DenyAll).is_empty());
}

#[test]
fn only_a_packages_function_rules_count_in_its_auth_templates() {
    let package = test_node(EntityType::GlobalPackage, 1);
    let component = test_node(EntityType::GlobalGenericComponent, 1);
    let template = |function_auth| {
        let config = AuthConfig {
            function_auth,
            method_auth: MethodAuthTemplate::AllowAll,
        };
        stored(Some(scrypto_encode(&config).unwrap()), false)
    };
    let rules = FunctionAuth::AccessRules(indexmap! {
        "a".to_owned() => rule(fungible(1)),
        "b".to_owned() => rule(id(2, 9)),
    });
    let of = |node, substate: &[u8]| {
        substate_badges(node, PACKAGE_AUTH_TEMPLATE_PARTITION, substate)
            .map(|badges| badges.into_iter().collect::<Vec<_>>())
    };
    let ruled = template(rules);
    assert_eq!(of(&package, &ruled), Ok(vec![fungible(1), id(2, 9)]));
    assert_eq!(of(&component, &ruled), Ok(vec![]));
    assert_eq!(of(&package, &template(FunctionAuth::AllowAll)), Ok(vec![]));
    assert_eq!(of(&package, &template(FunctionAuth::RootOnly)), Ok(vec![]));
    assert_eq!(of(&package, &stored(None, false)), Ok(vec![]));
}

#[test]
fn created_rules_come_before_updated_ones_and_deleted_ones_ask_for_nothing() {
    let [a, b, c] = [1, 2, 3].map(|n| test_node(EntityType::GlobalGenericComponent, n));
    let new = role_entry(&rule(fungible(1)));
    let previous = role_entry(&rule(fungible(9)));
    let update = SubstateChangeAction::Update {
        new: new.clone(),
        previous: previous.clone(),
    };
    let receipt = receipt_with([
        (a, ROLE_RULES_PARTITION, map_key(1), update),
        (b, ROLE_RULES_PARTITION, map_key(1), create(new.clone())),
        (b, ROLE_RULES_PARTITION, map_key(2), create(new)),
        (
            c,
            ROLE_RULES_PARTITION,
            map_key(1),
            SubstateChangeAction::Delete { previous },
        ),
    ]);
    let expected = vec![(b, fungible(1)), (a, fungible(1))];
    assert_eq!(role_badges(&receipt), Ok(expected));
}

#[test]
fn an_internal_nodes_partitions_are_not_rules_and_a_broken_rule_is_refused() {
    let vault = test_node(EntityType::InternalKeyValueStore, 1);
    let component = test_node(EntityType::GlobalGenericComponent, 1);
    for partition in [OWNER_ROLE_PARTITION, ROLE_RULES_PARTITION] {
        assert_eq!(
            substate_badges(&vault, partition, b"no"),
            Ok(index_set_new())
        );
        assert!(substate_badges(&component, partition, b"no").is_err());
    }
    // Entries as the engine stores them, holding a number where a rule belongs.
    let package = test_node(EntityType::GlobalPackage, 1);
    let number = stored(Some(scrypto_encode(&7u8).unwrap()), false);
    for (node, partition) in [
        (&component, ROLE_RULES_PARTITION),
        (&package, PACKAGE_AUTH_TEMPLATE_PARTITION),
    ] {
        assert!(substate_badges(node, partition, &number).is_err());
    }
    assert_eq!(
        substate_badges(&component, ROLE_RULES_PARTITION, &stored(None, false)),
        Ok(index_set_new())
    );
}

/// A badge as the Gateway names it: its resource, and its id when it is a non-fungible.
type Named = (String, Option<String>);

/// The entities each badge of the corpus' genesis and package pages is asked for by, against the
/// mainnet Gateway's `/extensions/entities-by-role-requirement/lookup` (recorded 2026-12-26 and
/// cut to those pages' versions): the same ones, at the same versions and in the same order.
#[test]
#[cfg_attr(miri, ignore = "reads the zstd-packed corpus: C code Miri cannot run")]
fn real_rules_ask_for_what_the_gateway_lists() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let name = |node: &NodeId| enc.encode(node.as_bytes()).unwrap();
    let mut ours: BTreeMap<Named, Vec<(String, u64)>> = BTreeMap::new();
    for (page, from) in [
        ("genesis-1", 1),
        ("schemas-0", 958),
        ("schemas-1", 42_672_513),
    ] {
        let body = radixd_testdata::read(radixd_testdata::mainnet(page)).unwrap();
        let page = radixd_ledger_source::parse_page(&body, from, 1000, 1 << 30).unwrap();
        for t in &page.transactions {
            let receipt = radixd_ledger_types::decode_receipt(&t.receipt).unwrap();
            for (entity, badge) in role_badges(&receipt).unwrap() {
                let key = match badge {
                    ResourceOrNonFungible::Resource(r) => (name(r.as_node_id()), None),
                    ResourceOrNonFungible::NonFungible(n) => (
                        name(n.resource_address().as_node_id()),
                        Some(n.local_id().to_string()),
                    ),
                };
                let entity = name(&entity);
                let seen = ours.entry(key).or_default();
                if seen.iter().all(|(e, _)| *e != entity) {
                    seen.push((entity, t.state_version));
                }
            }
        }
    }
    let path = radixd_testdata::mainnet_dir().join("../gateway-mainnet/role-badges.jsonl.zst");
    let recorded = String::from_utf8(radixd_testdata::read(path).unwrap()).unwrap();
    let mut compared = 0;
    for line in recorded.lines() {
        let line: serde_json::Value = serde_json::from_str(line).unwrap();
        let of = |field: &str| line["requirement"][field].as_str().map(str::to_owned);
        let key = (of("resource_address").unwrap(), of("non_fungible_id"));
        let listed: Vec<(String, u64)> = serde_json::from_value(line["entities"].clone()).unwrap();
        assert_eq!(ours.get(&key), Some(&listed), "{key:?}");
        compared += listed.len();
    }
    assert_eq!((recorded.lines().count(), compared), (270, 525));
}
